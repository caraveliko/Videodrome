/* ==========================================================================
   Videodrome — Almacén de Estado Reactivo del Reproductor de Vídeo
   Regla de idioma: todos los comentarios están redactados en español de España.
   ========================================================================== */

(() => {
  'use strict';

  const DEFAULT_BRIGHTNESS = 1;
  const SUB_VISUAL_PREFS_KEY = 'videodrome_player_sub_prefs';

  function loadSubtitleVisualPrefs() {
    try {
      const raw = localStorage.getItem(SUB_VISUAL_PREFS_KEY);
      if (!raw) return { color: 'white', bg: 'translucent', pos: 'normal' };
      const parsed = JSON.parse(raw);
      return {
        color: ['white', 'yellow', 'cyan'].includes(parsed?.color) ? parsed.color : 'white',
        bg: ['translucent', 'solid', 'none'].includes(parsed?.bg) ? parsed.bg : 'translucent',
        pos: ['normal', 'high', 'top'].includes(parsed?.pos) ? parsed.pos : 'normal',
      };
    } catch (err) {
      console.debug('[Videodrome Player Store] leyendo preferencias de subtítulos:', err);
      return { color: 'white', bg: 'translucent', pos: 'normal' };
    }
  }

  function saveSubtitleVisualPrefs(color, bg, pos = state.subtitlePos || 'normal') {
    try {
      localStorage.setItem(SUB_VISUAL_PREFS_KEY, JSON.stringify({ color, bg, pos }));
    } catch (err) {
      console.debug('[Videodrome Player Store] guardando preferencias de subtítulos:', err);
    }
  }

  const initialSubPrefs = loadSubtitleVisualPrefs();

  const state = {
    isOpen: false,
    playState: 'idle',
    isLocked: false,
    isIdle: false,
    isFullscreen: false,
    isDraggingProgress: false,
    activeMenu: null,
    statsVisible: false,
    episodesDrawerOpen: false,
    episodesDrawerSeason: null,
    source: null,
    id: null,
    title: '',
    subtitle: '',
    info: null,
    isTranscoding: false,
    quality: 'original',
    seekOffsetSeconds: 0,
    totalDurationSeconds: 0,
    audioTrackIndex: 0,
    audioBoost: 1,
    subtitleTrackId: null,
    subtitleOffsetMs: 0,
    subtitleSize: 'medium',
    subtitleColor: initialSubPrefs.color,
    subtitleBg: initialSubPrefs.bg,
    subtitlePos: initialSubPrefs.pos,
    aspectRatio: 'contain',
    playbackRate: 1,
    brightness: DEFAULT_BRIGHTNESS,
    resumePendingSeconds: 0,
    pendingSeekSeconds: null,
    resumeEnabled: true,
    lastProgressSaveMs: 0,
    hasTriedTranscodeFallback: false,
    hasRetriedNetworkError: false,
    autoNextTimer: null,
    autoNextRemaining: 0,
    lastError: null,
  };

  const listeners = new Set();

  function getEl(id) {
    return document.getElementById(id);
  }

  function syncOverlayAttributes() {
    const overlay = getEl('pc-player-overlay');
    if (!overlay) return;
    overlay.classList.toggle('is-open', state.isOpen);
    overlay.classList.toggle('is-idle', state.isIdle);
    overlay.classList.toggle('is-locked', state.isLocked);
    overlay.dataset.state = state.playState;
    overlay.dataset.idle = state.isIdle ? 'true' : 'false';
    overlay.dataset.locked = state.isLocked ? 'true' : 'false';
    overlay.dataset.fullscreen = state.isFullscreen ? 'true' : 'false';
    overlay.dataset.transcode = state.isTranscoding ? 'true' : 'false';
    overlay.dataset.subSize = state.subtitleSize || 'medium';
    overlay.dataset.subColor = state.subtitleColor || 'white';
    overlay.dataset.subBg = state.subtitleBg || 'translucent';
    overlay.dataset.subPos = state.subtitlePos || 'normal';
    overlay.dataset.hasEpisodes = (Array.isArray(state.info?.seriesEpisodes) && state.info.seriesEpisodes.length > 1)
      ? 'true'
      : 'false';
    overlay.dataset.episodesOpen = state.episodesDrawerOpen ? 'true' : 'false';
    overlay.dataset.menu = state.activeMenu || 'closed';
  }

  function setState(patch) {
    Object.assign(state, patch);
    syncOverlayAttributes();
    for (const fn of listeners) {
      try {
        fn(state, patch);
      } catch (err) {
        console.debug('[Videodrome Player Store] error en suscriptor:', err);
      }
    }
  }

  function subscribe(fn) {
    if (typeof fn === 'function') {
      listeners.add(fn);
      return () => listeners.delete(fn);
    }
    return () => {};
  }

  function resetSessionState() {
    setState({
      isOpen: false,
      playState: 'idle',
      isLocked: false,
      isIdle: false,
      isFullscreen: false,
      isDraggingProgress: false,
      activeMenu: null,
      statsVisible: false,
      episodesDrawerOpen: false,
      episodesDrawerSeason: null,
      source: null,
      id: null,
      title: '',
      subtitle: '',
      info: null,
      isTranscoding: false,
      quality: 'original',
      seekOffsetSeconds: 0,
      totalDurationSeconds: 0,
      audioTrackIndex: 0,
      audioBoost: 1,
      subtitleTrackId: null,
      subtitleOffsetMs: 0,
      resumePendingSeconds: 0,
      pendingSeekSeconds: null,
      brightness: DEFAULT_BRIGHTNESS,
      hasTriedTranscodeFallback: false,
      hasRetriedNetworkError: false,
      lastError: null,
    });
  }

  function buildAuthQuery(extraParams = {}) {
    const params = new URLSearchParams();
    if (typeof client !== 'undefined' && client && client.token) {
      params.set('token', client.token);
    }
    for (const [k, v] of Object.entries(extraParams)) {
      if (v !== undefined && v !== null && v !== '') {
        params.set(k, String(v));
      }
    }
    const qs = params.toString();
    return qs ? `?${qs}` : '';
  }

  function formatPlayerTime(totalSeconds) {
    if (!Number.isFinite(totalSeconds) || totalSeconds < 0) return '00:00';
    const secs = Math.floor(totalSeconds);
    const h = Math.floor(secs / 3600);
    const m = Math.floor((secs % 3600) / 60);
    const s = secs % 60;
    const mm = String(m).padStart(2, '0');
    const ss = String(s).padStart(2, '0');
    return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
  }

  function formatBytesCompact(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    const idx = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
    return `${(bytes / (1024 ** idx)).toFixed(idx >= 2 ? 2 : 0)} ${units[idx]}`;
  }

  function escapeHtmlLite(str) {
    return String(str ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  window.VideodromePlayer = window.VideodromePlayer || {};
  window.VideodromePlayer.store = {
    state,
    getEl,
    setState,
    subscribe,
    syncOverlayAttributes,
    resetSessionState,
    saveSubtitleVisualPrefs,
    buildAuthQuery,
    formatPlayerTime,
    formatBytesCompact,
    escapeHtmlLite,
  };
})();
