/* ==========================================================================
   Videodrome — Motor de Reproducción, Streaming, Subtítulos y Progreso
   Regla de idioma: todos los comentarios están redactados en español de España.
   ========================================================================== */

(() => {
  'use strict';

  const PROGRESS_SAVE_INTERVAL_MS = 12000;
  const NEXT_EPISODE_PROMPT_SECONDS = 40;
  const RESUME_MIN_THRESHOLD_SECONDS = 5;
  const AUTO_NEXT_COUNTDOWN_SECS = 5;
  const TRANSCODE_SEEK_DEBOUNCE_MS = 320;

  let audioCtx = null;
  let audioSourceNode = null;
  let audioGainNode = null;
  let seekDebounceTimer = null;
  let cachedHevcSupport = null;

  function browserSupportsHevc() {
    if (cachedHevcSupport !== null) return cachedHevcSupport;
    const probeVideo = document.createElement('video');
    if (typeof probeVideo.canPlayType !== 'function') {
      cachedHevcSupport = false;
      return false;
    }
    const candidates = [
      'video/mp4; codecs="hvc1.1.6.L120.90"',
      'video/mp4; codecs="hvc1.2.4.L120.B0"',
      'video/mp4; codecs="hev1.1.6.L120.90"',
    ];
    cachedHevcSupport = candidates.some((mime) => probeVideo.canPlayType(mime) === 'probably' || probeVideo.canPlayType(mime) === 'maybe');
    return cachedHevcSupport;
  }

  function store() {
    return window.VideodromePlayer?.store;
  }

  function ui() {
    return window.VideodromePlayer?.ui;
  }

  function clearSeekDebounce() {
    if (seekDebounceTimer) {
      clearTimeout(seekDebounceTimer);
      seekDebounceTimer = null;
    }
  }

  function getCurrentPlaybackTime() {
    const s = store();
    if (!s) return 0;
    if (s.state.pendingSeekSeconds !== null && Number.isFinite(s.state.pendingSeekSeconds)) {
      return s.state.pendingSeekSeconds;
    }
    const video = s.getEl('pc-player-video');
    const raw = video && Number.isFinite(video.currentTime) ? video.currentTime : 0;
    return s.state.isTranscoding ? s.state.seekOffsetSeconds + raw : raw;
  }

  function getEffectiveDuration() {
    const s = store();
    if (!s) return 0;
    const video = s.getEl('pc-player-video');
    if (s.state.totalDurationSeconds > 0) return s.state.totalDurationSeconds;
    if (video && Number.isFinite(video.duration) && video.duration > 0) {
      return video.duration;
    }
    return 0;
  }

  function savePlaybackProgress(force = false) {
    const s = store();
    if (!s) return;
    const { state } = s;
    if (!state.isOpen || !state.resumeEnabled || !state.source || !state.id) return;
    const now = Date.now();
    if (!force && now - state.lastProgressSaveMs < PROGRESS_SAVE_INTERVAL_MS) return;
    state.lastProgressSaveMs = now;

    const current = getCurrentPlaybackTime();
    const duration = getEffectiveDuration();
    if (!Number.isFinite(current) || current < 1) return;

    const url = `/api/media/progress/${encodeURIComponent(state.source)}/${encodeURIComponent(state.id)}${s.buildAuthQuery()}`;
    fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      keepalive: true,
      body: JSON.stringify({
        positionSeconds: current,
        durationSeconds: duration,
        audioTrackIndex: state.audioTrackIndex,
        subtitleTrackId: state.subtitleTrackId,
        subtitleOffsetMs: state.subtitleOffsetMs,
      }),
    }).catch((err) => console.debug('[Videodrome Player] fallo guardando progreso:', err));
  }

  function clearAutoNextCountdown() {
    const s = store();
    if (!s) return;
    if (s.state.autoNextTimer) {
      clearInterval(s.state.autoNextTimer);
    }
    s.setState({ autoNextTimer: null, autoNextRemaining: 0 });
    ui()?.updateNextEpisodeCard(0, 0);
  }

  function startAutoNextCountdown() {
    const s = store();
    if (!s) return;
    const { state } = s;
    if (!state.info?.nextEpisode || !state.info.playerPrefs?.autoPlayNext) return;
    clearAutoNextCountdown();
    s.setState({ autoNextRemaining: AUTO_NEXT_COUNTDOWN_SECS });
    ui()?.showNextEpisodeCountdown(AUTO_NEXT_COUNTDOWN_SECS, AUTO_NEXT_COUNTDOWN_SECS);

    const timer = setInterval(() => {
      const rem = s.state.autoNextRemaining - 1;
      if (rem <= 0) {
        clearAutoNextCountdown();
        if (s.state.isOpen && s.state.info?.nextEpisode) {
          savePlaybackProgress(true);
          openPulseVideoPlayer(s.state.info.nextEpisode);
        }
        return;
      }
      s.setState({ autoNextRemaining: rem });
      ui()?.showNextEpisodeCountdown(rem, AUTO_NEXT_COUNTDOWN_SECS);
    }, 1000);
    s.setState({ autoNextTimer: timer });
  }

  function updateNextEpisodePrompt(current, duration) {
    const s = store();
    if (!s || s.state.autoNextTimer) return;
    if (!s.state.info?.nextEpisode) {
      ui()?.updateNextEpisodeCard(0, 0);
      return;
    }
    const remaining = duration - current;
    const show = duration > 60 && remaining > 0 && remaining <= NEXT_EPISODE_PROMPT_SECONDS;
    ui()?.updateNextEpisodeCard(show ? 1 : 0, 0);
  }

  function applyCueLinePosition(cue, pos) {
    if (!cue || typeof cue.line === 'undefined') return;
    if (pos === 'high') {
      cue.snapToLines = true;
      cue.line = -5;
    } else if (pos === 'top') {
      cue.snapToLines = true;
      cue.line = 2;
    } else {
      cue.line = 'auto';
    }
  }

  function shiftTrackCues(track, effectiveOffsetSeconds, subPos = 'normal') {
    if (!track || !track.cues) return;
    for (let i = 0; i < track.cues.length; i++) {
      const cue = track.cues[i];
      const baseStart = cue.__pcOrigStart !== undefined ? cue.__pcOrigStart : cue.startTime;
      const baseEnd = cue.__pcOrigEnd !== undefined ? cue.__pcOrigEnd : cue.endTime;
      cue.__pcOrigStart = baseStart;
      cue.__pcOrigEnd = baseEnd;
      const shiftedStart = baseStart + effectiveOffsetSeconds;
      const shiftedEnd = baseEnd + effectiveOffsetSeconds;
      if (shiftedEnd <= 0) {
        cue.startTime = 0;
        cue.endTime = 0.001;
      } else {
        cue.startTime = Math.max(0, shiftedStart);
        cue.endTime = Math.max(cue.startTime + 0.05, shiftedEnd);
      }
      applyCueLinePosition(cue, subPos);
    }
  }

  function applySubtitleOffsetToActiveTrack() {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video || !video.textTracks) return;
    const transcodeShift = s.state.isTranscoding ? -s.state.seekOffsetSeconds : 0;
    const effectiveOffsetSec = (s.state.subtitleOffsetMs / 1000) + transcodeShift;
    const subPos = s.state.subtitlePos || 'normal';
    for (let i = 0; i < video.textTracks.length; i++) {
      const tr = video.textTracks[i];
      if (tr.mode === 'showing') {
        shiftTrackCues(tr, effectiveOffsetSec, subPos);
      }
    }
  }

  function loadDeferredSubtitleTrack(trackEl, tr) {
    const s = store();
    if (!s || !trackEl || !tr || !tr.embedded || trackEl.getAttribute('src')) return;
    if (trackEl.dataset.loading === '1') return;
    trackEl.dataset.loading = '1';
    const sessionSource = s.state.source;
    const sessionId = s.state.id;
    const url = `/api/media/subtitles/${encodeURIComponent(sessionSource)}/${encodeURIComponent(sessionId)}/${encodeURIComponent(tr.id)}${s.buildAuthQuery()}`;
    fetch(url)
      .then((r) => (r.ok ? r.text() : null))
      .then((vtt) => {
        trackEl.dataset.loading = '0';
        if (!vtt || !s.state.isOpen || s.state.source !== sessionSource || s.state.id !== sessionId) return;
        const blobUrl = URL.createObjectURL(new Blob([vtt], { type: 'text/vtt;charset=utf-8' }));
        trackEl.dataset.blobUrl = blobUrl;
        trackEl.src = blobUrl;
        if (String(s.state.subtitleTrackId) === String(tr.id) && trackEl.track) {
          trackEl.track.mode = 'showing';
          applySubtitleOffsetToActiveTrack();
        }
      })
      .catch((err) => {
        trackEl.dataset.loading = '0';
        console.debug('[Videodrome Player] subtítulo embebido diferido:', err);
      });
  }

  function applySubtitleSelection(trackIdOrOff) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video || !video.textTracks) return;
    const list = Array.isArray(s.state.info?.subtitles) ? s.state.info.subtitles : [];
    const targetIdx = trackIdOrOff === 'off'
      ? -1
      : list.findIndex((t) => String(t.id) === String(trackIdOrOff));
    const trackEls = video.querySelectorAll('track');

    s.setState({ subtitleTrackId: targetIdx >= 0 ? list[targetIdx].id : 'off' });
    for (let i = 0; i < video.textTracks.length; i++) {
      const isTarget = i === targetIdx;
      const trackEl = trackEls[i];
      if (isTarget && list[i]?.embedded && trackEl && !trackEl.getAttribute('src')) {
        video.textTracks[i].mode = 'disabled';
        loadDeferredSubtitleTrack(trackEl, list[i]);
      } else {
        video.textTracks[i].mode = isTarget ? 'showing' : 'disabled';
      }
    }
    applySubtitleOffsetToActiveTrack();
    ui()?.renderSettingsMenu();
  }

  function populateSubtitles(tracks, preferredTrackId) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video) return;
    video.querySelectorAll('track').forEach((t) => {
      if (t.dataset.blobUrl) {
        URL.revokeObjectURL(t.dataset.blobUrl);
      }
      t.remove();
    });

    const list = Array.isArray(tracks) ? tracks : [];
    const sessionSource = s.state.source;
    const sessionId = s.state.id;

    let selectedTrack = null;
    if (preferredTrackId === 'off') {
      selectedTrack = 'off';
    } else if (preferredTrackId) {
      const found = list.find((t) => t.id === preferredTrackId);
      selectedTrack = found ? found.id : 'off';
    } else {
      const spanish = list.find((t) => t.lang === 'es');
      selectedTrack = spanish ? spanish.id : 'off';
    }

    list.forEach((tr, idx) => {
      const trackEl = document.createElement('track');
      trackEl.kind = 'subtitles';
      trackEl.label = tr.label || `Pista ${idx + 1}`;
      trackEl.srclang = tr.lang || 'und';
      trackEl.addEventListener('load', applySubtitleOffsetToActiveTrack);
      trackEl.addEventListener('cuechange', applySubtitleOffsetToActiveTrack);

      const url = `/api/media/subtitles/${encodeURIComponent(sessionSource)}/${encodeURIComponent(sessionId)}/${encodeURIComponent(tr.id)}${s.buildAuthQuery()}`;
      if (tr.embedded) {
        // Cargar subtítulos embebidos en segundo plano vía fetch/Blob para que nunca
        // bloqueen el arranque ni congelen el reloj del elemento <video>.
        if (String(tr.id) === String(selectedTrack)) {
          fetch(url)
            .then((r) => (r.ok ? r.text() : null))
            .then((vtt) => {
              if (!vtt || !s.state.isOpen || s.state.source !== sessionSource || s.state.id !== sessionId) return;
              const blobUrl = URL.createObjectURL(new Blob([vtt], { type: 'text/vtt;charset=utf-8' }));
              trackEl.dataset.blobUrl = blobUrl;
              trackEl.src = blobUrl;
              if (String(s.state.subtitleTrackId) === String(tr.id) && trackEl.track) {
                trackEl.track.mode = 'showing';
                applySubtitleOffsetToActiveTrack();
              }
            })
            .catch((err) => console.debug('[Videodrome Player] subtítulo embebido diferido:', err));
        }
      } else {
        trackEl.src = url;
      }
      video.appendChild(trackEl);
    });

    // Registrar selección sin activar aún `mode='showing'` en `<track>` embebidos sin cargar.
    s.setState({ subtitleTrackId: selectedTrack });
    for (let i = 0; i < video.textTracks.length; i++) {
      const tr = list[i];
      const trackEl = video.querySelectorAll('track')[i];
      const isSelected = tr && String(tr.id) === String(selectedTrack);
      const isReady = trackEl && Boolean(trackEl.getAttribute('src'));
      video.textTracks[i].mode = (isSelected && isReady) ? 'showing' : 'disabled';
    }
    applySubtitleOffsetToActiveTrack();
    ui()?.renderSettingsMenu();
  }

  function setupMediaSession(title, subtitle) {
    if (!('mediaSession' in navigator)) return;
    try {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: title || 'Videodrome',
        artist: subtitle || 'Reproducción local',
        album: 'Videodrome Filmoteca',
      });
      navigator.mediaSession.setActionHandler('play', () => togglePlayPause());
      navigator.mediaSession.setActionHandler('pause', () => togglePlayPause());
      navigator.mediaSession.setActionHandler('seekbackward', () => {
        seekToSeconds(getCurrentPlaybackTime() - 10);
      });
      navigator.mediaSession.setActionHandler('seekforward', () => {
        seekToSeconds(getCurrentPlaybackTime() + 10);
      });
    } catch (err) {
      console.debug('[Videodrome MediaSession]', err);
    }
  }

  function clearMediaSession() {
    if (!('mediaSession' in navigator)) return;
    try {
      navigator.mediaSession.metadata = null;
      ['play', 'pause', 'seekbackward', 'seekforward'].forEach((a) => {
        navigator.mediaSession.setActionHandler(a, null);
      });
    } catch (err) {
      console.debug('[Videodrome MediaSession] error al limpiar:', err);
    }
  }

  function loadVideoStream({ transcode, startSeconds }) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video || !s.state.source || !s.state.id) return;

    clearSeekDebounce();
    clearAutoNextCountdown();
    const isTranscoding = Boolean(transcode || s.state.quality !== 'original' || s.state.audioTrackIndex > 0);
    const seekOffset = isTranscoding && startSeconds > 0 ? startSeconds : 0;

    s.setState({
      isTranscoding,
      seekOffsetSeconds: seekOffset,
      pendingSeekSeconds: null,
      playState: 'loading',
      lastError: null,
    });

    const query = s.buildAuthQuery({
      transcode: isTranscoding ? 1 : undefined,
      start: isTranscoding && startSeconds > 0 ? startSeconds.toFixed(2) : undefined,
      audio: s.state.audioTrackIndex > 0 ? s.state.audioTrackIndex : undefined,
      quality: s.state.quality !== 'original' ? s.state.quality : undefined,
      hevc: isTranscoding && s.state.quality === 'original' && browserSupportsHevc() ? 1 : undefined,
    });
    video.preload = 'auto';
    video.src = `/api/media/stream/${encodeURIComponent(s.state.source)}/${encodeURIComponent(s.state.id)}${query}`;
    video.load();
    applySubtitleOffsetToActiveTrack();
    video.play().catch((err) => {
      console.debug('[Videodrome Player] auto-play diferido:', err);
    });
  }

  function seekToSeconds(targetSeconds) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video) return;
    const duration = getEffectiveDuration();
    const clamped = duration > 0
      ? Math.max(0, Math.min(duration - 0.5, targetSeconds))
      : Math.max(0, targetSeconds);

    if (s.state.isTranscoding) {
      // Acumular saltos rápidos (teclas o arrastre) para no matar y relanzar ffmpeg en cada pulsación.
      s.setState({ pendingSeekSeconds: clamped });
      clearSeekDebounce();
      seekDebounceTimer = setTimeout(() => {
        seekDebounceTimer = null;
        if (s.state.isOpen && s.state.isTranscoding) {
          loadVideoStream({ transcode: true, startSeconds: clamped });
        }
      }, TRANSCODE_SEEK_DEBOUNCE_MS);
    } else {
      video.currentTime = clamped;
    }
    ui()?.updateProgressUi();
  }

  function togglePlayPause() {
    const s = store();
    if (!s || s.state.isLocked) return;
    const video = s.getEl('pc-player-video');
    if (!video) return;
    clearAutoNextCountdown();
    if (video.paused) {
      video.play().catch((err) => console.debug('[Videodrome Player] play error:', err));
      ui()?.flashCenterIcon('play');
    } else {
      video.pause();
      savePlaybackProgress(true);
      ui()?.flashCenterIcon('pause');
    }
    ui()?.resetIdleTimer();
  }

  function setQuality(quality) {
    const s = store();
    if (!s || s.state.quality === quality) return;
    const curTime = getCurrentPlaybackTime();
    const needsTranscode = quality !== 'original' || !s.state.info?.nativePlayable || s.state.audioTrackIndex > 0;
    s.setState({ quality, activeMenu: null });
    if (needsTranscode && !s.state.info?.ffmpegAvailable) {
      s.setState({
        playState: 'error',
        lastError: {
          title: 'Se requiere ffmpeg para cambiar la calidad',
          desc: 'Instala ffmpeg en el sistema para transcodificar al vuelo a 1080p, 720p o 480p.',
          canForceTranscode: false,
          needsFfmpeg: true,
        },
      });
      return;
    }
    if (!needsTranscode) {
      s.setState({ resumePendingSeconds: curTime });
    }
    loadVideoStream({ transcode: needsTranscode, startSeconds: curTime });
    ui()?.showOsd(`Calidad: ${quality === 'original' ? 'Original' : quality}`);
  }

  function setAudioTrack(index) {
    const s = store();
    if (!s || index === s.state.audioTrackIndex) return;
    const curTime = getCurrentPlaybackTime();
    s.setState({ audioTrackIndex: index, activeMenu: null });
    savePlaybackProgress(true);
    const tracks = Array.isArray(s.state.info?.audioTracks) ? s.state.info.audioTracks : [];
    const chosen = tracks.find((t) => t.index === index);
    ui()?.showOsd(`Audio: ${chosen?.label || `Pista ${index + 1}`}`);
    loadVideoStream({ transcode: true, startSeconds: curTime });
  }

  function setPlaybackRate(rate) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video) return;
    const num = Number(rate) || 1;
    video.playbackRate = num;
    s.setState({ playbackRate: num });
    ui()?.renderSettingsMenu();
    ui()?.showOsd(`Velocidad ${num}x`);
  }

  function setAspectRatio(aspect) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video) return;
    const val = ['contain', 'cover', 'fill'].includes(aspect) ? aspect : 'contain';
    video.dataset.aspect = val;
    s.setState({ aspectRatio: val });
    ui()?.renderSettingsMenu();
  }

  function setSubtitleSize(size) {
    const s = store();
    if (!s) return;
    const val = ['small', 'medium', 'large'].includes(size) ? size : 'medium';
    s.setState({ subtitleSize: val });
    ui()?.renderSettingsMenu();
  }

  function setSubtitleColor(color) {
    const s = store();
    if (!s) return;
    const val = ['white', 'yellow', 'cyan'].includes(color) ? color : 'white';
    s.setState({ subtitleColor: val });
    s.saveSubtitleVisualPrefs(val, s.state.subtitleBg, s.state.subtitlePos);
    ui()?.renderSettingsMenu();
  }

  function setSubtitleBg(bg) {
    const s = store();
    if (!s) return;
    const val = ['translucent', 'solid', 'none'].includes(bg) ? bg : 'translucent';
    s.setState({ subtitleBg: val });
    s.saveSubtitleVisualPrefs(s.state.subtitleColor, val, s.state.subtitlePos);
    ui()?.renderSettingsMenu();
  }

  function setSubtitlePos(pos) {
    const s = store();
    if (!s) return;
    const val = ['normal', 'high', 'top'].includes(pos) ? pos : 'normal';
    s.setState({ subtitlePos: val });
    s.saveSubtitleVisualPrefs(s.state.subtitleColor, s.state.subtitleBg, val);
    applySubtitleOffsetToActiveTrack();
    ui()?.renderSettingsMenu();
  }

  function setAudioBoost(multiplier) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video) return;
    const clamped = Math.min(2, Math.max(1, Number(multiplier) || 1));

    if (clamped > 1 && !audioCtx) {
      const Ctx = window.AudioContext || window.webkitAudioContext;
      if (Ctx) {
        try {
          audioCtx = new Ctx();
          audioSourceNode = audioCtx.createMediaElementSource(video);
          audioGainNode = audioCtx.createGain();
          audioSourceNode.connect(audioGainNode);
          audioGainNode.connect(audioCtx.destination);
        } catch (err) {
          console.debug('[Videodrome Player] error iniciando Web Audio API:', err);
          audioCtx = null;
          audioGainNode = null;
        }
      }
    }

    if (audioCtx && audioCtx.state === 'suspended') {
      audioCtx.resume().catch((err) => console.debug('[Videodrome Player] audioCtx.resume:', err));
    }
    if (audioGainNode) {
      audioGainNode.gain.value = clamped;
    }

    s.setState({ audioBoost: clamped });
    ui()?.renderSettingsMenu();
    ui()?.showOsd(`Amplificación ${Math.round(clamped * 100)}%`);
  }

  function adjustSubtitleOffset(deltaMs) {
    const s = store();
    if (!s) return;
    const next = deltaMs === null ? 0 : s.state.subtitleOffsetMs + deltaMs;
    s.setState({ subtitleOffsetMs: Math.max(-60000, Math.min(60000, next)) });
    applySubtitleOffsetToActiveTrack();
    savePlaybackProgress(true);
    ui()?.renderSettingsMenu();
  }

  async function bakeSubtitleOffsetToSrt() {
    const s = store();
    if (!s || !s.state.info?.mediaId || !s.state.subtitleOffsetMs || typeof client === 'undefined') return;
    const payload = {
      mediaId: s.state.info.mediaId,
      mode: 'manual',
      offsetMs: s.state.subtitleOffsetMs,
      lang: 'es',
    };
    if (s.state.info.seasonNumber && s.state.info.episodeNumber) {
      payload.season = s.state.info.seasonNumber;
      payload.episode = s.state.info.episodeNumber;
    }
    try {
      await client.call('subtitles.sync', payload);
      s.setState({ subtitleOffsetMs: 0 });
      savePlaybackProgress(true);
      const trackId = s.state.subtitleTrackId;
      populateSubtitles(s.state.info.subtitles || [], trackId);
      ui()?.renderSettingsMenu();
      ui()?.showOsd('Sincronización fijada en el archivo .srt');
    } catch (err) {
      console.debug('[Videodrome Player] error fijando offset en .srt:', err);
      ui()?.showOsd('No se pudo guardar el offset en .srt');
    }
  }

  function openPlayerSubtitlesModal() {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !s.state.info?.mediaId || typeof window.openSubtitlesModal !== 'function') return;
    if (video && !video.paused) {
      video.pause();
    }
    s.setState({ activeMenu: null });
    ui()?.renderSettingsMenu();
    const isMovie = s.state.source === 'movie';
    const season = s.state.info.seasonNumber || null;
    const episode = s.state.info.episodeNumber || null;
    const epTag = (!isMovie && season && episode)
      ? ` S${String(season).padStart(2, '0')}E${String(episode).padStart(2, '0')}`
      : '';
    window.openSubtitlesModal(
      s.state.info.mediaId,
      `${s.state.title || 'Vídeo'}${epTag}`,
      isMovie,
      season,
      episode,
      s.state.info.filePath || ''
    );
  }

  function retryPlayback(forceTranscode = false) {
    const s = store();
    if (!s) return;
    if (!s.state.info) {
      openPulseVideoPlayer({
        source: s.state.source,
        id: s.state.id,
        title: s.state.title,
        subtitle: s.state.subtitle,
      });
      return;
    }
    const curTime = getCurrentPlaybackTime() || s.state.resumePendingSeconds || 0;
    s.setState({ lastError: null, hasTriedTranscodeFallback: forceTranscode });
    loadVideoStream({ transcode: forceTranscode || !s.state.info.nativePlayable, startSeconds: curTime });
  }

  function describeVideoElementError(video) {
    const code = video?.error?.code;
    switch (code) {
      case 1:
        return 'La carga del vídeo fue interrumpida.';
      case 2:
        return 'Error de red o de lectura del servidor al recibir el flujo de vídeo.';
      case 3:
        return 'Error al decodificar el vídeo. Es posible que el códec o perfil no sea compatible con el navegador.';
      case 4:
        return 'El navegador no soporta este contenedor o códec de vídeo de forma nativa.';
      default:
        return 'No se pudo reproducir el archivo multimedia en el navegador.';
    }
  }

  function closePulseVideoPlayer() {
    clearSeekDebounce();
    savePlaybackProgress(true);
    clearAutoNextCountdown();
    clearMediaSession();

    const s = store();
    const video = s?.getEl('pc-player-video');
    if (document.fullscreenElement) {
      screen.orientation?.unlock?.();
      document.exitFullscreen?.().catch((err) => console.debug('[Videodrome Player] exitFullscreen:', err));
    }
    if (video) {
      video.pause();
      video.style.filter = '';
      video.removeAttribute('src');
      video.querySelectorAll('track').forEach((t) => t.remove());
      video.load();
    }
    if (audioGainNode) {
      audioGainNode.gain.value = 1;
    }
    s?.resetSessionState();
  }

  async function openPulseVideoPlayer({ source, id, title, subtitle }) {
    const s = store();
    const video = s?.getEl('pc-player-video');
    if (!s || !video || !source || !id) return;

    clearAutoNextCountdown();
    video.style.filter = '';
    video.playbackRate = 1;

    s.setState({
      isOpen: true,
      playState: 'loading',
      isLocked: false,
      isIdle: false,
      activeMenu: null,
      statsVisible: false,
      source,
      id,
      title: title || 'Cargando vídeo…',
      subtitle: subtitle || '',
      info: null,
      isTranscoding: false,
      quality: 'original',
      seekOffsetSeconds: 0,
      totalDurationSeconds: 0,
      audioTrackIndex: 0,
      subtitleTrackId: null,
      subtitleOffsetMs: 0,
      playbackRate: 1,
      resumePendingSeconds: 0,
      pendingSeekSeconds: null,
      brightness: 1,
      hasTriedTranscodeFallback: false,
      hasRetriedNetworkError: false,
      lastError: null,
    });
    ui()?.updateHeaderText();
    ui()?.updateVolumeUi();
    ui()?.resetIdleTimer();

    try {
      const resp = await fetch(
        `/api/media/info/${encodeURIComponent(source)}/${encodeURIComponent(id)}${s.buildAuthQuery()}`,
      );
      if (!resp.ok) {
        const errBody = await resp.json().catch(() => ({}));
        throw new Error(errBody.error || `Error HTTP ${resp.status}`);
      }
      const info = await resp.json();
      if (!s.state.isOpen) return;

      const finalTitle = info.title || title || info.fileName || 'Vídeo';
      const finalSub = info.subtitle || subtitle || info.fileName || '';
      const saved = info.playbackState;
      const startSec = saved && !saved.completed && saved.positionSeconds > RESUME_MIN_THRESHOLD_SECONDS
        ? Number(saved.positionSeconds)
        : 0;

      const audioList = Array.isArray(info.audioTracks) ? info.audioTracks : [];
      const savedAudioIdx = Number.isInteger(saved?.audioTrackIndex) && saved.audioTrackIndex >= 0 && saved.audioTrackIndex < audioList.length
        ? saved.audioTrackIndex
        : 0;

      const prefQuality = ['original', '1080p', '720p', '480p'].includes(info.playerPrefs?.maxQuality)
        ? info.playerPrefs.maxQuality
        : 'original';

      const seriesEps = Array.isArray(info.seriesEpisodes) ? info.seriesEpisodes : [];
      const currentEp = seriesEps.find((ep) => ep.isCurrent) || seriesEps[0];

      s.setState({
        info,
        title: finalTitle,
        subtitle: finalSub,
        totalDurationSeconds: Number(info.durationSeconds) || 0,
        resumeEnabled: info.playerPrefs?.resumeEnabled !== false,
        subtitleSize: info.playerPrefs?.subtitleSize || 'medium',
        aspectRatio: info.playerPrefs?.defaultAspect || 'contain',
        quality: prefQuality,
        audioTrackIndex: savedAudioIdx,
        subtitleOffsetMs: saved && Number.isFinite(saved.subtitleOffsetMs) ? Number(saved.subtitleOffsetMs) : 0,
        resumePendingSeconds: 0,
        episodesDrawerOpen: false,
        episodesDrawerSeason: currentEp ? currentEp.seasonNumber : null,
      });

      video.dataset.aspect = s.state.aspectRatio;
      ui()?.updateHeaderText();
      setupMediaSession(finalTitle, finalSub);
      populateSubtitles(info.subtitles, saved?.subtitleTrackId);

      const useTranscode = !info.nativePlayable || savedAudioIdx > 0 || prefQuality !== 'original';
      if (useTranscode && !info.ffmpegAvailable) {
        s.setState({
          playState: 'error',
          lastError: {
            title: 'Este formato requiere ffmpeg en el servidor',
            desc: 'El navegador no soporta este contenedor o códec de forma nativa y ffmpeg no está instalado todavía.',
            canForceTranscode: false,
            needsFfmpeg: true,
          },
        });
        return;
      }

      if (startSec > 0 && !useTranscode) {
        s.setState({ resumePendingSeconds: startSec });
      }
      if (startSec > 0) {
        ui()?.showOsd(`Reanudado en ${s.formatPlayerTime(startSec)}`);
      }

      loadVideoStream({ transcode: useTranscode, startSeconds: useTranscode ? startSec : 0 });
    } catch (err) {
      console.error('[Videodrome Player] error al abrir vídeo:', err);
      s.setState({
        playState: 'error',
        lastError: {
          title: 'No se pudo cargar el archivo multimedia',
          desc: err.message || 'Error desconocido al consultar la información del archivo.',
          canForceTranscode: false,
          needsFfmpeg: false,
        },
      });
    }
  }

  /**
   * Abre una película o episodio en el reproductor externo configurado (Windows o Linux).
   */
  async function openExternalMediaPlayer({ source, id, title, subtitle }) {
    const s = store();
    if (!s || !source || !id) return;
    const origin = window.location.origin;
    const authQ = s.buildAuthQuery();
    const streamUrl = `${origin}/api/media/stream/${encodeURIComponent(source)}/${encodeURIComponent(id)}${authQ}`;
    const displayTitle = [title, subtitle].filter(Boolean).join(' - ') || 'Videodrome';
    const modeEl = s.getEl('pref-external-player-mode');
    const mode = (modeEl && modeEl.value) ? modeEl.value : 'm3u';

    if (mode === 'copy') {
      try {
        await navigator.clipboard.writeText(streamUrl);
        if (typeof showToast === 'function') showToast('📋 URL de streaming copiada al portapapeles');
      } catch (err) {
        console.debug('[External Player] fallo al copiar al portapapeles:', err);
        if (typeof showToast === 'function') showToast(`URL: ${streamUrl}`);
      }
      return;
    }

    if (mode === 'vlc' || mode === 'mpv' || mode === 'potplayer') {
      window.location.assign(`${mode}://${streamUrl}`);
      return;
    }

    let subLine = '';
    try {
      const infoRes = await fetch(`/api/media/info/${encodeURIComponent(source)}/${encodeURIComponent(id)}${authQ}`);
      if (infoRes.ok) {
        const info = await infoRes.json();
        const firstSub = Array.isArray(info.subtitles) && info.subtitles.find((sub) => sub && sub.id && !sub.embedded);
        if (firstSub && firstSub.id) {
          const subUrl = `${origin}/api/media/subtitles/${encodeURIComponent(source)}/${encodeURIComponent(id)}/${encodeURIComponent(firstSub.id)}${authQ}`;
          subLine = `#EXTVLCOPT:sub-file=${subUrl}\n`;
        }
      }
    } catch (err) {
      console.debug('[External Player] no se pudieron consultar subtítulos para .m3u:', err);
    }

    const m3uContent = `#EXTM3U\n#EXTINF:-1,${displayTitle.replace(/[\r\n]+/g, ' ')}\n${subLine}${streamUrl}\n`;
    const blob = new Blob([m3uContent], { type: 'audio/x-mpegurl;charset=utf-8' });
    const blobUrl = URL.createObjectURL(blob);
    const a = document.createElement('a');
    const safeName = displayTitle.replace(/[\\/:*?"<>|]+/g, '_').slice(0, 80) || 'videodrome';
    a.href = blobUrl;
    a.download = `${safeName}.m3u`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(blobUrl), 5000);
    if (typeof showToast === 'function') {
      showToast('🎬 Lista .m3u generada para tu reproductor del sistema');
    }
  }

  window.VideodromePlayer = window.VideodromePlayer || {};
  window.VideodromePlayer.engine = {
    getCurrentPlaybackTime,
    getEffectiveDuration,
    savePlaybackProgress,
    clearAutoNextCountdown,
    startAutoNextCountdown,
    updateNextEpisodePrompt,
    applySubtitleOffsetToActiveTrack,
    applySubtitleSelection,
    loadVideoStream,
    seekToSeconds,
    togglePlayPause,
    setQuality,
    setAudioTrack,
    setPlaybackRate,
    setAspectRatio,
    setSubtitleSize,
    setSubtitleColor,
    setSubtitleBg,
    setSubtitlePos,
    setAudioBoost,
    adjustSubtitleOffset,
    bakeSubtitleOffsetToSrt,
    openPlayerSubtitlesModal,
    retryPlayback,
    describeVideoElementError,
  };

  window.openPulseVideoPlayer = openPulseVideoPlayer;
  window.closePulseVideoPlayer = closePulseVideoPlayer;
  window.openExternalMediaPlayer = openExternalMediaPlayer;
})();
