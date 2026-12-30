/* ==========================================================================
   Videodrome — Entradas, Atajos de Teclado, Scrubbing y Gestos Táctiles
   Regla de idioma: todos los comentarios están redactados en español de España.
   ========================================================================== */

(() => {
  'use strict';

  const SEEK_STEP_SECONDS = 10;
  const VOLUME_STEP = 0.05;
  const FRAME_STEP_SECONDS = 1 / 24;

  let lastUnlockTapMs = 0;
  let lastVideoTapMs = 0;

  function store() {
    return window.VideodromePlayer?.store;
  }

  function engine() {
    return window.VideodromePlayer?.engine;
  }

  function ui() {
    return window.VideodromePlayer?.ui;
  }

  function setScreenLocked(locked) {
    const s = store();
    if (!s) return;
    s.setState({ isLocked: Boolean(locked), activeMenu: null });
    ui()?.showOsd(locked ? 'Controles bloqueados' : 'Controles desbloqueados');
    if (!locked) ui()?.resetIdleTimer();
  }

  function toggleFullscreen() {
    const overlay = store()?.getEl('pc-player-overlay');
    if (!overlay) return;
    if (!document.fullscreenElement) {
      overlay.requestFullscreen?.().then(() => {
        screen.orientation?.lock?.('landscape').catch((err) => console.debug('[Videodrome Player] orientation.lock:', err));
      }).catch((err) => console.debug('[Videodrome Player] requestFullscreen:', err));
    } else {
      screen.orientation?.unlock?.();
      document.exitFullscreen?.().catch((err) => console.debug('[Videodrome Player] exitFullscreen:', err));
    }
  }

  function setupProgressScrubbing(progressWrap, timePreview) {
    const s = store();
    const e = engine();
    if (!s || !e || !progressWrap) return;

    const computeRatio = (clientX) => {
      const rect = progressWrap.getBoundingClientRect();
      return rect.width > 0 ? Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)) : 0;
    };

    const updatePreview = (ratio) => {
      const dur = e.getEffectiveDuration();
      if (timePreview) {
        const clampedPct = Math.min(92, Math.max(8, ratio * 100));
        timePreview.style.left = `${clampedPct}%`;
        const sec = ratio * dur;
        const timeStr = dur > 0 ? s.formatPlayerTime(sec) : '--:--';
        const ch = dur > 0 ? ui()?.findChapterAtTime(sec) : null;
        timePreview.textContent = ch ? `${timeStr} · ${ch.title}` : timeStr;
      }
    };

    progressWrap.addEventListener('pointerdown', (ev) => {
      if (s.state.isLocked) return;
      s.setState({ isDraggingProgress: true });
      progressWrap.setPointerCapture?.(ev.pointerId);
      const ratio = computeRatio(ev.clientX);
      updatePreview(ratio);
      ui()?.updateProgressUi(ratio);
    });

    progressWrap.addEventListener('pointermove', (ev) => {
      const ratio = computeRatio(ev.clientX);
      updatePreview(ratio);
      if (s.state.isDraggingProgress) {
        ui()?.updateProgressUi(ratio);
      }
    });

    progressWrap.addEventListener('pointerup', (ev) => {
      if (!s.state.isDraggingProgress) return;
      s.setState({ isDraggingProgress: false });
      progressWrap.releasePointerCapture?.(ev.pointerId);
      const ratio = computeRatio(ev.clientX);
      const dur = e.getEffectiveDuration();
      if (dur > 0) {
        e.seekToSeconds(ratio * dur);
        e.savePlaybackProgress(true);
      }
    });
  }

  function setupTouchVerticalGestures(video) {
    const s = store();
    if (!s || !video) return;
    let touchStartY = 0;
    let touchSide = null;
    let startVal = 0;
    let gestureMoved = false;

    video.addEventListener('touchstart', (ev) => {
      if (s.state.isLocked || ev.touches.length !== 1) return;
      const t = ev.touches[0];
      const rect = video.getBoundingClientRect();
      touchStartY = t.clientY;
      touchSide = (t.clientX - rect.left) < rect.width / 2 ? 'left' : 'right';
      startVal = touchSide === 'right' ? video.volume : s.state.brightness;
      gestureMoved = false;
    }, { passive: true });

    video.addEventListener('touchmove', (ev) => {
      if (s.state.isLocked || !touchSide || ev.touches.length !== 1) return;
      const dy = touchStartY - ev.touches[0].clientY;
      if (Math.abs(dy) < 16) return;
      gestureMoved = true;
      const delta = dy / 220;
      if (touchSide === 'right') {
        video.volume = Math.min(1, Math.max(0, startVal + delta));
        video.muted = video.volume === 0;
        ui()?.updateVolumeUi();
        ui()?.showOsd(`Volumen ${Math.round(video.volume * 100)}%`);
      } else {
        const b = Math.min(1.4, Math.max(0.35, startVal + delta));
        s.setState({ brightness: b });
        video.style.filter = `brightness(${b.toFixed(2)})`;
        ui()?.showOsd(`Brillo ${Math.round(b * 100)}%`);
      }
    }, { passive: true });

    video.addEventListener('touchend', () => {
      touchSide = null;
      if (gestureMoved) lastVideoTapMs = 0;
    }, { passive: true });
  }

  function handleMenuAction(el) {
    const s = store();
    const e = engine();
    if (!s || !e) return;
    const action = el.dataset.playerAction;
    const val = el.dataset.value;

    switch (action) {
      case 'open-submenu':
        s.setState({ activeMenu: val || 'main' });
        break;
      case 'set-quality':
        e.setQuality(val);
        break;
      case 'set-audio':
        e.setAudioTrack(Number(val) || 0);
        break;
      case 'set-boost':
        e.setAudioBoost(Number(val) || 1);
        break;
      case 'set-subtitle':
        e.applySubtitleSelection(val);
        e.savePlaybackProgress(true);
        break;
      case 'sub-offset':
        e.adjustSubtitleOffset(val === 'reset' ? null : Number(val));
        break;
      case 'bake-sub-offset':
        e.bakeSubtitleOffsetToSrt();
        break;
      case 'open-sub-modal':
        e.openPlayerSubtitlesModal();
        break;
      case 'set-sub-size':
        e.setSubtitleSize(val);
        break;
      case 'set-sub-color':
        e.setSubtitleColor(val);
        break;
      case 'set-sub-bg':
        e.setSubtitleBg(val);
        break;
      case 'set-sub-pos':
        e.setSubtitlePos(val);
        break;
      case 'seek-chapter':
        e.seekToSeconds(Number(val) || 0);
        s.setState({ activeMenu: null });
        break;
      case 'select-season':
        s.setState({ episodesDrawerSeason: Number(val) });
        break;
      case 'play-series-episode': {
        const ep = (s.state.info?.seriesEpisodes || []).find((item) => item.id === val);
        if (ep && ep.playable) {
          e.savePlaybackProgress(true);
          window.openPulseVideoPlayer?.({
            source: 'episode',
            id: ep.id,
            title: ep.title,
            subtitle: ep.subtitle,
          });
        }
        break;
      }
      case 'close-episodes':
        s.setState({ episodesDrawerOpen: false });
        break;
      case 'set-speed':
        e.setPlaybackRate(val);
        break;
      case 'set-aspect':
        e.setAspectRatio(val);
        break;
      case 'toggle-stats':
        ui()?.toggleStatsPanel();
        break;
      case 'open-external':
        s.setState({ activeMenu: null });
        window.openExternalMediaPlayer?.({
          source: s.state.source,
          id: s.state.id,
          title: s.state.title,
          subtitle: s.state.subtitle,
        });
        break;
    }
    ui()?.resetIdleTimer();
  }

  function bindPlayerEvents() {
    const s = store();
    const e = engine();
    const u = ui();
    if (!s || !e || !u) return;

    u.initUiSubscription();

    const overlay = s.getEl('pc-player-overlay');
    const video = s.getEl('pc-player-video');
    if (!overlay || !video) return;

    overlay.addEventListener('mousemove', u.resetIdleTimer);
    overlay.addEventListener('touchstart', u.resetIdleTimer, { passive: true });
    document.addEventListener('fullscreenchange', u.updateFullscreenButtonUi);

    s.getEl('pc-player-close-btn')?.addEventListener('click', window.closePulseVideoPlayer);
    s.getEl('pc-player-play-btn')?.addEventListener('click', e.togglePlayPause);
    s.getEl('pc-player-lock-btn')?.addEventListener('click', () => setScreenLocked(true));
    s.getEl('pc-player-fs-btn')?.addEventListener('click', toggleFullscreen);

    s.getEl('pc-player-unlock-pill')?.addEventListener('click', () => {
      const now = Date.now();
      if (now - lastUnlockTapMs < 450) setScreenLocked(false);
      else lastUnlockTapMs = now;
    });

    s.getEl('pc-player-settings-btn')?.addEventListener('click', (ev) => {
      ev.stopPropagation();
      s.setState({ activeMenu: s.state.activeMenu ? null : 'main', episodesDrawerOpen: false });
      u.resetIdleTimer();
    });

    s.getEl('pc-player-episodes-btn')?.addEventListener('click', (ev) => {
      ev.stopPropagation();
      s.setState({ episodesDrawerOpen: !s.state.episodesDrawerOpen, activeMenu: null });
      u.resetIdleTimer();
    });

    s.getEl('pc-player-pip-btn')?.addEventListener('click', () => {
      if (document.pictureInPictureElement) {
        document.exitPictureInPicture?.().catch((err) => console.debug('[Videodrome Player] exitPiP:', err));
      } else {
        video.requestPictureInPicture?.().catch((err) => console.debug('[Videodrome Player] requestPiP:', err));
      }
    });

    s.getEl('pc-player-next-ep-play-btn')?.addEventListener('click', () => {
      if (!s.state.info?.nextEpisode) return;
      e.clearAutoNextCountdown();
      e.savePlaybackProgress(true);
      window.openPulseVideoPlayer(s.state.info.nextEpisode);
    });

    s.getEl('pc-player-next-ep-cancel-btn')?.addEventListener('click', () => {
      e.clearAutoNextCountdown();
    });

    s.getEl('pc-player-err-retry-btn')?.addEventListener('click', () => e.retryPlayback(false));
    s.getEl('pc-player-err-transcode-btn')?.addEventListener('click', () => e.retryPlayback(true));
    s.getEl('pc-player-err-external-btn')?.addEventListener('click', () => {
      window.openExternalMediaPlayer?.({
        source: s.state.source,
        id: s.state.id,
        title: s.state.title,
        subtitle: s.state.subtitle,
      });
    });
    s.getEl('pc-player-err-install-ffmpeg-btn')?.addEventListener('click', async () => {
      const btn = s.getEl('pc-player-err-install-ffmpeg-btn');
      if (!window.client?.call) return;
      if (btn) {
        btn.disabled = true;
        btn.textContent = 'Instalando ffmpeg…';
      }
      try {
        const res = await window.client.call('system.installFfmpeg', {});
        if (res?.ok) {
          if (s.state.info) s.state.info.ffmpegAvailable = true;
          s.setState({ lastError: null });
          window.showToast?.('✅ ffmpeg instalado correctamente');
          e.retryPlayback(true);
          return;
        }
        const cmd = res?.hint?.command || '';
        if (cmd && navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(cmd).catch(() => {});
        }
        window.showToast?.(cmd ? `📋 Ejecuta en tu terminal: ${cmd}` : 'Instala ffmpeg en el sistema para continuar');
      } catch (err) {
        window.showToast?.(`❌ Error instalando ffmpeg: ${err?.message || err}`);
      } finally {
        if (btn) {
          btn.disabled = false;
          btn.textContent = 'Instalar ffmpeg y reintentar';
        }
      }
    });

    s.getEl('pc-player-back10-btn')?.addEventListener('click', () => {
      e.seekToSeconds(e.getCurrentPlaybackTime() - SEEK_STEP_SECONDS);
      u.flashSeekRipple('left', SEEK_STEP_SECONDS);
    });
    s.getEl('pc-player-fwd10-btn')?.addEventListener('click', () => {
      e.seekToSeconds(e.getCurrentPlaybackTime() + SEEK_STEP_SECONDS);
      u.flashSeekRipple('right', SEEK_STEP_SECONDS);
    });

    s.getEl('pc-player-mute-btn')?.addEventListener('click', () => {
      video.muted = !video.muted;
      u.updateVolumeUi();
      u.showOsd(video.muted ? 'Silenciado' : 'Sonido activado');
    });

    s.getEl('pc-player-volume-slider')?.addEventListener('input', (ev) => {
      video.volume = Number(ev.target.value);
      video.muted = video.volume === 0;
      u.updateVolumeUi();
    });

    overlay.addEventListener('click', (ev) => {
      const actionEl = ev.target?.closest?.('[data-player-action]');
      if (actionEl) {
        ev.stopPropagation();
        handleMenuAction(actionEl);
      }
    });

    setupProgressScrubbing(s.getEl('pc-player-progress-wrap'), s.getEl('pc-player-time-preview'));
    setupTouchVerticalGestures(video);

    video.addEventListener('click', (ev) => {
      if (s.state.isLocked) return;
      if (s.state.activeMenu) {
        s.setState({ activeMenu: null });
        return;
      }
      const now = Date.now();
      if (window.matchMedia('(pointer: coarse)').matches && now - lastVideoTapMs < 320) {
        const rect = video.getBoundingClientRect();
        const isLeft = (ev.clientX - rect.left) < rect.width / 2;
        const delta = isLeft ? -SEEK_STEP_SECONDS : SEEK_STEP_SECONDS;
        e.seekToSeconds(e.getCurrentPlaybackTime() + delta);
        u.flashSeekRipple(isLeft ? 'left' : 'right', SEEK_STEP_SECONDS);
        lastVideoTapMs = 0;
        return;
      }
      lastVideoTapMs = now;
      e.togglePlayPause();
    });

    video.addEventListener('dblclick', () => {
      if (!s.state.isLocked && !window.matchMedia('(pointer: coarse)').matches) {
        toggleFullscreen();
      }
    });

    video.addEventListener('loadedmetadata', () => {
      if (s.state.resumePendingSeconds > 0 && !s.state.isTranscoding) {
        video.currentTime = s.state.resumePendingSeconds;
        s.setState({ resumePendingSeconds: 0 });
      }
      if (typeof e.applySubtitleOffsetToActiveTrack === 'function') {
        e.applySubtitleOffsetToActiveTrack();
      }
      u.updateProgressUi();
    });
    video.addEventListener('play', () => {
      s.setState({ playState: 'playing' });
      u.updatePlayButtonUi();
      u.resetIdleTimer();
    });
    video.addEventListener('pause', () => {
      if (s.state.playState !== 'error') {
        s.setState({ playState: 'paused' });
      }
      u.updatePlayButtonUi();
      e.savePlaybackProgress(true);
      u.resetIdleTimer();
    });
    video.addEventListener('ended', () => {
      s.setState({ playState: 'ended' });
      e.savePlaybackProgress(true);
      e.startAutoNextCountdown();
    });
    let lastObservedTime = -1;
    const clearBufferingIfAdvancing = () => {
      if (s.state.playState === 'loading' || s.state.playState === 'buffering') {
        s.setState({ playState: video.paused ? 'paused' : 'playing' });
      }
    };
    video.addEventListener('waiting', () => {
      if (video.readyState < 3) {
        s.setState({ playState: 'buffering' });
      }
    });
    video.addEventListener('canplay', clearBufferingIfAdvancing);
    video.addEventListener('canplaythrough', clearBufferingIfAdvancing);
    video.addEventListener('playing', () => {
      lastObservedTime = video.currentTime;
      s.setState({ playState: 'playing', lastError: null, hasRetriedNetworkError: false });
    });
    video.addEventListener('timeupdate', () => {
      if (!video.paused && video.currentTime > lastObservedTime + 0.05) {
        lastObservedTime = video.currentTime;
        if (s.state.playState === 'loading' || s.state.playState === 'buffering') {
          s.setState({ playState: 'playing' });
        }
      }
      if (!s.state.isDraggingProgress) u.updateProgressUi();
    });

    video.addEventListener('error', () => {
      if (!s.state.isOpen) return;
      if (!s.state.isTranscoding && !s.state.hasTriedTranscodeFallback && s.state.info?.ffmpegAvailable) {
        s.setState({ hasTriedTranscodeFallback: true });
        e.loadVideoStream({ transcode: true, startSeconds: s.state.resumePendingSeconds || 0 });
        return;
      }
      // Reintento automático único ante micro-cortes de red (MediaError.MEDIA_ERR_NETWORK = 2).
      if (video.error?.code === 2 && !s.state.hasRetriedNetworkError) {
        const resumeAt = e.getCurrentPlaybackTime();
        s.setState({ hasRetriedNetworkError: true, playState: 'buffering' });
        u.showOsd('Reconectando flujo…');
        setTimeout(() => {
          if (s.state.isOpen) {
            e.loadVideoStream({ transcode: s.state.isTranscoding, startSeconds: resumeAt });
          }
        }, 600);
        return;
      }
      s.setState({
        playState: 'error',
        lastError: {
          title: 'Error al reproducir el vídeo',
          desc: e.describeVideoElementError(video),
          canForceTranscode: Boolean(s.state.info?.ffmpegAvailable && !s.state.isTranscoding),
          needsFfmpeg: Boolean(!s.state.info?.ffmpegAvailable),
        },
      });
    });

    window.addEventListener('pagehide', () => e.savePlaybackProgress(true));

    document.addEventListener('keydown', (ev) => {
      if (!s.state.isOpen) return;
      if (s.state.isLocked && ev.key !== 'Escape') return;
      if (['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName)) return;

      if (ev.key >= '0' && ev.key <= '9') {
        const dur = e.getEffectiveDuration();
        if (dur > 0) {
          ev.preventDefault();
          const pct = Number(ev.key) * 10;
          e.seekToSeconds((pct / 100) * dur);
          u.showOsd(`${pct}%`);
        }
        u.resetIdleTimer();
        return;
      }

      switch (ev.key) {
        case ' ':
        case 'k':
        case 'K':
          ev.preventDefault();
          e.togglePlayPause();
          break;
        case 'ArrowLeft':
        case 'j':
        case 'J':
          ev.preventDefault();
          e.seekToSeconds(e.getCurrentPlaybackTime() - SEEK_STEP_SECONDS);
          u.flashSeekRipple('left', SEEK_STEP_SECONDS);
          break;
        case 'ArrowRight':
        case 'l':
        case 'L':
          ev.preventDefault();
          e.seekToSeconds(e.getCurrentPlaybackTime() + SEEK_STEP_SECONDS);
          u.flashSeekRipple('right', SEEK_STEP_SECONDS);
          break;
        case ',':
          if (video.paused) {
            ev.preventDefault();
            e.seekToSeconds(e.getCurrentPlaybackTime() - FRAME_STEP_SECONDS);
          }
          break;
        case '.':
          if (video.paused) {
            ev.preventDefault();
            e.seekToSeconds(e.getCurrentPlaybackTime() + FRAME_STEP_SECONDS);
          }
          break;
        case 'ArrowUp':
          ev.preventDefault();
          video.volume = Math.min(1, video.volume + VOLUME_STEP);
          video.muted = false;
          u.updateVolumeUi();
          u.showOsd(`Volumen ${Math.round(video.volume * 100)}%`);
          break;
        case 'ArrowDown':
          ev.preventDefault();
          video.volume = Math.max(0, video.volume - VOLUME_STEP);
          u.updateVolumeUi();
          u.showOsd(`Volumen ${Math.round(video.volume * 100)}%`);
          break;
        case 'm':
        case 'M':
          ev.preventDefault();
          video.muted = !video.muted;
          u.updateVolumeUi();
          u.showOsd(video.muted ? 'Silenciado' : 'Sonido activado');
          break;
        case 'c':
        case 'C': {
          ev.preventDefault();
          const subs = Array.isArray(s.state.info?.subtitles) ? s.state.info.subtitles : [];
          if (subs.length > 0) {
            const nextId = (!s.state.subtitleTrackId || s.state.subtitleTrackId === 'off') ? subs[0].id : 'off';
            e.applySubtitleSelection(nextId);
            u.showOsd(nextId === 'off' ? 'Subtítulos desactivados' : 'Subtítulos activados');
          }
          break;
        }
        case 'f':
        case 'F':
          ev.preventDefault();
          toggleFullscreen();
          break;
        case 'a':
        case 'A': {
          ev.preventDefault();
          const order = ['contain', 'cover', 'fill'];
          const next = order[(order.indexOf(s.state.aspectRatio) + 1) % order.length];
          e.setAspectRatio(next);
          u.showOsd(`Pantalla: ${next}`);
          break;
        }
        case 'i':
        case 'I':
          ev.preventDefault();
          u.toggleStatsPanel();
          break;
        case 'Escape':
          ev.preventDefault();
          if (s.state.episodesDrawerOpen) s.setState({ episodesDrawerOpen: false });
          else if (s.state.activeMenu) s.setState({ activeMenu: null });
          else if (s.state.isLocked) setScreenLocked(false);
          else if (document.fullscreenElement) toggleFullscreen();
          else window.closePulseVideoPlayer();
          break;
      }
      u.resetIdleTimer();
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', bindPlayerEvents);
  } else {
    bindPlayerEvents();
  }
})();
