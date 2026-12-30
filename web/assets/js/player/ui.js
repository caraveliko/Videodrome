/* ==========================================================================
   Videodrome — Interfaz Cinematográfica, Menús Multinivel y Estadísticas
   Regla de idioma: todos los comentarios están redactados en español de España.
   ========================================================================== */

(() => {
  'use strict';

  const IDLE_HIDE_DELAY_MS = 3000;

  let idleTimer = null;
  let osdTimer = null;
  let centerPulseTimer = null;
  let rippleTimers = { left: null, right: null };
  let statsTimer = null;

  const ICONS = {
    play: '<svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4"></polygon></svg>',
    pause: '<svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="4" width="4" height="16" rx="1"></rect><rect x="14" y="4" width="4" height="16" rx="1"></rect></svg>',
    volHigh: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><path d="M15.54 8.46a5 5 0 0 1 0 7.07"></path><path d="M19.07 4.93a10 10 0 0 1 0 14.14"></path></svg>',
    volLow: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><path d="M15.54 8.46a5 5 0 0 1 0 7.07"></path></svg>',
    volMute: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><line x1="23" y1="9" x2="17" y2="15"></line><line x1="17" y1="9" x2="23" y2="15"></line></svg>',
    fsEnter: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 3 21 3 21 9"></polyline><polyline points="9 21 3 21 3 15"></polyline><line x1="21" y1="3" x2="14" y2="10"></line><line x1="3" y1="21" x2="10" y2="14"></line></svg>',
    fsExit: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 14 10 14 10 20"></polyline><polyline points="20 10 14 10 14 4"></polyline><line x1="14" y1="10" x2="21" y2="3"></line><line x1="3" y1="21" x2="10" y2="14"></line></svg>',
    check: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"></polyline></svg>',
    chevronRight: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 18 15 12 9 6"></polyline></svg>',
    chevronLeft: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 18 9 12 15 6"></polyline></svg>',
  };

  function store() {
    return window.VideodromePlayer?.store;
  }

  function engine() {
    return window.VideodromePlayer?.engine;
  }

  function showOsd(text) {
    const osd = store()?.getEl('pc-player-osd');
    if (!osd) return;
    osd.textContent = text;
    osd.classList.add('is-visible');
    if (osdTimer) clearTimeout(osdTimer);
    osdTimer = setTimeout(() => osd.classList.remove('is-visible'), 950);
  }

  function flashCenterIcon(kind) {
    const pulse = store()?.getEl('pc-player-center-pulse');
    if (!pulse) return;
    pulse.innerHTML = kind === 'pause' ? ICONS.pause : ICONS.play;
    pulse.classList.remove('is-animating');
    void pulse.offsetWidth;
    pulse.classList.add('is-animating');
    if (centerPulseTimer) clearTimeout(centerPulseTimer);
    centerPulseTimer = setTimeout(() => pulse.classList.remove('is-animating'), 480);
  }

  function flashSeekRipple(side, seconds) {
    const el = store()?.getEl(side === 'left' ? 'pc-player-ripple-left' : 'pc-player-ripple-right');
    if (!el) return;
    const lbl = el.querySelector('.pc-player-ripple-label');
    if (lbl) lbl.textContent = side === 'left' ? `-${seconds}s` : `+${seconds}s`;
    el.classList.remove('is-active');
    void el.offsetWidth;
    el.classList.add('is-active');
    if (rippleTimers[side]) clearTimeout(rippleTimers[side]);
    rippleTimers[side] = setTimeout(() => el.classList.remove('is-active'), 520);
  }

  function resetIdleTimer() {
    const s = store();
    if (!s) return;
    const video = s.getEl('pc-player-video');
    if (s.state.isIdle) {
      s.setState({ isIdle: false });
    }
    if (idleTimer) clearTimeout(idleTimer);
    if (video && !video.paused && s.state.isOpen && !s.state.activeMenu && !s.state.episodesDrawerOpen) {
      idleTimer = setTimeout(() => {
        if (s.state.isOpen && video && !video.paused && !s.state.activeMenu && !s.state.episodesDrawerOpen) {
          s.setState({ isIdle: true });
        }
      }, IDLE_HIDE_DELAY_MS);
    }
  }

  function updateHeaderText() {
    const s = store();
    if (!s) return;
    const titleEl = s.getEl('pc-player-title');
    const subEl = s.getEl('pc-player-subtitle');
    const pill = s.getEl('pc-player-mode-pill');
    if (titleEl) titleEl.textContent = s.state.title || 'Reproductor';
    if (subEl) subEl.textContent = s.state.subtitle || '';
    if (pill) {
      if (s.state.isTranscoding) {
        const accel = s.state.info?.effectiveAccelMode || s.state.info?.playerPrefs?.accelMode || 'auto';
        const q = s.state.quality !== 'original' ? ` · ${s.state.quality}` : '';
        pill.textContent = (accel !== 'auto' && accel !== 'software')
          ? `Transcode ${accel.toUpperCase()}${q}`
          : `Transcode SW${q}`;
        pill.classList.add('is-transcode');
      } else {
        pill.textContent = 'Reproducción directa';
        pill.classList.remove('is-transcode');
      }
    }
  }

  function updatePlayButtonUi() {
    const s = store();
    const video = s?.getEl('pc-player-video');
    const btn = s?.getEl('pc-player-play-btn');
    if (!video || !btn) return;
    btn.innerHTML = video.paused ? ICONS.play : ICONS.pause;
    btn.title = video.paused ? 'Reproducir (Espacio)' : 'Pausar (Espacio)';
  }

  function updateVolumeUi() {
    const s = store();
    const video = s?.getEl('pc-player-video');
    const slider = s?.getEl('pc-player-volume-slider');
    const muteBtn = s?.getEl('pc-player-mute-btn');
    if (!video) return;
    const val = video.muted ? 0 : video.volume;
    if (slider) {
      slider.value = String(val);
      slider.style.setProperty('--vol-pct', `${Math.round(val * 100)}%`);
    }
    if (muteBtn) {
      muteBtn.innerHTML = (video.muted || video.volume === 0)
        ? ICONS.volMute
        : (video.volume < 0.5 ? ICONS.volLow : ICONS.volHigh);
    }
  }

  function updateFullscreenButtonUi() {
    const s = store();
    const btn = s?.getEl('pc-player-fs-btn');
    if (!s || !btn) return;
    const isFs = Boolean(document.fullscreenElement);
    s.setState({ isFullscreen: isFs });
    btn.innerHTML = isFs ? ICONS.fsExit : ICONS.fsEnter;
  }

  function updateProgressUi(overrideRatio = null) {
    const s = store();
    const e = engine();
    if (!s || !e) return;
    const video = s.getEl('pc-player-video');
    const fill = s.getEl('pc-player-progress-fill');
    const thumb = s.getEl('pc-player-progress-thumb');
    const bufferEl = s.getEl('pc-player-progress-buffer');
    const timeEl = s.getEl('pc-player-time-display');
    if (!video) return;

    const duration = e.getEffectiveDuration();
    const current = overrideRatio !== null && duration > 0
      ? overrideRatio * duration
      : e.getCurrentPlaybackTime();
    const pct = duration > 0 ? Math.min(100, Math.max(0, (current / duration) * 100)) : 0;

    if (fill) fill.style.width = `${pct}%`;
    if (thumb) thumb.style.left = `${pct}%`;
    if (timeEl) {
      timeEl.textContent = `${s.formatPlayerTime(current)} / ${duration > 0 ? s.formatPlayerTime(duration) : '--:--'}`;
    }

    if (bufferEl && duration > 0 && video.buffered && video.buffered.length > 0) {
      const rawBufEnd = video.buffered.end(video.buffered.length - 1);
      const bufEnd = s.state.isTranscoding ? s.state.seekOffsetSeconds + rawBufEnd : rawBufEnd;
      bufferEl.style.width = `${Math.min(100, Math.max(0, (bufEnd / duration) * 100))}%`;
    } else if (bufferEl) {
      bufferEl.style.width = '0%';
    }

    e.updateNextEpisodePrompt(current, duration);
    if (!video.paused && overrideRatio === null) {
      e.savePlaybackProgress(false);
    }
  }

  function findChapterAtTime(seconds) {
    const chapters = store()?.state.info?.chapters;
    if (!Array.isArray(chapters) || chapters.length === 0) return null;
    return chapters.find((ch) => seconds >= ch.startSeconds && seconds < ch.endSeconds) || null;
  }

  function renderChapterMarkers() {
    const s = store();
    const e = engine();
    const wrap = s?.getEl('pc-player-progress-chapters');
    if (!s || !e || !wrap) return;
    const chapters = Array.isArray(s.state.info?.chapters) ? s.state.info.chapters : [];
    const duration = e.getEffectiveDuration();
    if (!chapters.length || duration <= 0) {
      wrap.innerHTML = '';
      return;
    }
    wrap.innerHTML = chapters
      .filter((ch) => ch.startSeconds > 1 && ch.startSeconds < duration - 1)
      .map((ch) => {
        const pct = (ch.startSeconds / duration) * 100;
        return `<span class="pc-player-chapter-marker" style="left: ${pct.toFixed(3)}%" title="${sEsc(ch.title)}"></span>`;
      })
      .join('');
  }

  function renderEpisodesDrawer() {
    const s = store();
    const drawer = s?.getEl('pc-player-episodes-drawer');
    if (!s || !drawer) return;
    const episodes = Array.isArray(s.state.info?.seriesEpisodes) ? s.state.info.seriesEpisodes : [];
    if (!s.state.episodesDrawerOpen || episodes.length <= 1) {
      drawer.style.display = 'none';
      return;
    }
    drawer.style.display = 'flex';

    const seasons = [...new Set(episodes.map((ep) => ep.seasonNumber))].sort((a, b) => a - b);
    const activeSeason = seasons.includes(s.state.episodesDrawerSeason)
      ? s.state.episodesDrawerSeason
      : seasons[0];
    const filtered = episodes.filter((ep) => ep.seasonNumber === activeSeason);

    const tabsHtml = seasons.length > 1
      ? `<div class="pc-player-ep-seasons">${seasons.map((sn) =>
          `<button type="button" class="pc-player-ep-season-tab ${sn === activeSeason ? 'is-active' : ''}" data-player-action="select-season" data-value="${sn}">T${sn}</button>`
        ).join('')}</div>`
      : '';

    const listHtml = filtered.map((ep) => {
      const code = `E${String(ep.episodeNumber).padStart(2, '0')}`;
      const titleText = ep.episodeTitle || `Episodio ${ep.episodeNumber}`;
      const cls = [
        'pc-player-ep-item',
        ep.isCurrent ? 'is-current' : '',
        !ep.playable ? 'is-disabled' : '',
      ].filter(Boolean).join(' ');
      return `
        <button type="button" class="${cls}" ${ep.playable && !ep.isCurrent ? `data-player-action="play-series-episode" data-value="${sEsc(ep.id)}"` : 'disabled'}>
          <span class="pc-player-ep-code">${code}</span>
          <span class="pc-player-ep-name">${sEsc(titleText)}</span>
          ${ep.isCurrent ? '<span class="pc-player-ep-badge">Actual</span>' : (!ep.playable ? '<span class="pc-player-ep-badge is-muted">Pendiente</span>' : '')}
        </button>
      `;
    }).join('');

    drawer.innerHTML = `
      <div class="pc-player-ep-head">
        <span>Episodios</span>
        <button type="button" class="pc-player-stats-close" data-player-action="close-episodes" aria-label="Cerrar lista de episodios">×</button>
      </div>
      ${tabsHtml}
      <div class="pc-player-ep-list">${listHtml}</div>
    `;
  }

  function updateNextEpisodeCard(visibleState, remainingSecs) {
    const s = store();
    const card = s?.getEl('pc-player-next-ep-card');
    const lbl = s?.getEl('pc-player-next-ep-label');
    if (!s || !card) return;
    const nextEp = s.state.info?.nextEpisode;
    if (!nextEp || !visibleState) {
      card.style.display = 'none';
      return;
    }
    card.style.display = 'flex';
    if (lbl) {
      const epText = nextEp.subtitle || nextEp.title || 'Siguiente episodio';
      lbl.textContent = remainingSecs > 0
        ? `Siguiente en ${remainingSecs}s · ${epText}`
        : `Siguiente: ${epText}`;
    }
  }

  function showNextEpisodeCountdown(remainingSecs) {
    updateNextEpisodeCard(1, remainingSecs);
  }

  function updateErrorBox() {
    const s = store();
    const box = s?.getEl('pc-player-error-box');
    const titleEl = s?.getEl('pc-player-error-title');
    const descEl = s?.getEl('pc-player-error-desc');
    const transcodeBtn = s?.getEl('pc-player-err-transcode-btn');
    const installFfmpegBtn = s?.getEl('pc-player-err-install-ffmpeg-btn');
    const ffmpegBtn = s?.getEl('pc-player-goto-ffmpeg-btn');
    if (!s || !box) return;

    const err = s.state.lastError;
    if (!err) {
      box.style.display = 'none';
      return;
    }
    box.style.display = 'flex';
    if (titleEl) titleEl.textContent = err.title || 'Error de reproducción';
    if (descEl) descEl.textContent = err.desc || '';
    if (transcodeBtn) transcodeBtn.style.display = err.canForceTranscode ? 'inline-flex' : 'none';
    if (installFfmpegBtn) {
      installFfmpegBtn.style.display = err.needsFfmpeg ? 'inline-flex' : 'none';
      installFfmpegBtn.disabled = false;
      installFfmpegBtn.textContent = 'Instalar ffmpeg y reintentar';
    }
    if (ffmpegBtn) ffmpegBtn.style.display = err.needsFfmpeg ? 'inline-flex' : 'none';
  }

  function renderStatsPanel() {
    const s = store();
    const e = engine();
    const panel = s?.getEl('pc-player-stats-panel');
    const video = s?.getEl('pc-player-video');
    if (!s || !e || !panel || !video) return;

    if (!s.state.statsVisible || !s.state.isOpen) {
      panel.style.display = 'none';
      return;
    }
    panel.style.display = 'block';
    const info = s.state.info || {};
    const res = info.videoWidth && info.videoHeight
      ? `${info.videoWidth}×${info.videoHeight}`
      : (video.videoWidth ? `${video.videoWidth}×${video.videoHeight}` : '—');
    const vCodec = (info.videoCodec || '—').toUpperCase();
    const aCodec = (info.audioCodec || '—').toUpperCase();
    const pix = info.videoPixFmt || '—';
    const effAccel = info.effectiveAccelMode || info.playerPrefs?.accelMode || 'auto';
    const mode = s.state.isTranscoding
      ? `Transcode ${effAccel === 'software' || effAccel === 'auto' ? 'SW' : effAccel.toUpperCase()} (${s.state.quality})`
      : 'Directo (HTTP Range)';
    let bufAhead = 0;
    if (video.buffered && video.buffered.length > 0) {
      bufAhead = Math.max(0, video.buffered.end(video.buffered.length - 1) - video.currentTime);
    }
    let framesLabel = '—';
    if (typeof video.getVideoPlaybackQuality === 'function') {
      const q = video.getVideoPlaybackQuality();
      framesLabel = `${q.droppedVideoFrames ?? 0} / ${q.totalVideoFrames ?? 0}`;
    }

    panel.innerHTML = `
      <div class="pc-player-stats-head">
        <span>Diagnóstico de flujo</span>
        <button type="button" class="pc-player-stats-close" data-player-action="toggle-stats" aria-label="Cerrar diagnóstico">×</button>
      </div>
      <div class="pc-player-stats-grid">
        <span>Modo</span><strong>${s.escapeHtmlLite(mode)}</strong>
        <span>Resolución</span><strong>${s.escapeHtmlLite(res)}</strong>
        <span>Códecs</span><strong>${s.escapeHtmlLite(vCodec)} / ${s.escapeHtmlLite(aCodec)}</strong>
        <span>Píxel</span><strong>${s.escapeHtmlLite(pix)}</strong>
        <span>Búfer</span><strong>${bufAhead.toFixed(1)} s</strong>
        <span>Perdidos</span><strong>${framesLabel}</strong>
        <span>Tamaño</span><strong>${s.formatBytesCompact(info.sizeBytes)}</strong>
      </div>
    `;
  }

  function toggleStatsPanel(forceVal = null) {
    const s = store();
    if (!s) return;
    const next = forceVal === null ? !s.state.statsVisible : Boolean(forceVal);
    s.setState({ statsVisible: next, activeMenu: null });
    if (statsTimer) {
      clearInterval(statsTimer);
      statsTimer = null;
    }
    if (next) {
      renderStatsPanel();
      statsTimer = setInterval(renderStatsPanel, 1000);
    } else {
      renderStatsPanel();
    }
  }

  function renderMenuOption(label, value, isActive, action, extraAttr = '') {
    return `
      <button type="button" class="pc-player-menu-item ${isActive ? 'is-active' : ''}" data-player-action="${action}" data-value="${sEsc(value)}" ${extraAttr}>
        <span class="pc-player-menu-check">${isActive ? ICONS.check : ''}</span>
        <span class="pc-player-menu-label">${sEsc(label)}</span>
      </button>
    `;
  }

  function sEsc(v) {
    return store()?.escapeHtmlLite(v) ?? String(v ?? '');
  }

  function renderSettingsMenu() {
    const s = store();
    const pop = s?.getEl('pc-player-settings-popover');
    if (!s || !pop) return;

    const menu = s.state.activeMenu;
    if (!menu) {
      pop.style.display = 'none';
      return;
    }
    pop.style.display = 'flex';

    const info = s.state.info || {};
    const audioTracks = Array.isArray(info.audioTracks) ? info.audioTracks : [];
    const subTracks = Array.isArray(info.subtitles) ? info.subtitles : [];
    const chapters = Array.isArray(info.chapters) ? info.chapters : [];
    const currentAudio = audioTracks.find((t) => t.index === s.state.audioTrackIndex);
    const currentSub = subTracks.find((t) => t.id === s.state.subtitleTrackId);
    const qLabels = { original: 'Original', '1080p': '1080p', '720p': '720p', '480p': '480p' };
    const aspectLabels = { contain: 'Ajustar', cover: 'Rellenar', fill: 'Estirar' };
    const boostPct = `${Math.round((s.state.audioBoost || 1) * 100)}%`;

    if (menu === 'main') {
      pop.innerHTML = `
        <div class="pc-player-menu-list">
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="quality">
            <span>Calidad</span>
            <span class="pc-player-menu-val">${sEsc(qLabels[s.state.quality] || 'Original')} ${ICONS.chevronRight}</span>
          </button>
          ${audioTracks.length > 0 ? `
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="audio">
            <span>Audio</span>
            <span class="pc-player-menu-val">${sEsc(currentAudio?.label || 'Por defecto')} ${ICONS.chevronRight}</span>
          </button>` : ''}
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="boost">
            <span>Amplificación</span>
            <span class="pc-player-menu-val">${boostPct} ${ICONS.chevronRight}</span>
          </button>
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="subtitles">
            <span>Subtítulos</span>
            <span class="pc-player-menu-val">${sEsc(currentSub ? currentSub.label : 'Desactivados')} ${ICONS.chevronRight}</span>
          </button>
          ${chapters.length > 0 ? `
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="chapters">
            <span>Capítulos</span>
            <span class="pc-player-menu-val">${chapters.length} ${ICONS.chevronRight}</span>
          </button>` : ''}
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="speed">
            <span>Velocidad</span>
            <span class="pc-player-menu-val">${s.state.playbackRate}x ${ICONS.chevronRight}</span>
          </button>
          <button type="button" class="pc-player-menu-row" data-player-action="open-submenu" data-value="aspect">
            <span>Pantalla</span>
            <span class="pc-player-menu-val">${sEsc(aspectLabels[s.state.aspectRatio] || 'Ajustar')} ${ICONS.chevronRight}</span>
          </button>
          <div class="pc-player-menu-divider"></div>
          <button type="button" class="pc-player-menu-row" data-player-action="toggle-stats">
            <span>Estadísticas técnicas</span>
            <span class="pc-player-menu-val">${s.state.statsVisible ? 'Activadas' : 'Ocultas'}</span>
          </button>
          <button type="button" class="pc-player-menu-row" data-player-action="open-external">
            <span>Abrir en reproductor externo</span>
            <span class="pc-player-menu-val">${ICONS.chevronRight}</span>
          </button>
        </div>
      `;
      return;
    }

    let headerTitle = 'Ajustes';
    let bodyHtml = '';

    if (menu === 'quality') {
      headerTitle = 'Calidad de vídeo';
      bodyHtml = ['original', '1080p', '720p', '480p']
        .map((q) => renderMenuOption(q === 'original' ? 'Original (directo si es posible)' : `${q} (transcodificación)`, q, s.state.quality === q, 'set-quality'))
        .join('');
    } else if (menu === 'audio') {
      headerTitle = 'Pista de audio';
      bodyHtml = audioTracks
        .map((tr) => renderMenuOption(tr.label || `Pista ${tr.index + 1}`, String(tr.index), tr.index === s.state.audioTrackIndex, 'set-audio'))
        .join('');
    } else if (menu === 'boost') {
      headerTitle = 'Amplificación de audio';
      bodyHtml = [
        [1, '100% (Normal)'],
        [1.25, '125%'],
        [1.5, '150%'],
        [1.75, '175%'],
        [2, '200% (Máxima)'],
      ].map(([val, lbl]) => renderMenuOption(lbl, String(val), Number(s.state.audioBoost) === val, 'set-boost')).join('');
    } else if (menu === 'chapters') {
      headerTitle = 'Capítulos';
      bodyHtml = chapters.map((ch) => `
        <button type="button" class="pc-player-menu-row" data-player-action="seek-chapter" data-value="${ch.startSeconds}">
          <span>${sEsc(ch.title)}</span>
          <span class="pc-player-menu-val">${s.formatPlayerTime(ch.startSeconds)}</span>
        </button>
      `).join('');
    } else if (menu === 'speed') {
      headerTitle = 'Velocidad';
      bodyHtml = [0.75, 1, 1.25, 1.5, 2]
        .map((r) => renderMenuOption(r === 1 ? '1.0x (Normal)' : `${r}x`, String(r), Number(s.state.playbackRate) === r, 'set-speed'))
        .join('');
    } else if (menu === 'aspect') {
      headerTitle = 'Relación de aspecto';
      bodyHtml = [
        ['contain', 'Ajustar (original)'],
        ['cover', 'Rellenar pantalla'],
        ['fill', 'Estirar'],
      ].map(([val, lbl]) => renderMenuOption(lbl, val, s.state.aspectRatio === val, 'set-aspect')).join('');
    } else if (menu === 'subtitles') {
      headerTitle = 'Subtítulos';
      const offsetSecs = (s.state.subtitleOffsetMs / 1000).toFixed(1);
      const offsetStr = `${s.state.subtitleOffsetMs > 0 ? '+' : ''}${offsetSecs}s`;
      const isExternalSub = Boolean(
        s.state.subtitleTrackId
        && s.state.subtitleTrackId !== 'off'
        && !String(s.state.subtitleTrackId).startsWith('embedded:')
      );
      const canBakeOffset = isExternalSub && s.state.subtitleOffsetMs !== 0 && Boolean(s.state.info?.mediaId);
      const canOpenSubModal = (s.state.source === 'movie' || s.state.source === 'episode')
        && Boolean(s.state.info?.mediaId)
        && typeof window.openSubtitlesModal === 'function';
      const tracksHtml = [
        renderMenuOption('Desactivados', 'off', !s.state.subtitleTrackId || s.state.subtitleTrackId === 'off', 'set-subtitle'),
        ...subTracks.map((tr) => renderMenuOption(tr.label || tr.id, tr.id, s.state.subtitleTrackId === tr.id, 'set-subtitle')),
      ].join('');
      bodyHtml = `
        <div class="pc-player-menu-list">${tracksHtml}</div>
        <div class="pc-player-menu-divider"></div>
        <div class="pc-player-sub-extra">
          <div class="pc-player-pop-row">
            <span>Sincronización</span>
            <div class="pc-player-sync-controls">
              <button type="button" class="pc-player-btn pc-player-btn--xs" data-player-action="sub-offset" data-value="-500">-0.5s</button>
              <span class="pc-player-sync-val">${offsetStr}</span>
              <button type="button" class="pc-player-btn pc-player-btn--xs" data-player-action="sub-offset" data-value="500">+0.5s</button>
              <button type="button" class="pc-player-btn pc-player-btn--xs" data-player-action="sub-offset" data-value="reset" title="Restablecer">↺</button>
              ${canBakeOffset ? '<button type="button" class="pc-player-btn pc-player-btn--xs is-active" data-player-action="bake-sub-offset" title="Guardar este desplazamiento directamente en el archivo .srt">Fijar</button>' : ''}
            </div>
          </div>
          <div class="pc-player-pop-row">
            <span>Tamaño</span>
            <div class="pc-player-sync-controls">
              ${[['small', 'S'], ['medium', 'M'], ['large', 'L']].map(([sz, txt]) =>
                `<button type="button" class="pc-player-btn pc-player-btn--xs ${s.state.subtitleSize === sz ? 'is-active' : ''}" data-player-action="set-sub-size" data-value="${sz}">${txt}</button>`
              ).join('')}
            </div>
          </div>
          <div class="pc-player-pop-row">
            <span>Color</span>
            <div class="pc-player-sync-controls">
              ${[['white', 'Blanco'], ['yellow', 'Amarillo'], ['cyan', 'Cian']].map(([col, txt]) =>
                `<button type="button" class="pc-player-btn pc-player-btn--xs ${s.state.subtitleColor === col ? 'is-active' : ''}" data-player-action="set-sub-color" data-value="${col}">${txt}</button>`
              ).join('')}
            </div>
          </div>
          <div class="pc-player-pop-row">
            <span>Fondo</span>
            <div class="pc-player-sync-controls">
              ${[['translucent', 'Suave'], ['solid', 'Negro'], ['none', 'Sin']].map(([bg, txt]) =>
                `<button type="button" class="pc-player-btn pc-player-btn--xs ${s.state.subtitleBg === bg ? 'is-active' : ''}" data-player-action="set-sub-bg" data-value="${bg}">${txt}</button>`
              ).join('')}
            </div>
          </div>
          <div class="pc-player-pop-row">
            <span>Posición</span>
            <div class="pc-player-sync-controls">
              ${[['normal', 'Normal'], ['high', 'Alta'], ['top', 'Arriba']].map(([pos, txt]) =>
                `<button type="button" class="pc-player-btn pc-player-btn--xs ${s.state.subtitlePos === pos ? 'is-active' : ''}" data-player-action="set-sub-pos" data-value="${pos}">${txt}</button>`
              ).join('')}
            </div>
          </div>
          ${canOpenSubModal ? `
          <div class="pc-player-menu-divider"></div>
          <button type="button" class="pc-player-menu-item" data-player-action="open-sub-modal" style="width:100%;">
            <span>Buscar / cambiar subtítulos…</span>
          </button>
          ` : ''}
        </div>
      `;
    }

    pop.innerHTML = `
      <button type="button" class="pc-player-menu-back" data-player-action="open-submenu" data-value="main">
        ${ICONS.chevronLeft}
        <span>${sEsc(headerTitle)}</span>
      </button>
      <div class="pc-player-menu-list">${bodyHtml}</div>
    `;
  }

  function initUiSubscription() {
    const s = store();
    if (!s) return;
    s.subscribe((_, patch) => {
      if ('title' in patch || 'subtitle' in patch || 'isTranscoding' in patch || 'quality' in patch) {
        updateHeaderText();
      }
      if ('activeMenu' in patch || 'info' in patch) {
        renderSettingsMenu();
      }
      if ('info' in patch || 'totalDurationSeconds' in patch) {
        renderChapterMarkers();
      }
      if ('episodesDrawerOpen' in patch || 'episodesDrawerSeason' in patch || 'info' in patch) {
        renderEpisodesDrawer();
      }
      if ('lastError' in patch) {
        updateErrorBox();
      }
      if ('isOpen' in patch && !s.state.isOpen && statsTimer) {
        clearInterval(statsTimer);
        statsTimer = null;
        renderStatsPanel();
      }
    });
  }

  window.VideodromePlayer = window.VideodromePlayer || {};
  window.VideodromePlayer.ui = {
    showOsd,
    flashCenterIcon,
    flashSeekRipple,
    resetIdleTimer,
    updateHeaderText,
    updatePlayButtonUi,
    updateVolumeUi,
    updateFullscreenButtonUi,
    updateProgressUi,
    updateNextEpisodeCard,
    showNextEpisodeCountdown,
    findChapterAtTime,
    renderChapterMarkers,
    renderEpisodesDrawer,
    renderSettingsMenu,
    toggleStatsPanel,
    initUiSubscription,
  };
})();
