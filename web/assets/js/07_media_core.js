// Videodrome WebUI — Núcleo de la biblioteca multimedia Cine y Series (Servarr nativo).
// Extraído de web/index.html.

// ==========================================
// GESTIÓN DE CINE & SERIES (SERVARR NATIVO)
// ==========================================
let mediaLibraryItems = [];
let currentMediaTypeFilter = 'all';
let currentMediaStatusFilter = 'all';
let mediaLibraryLoaded = false;
let mediaLibraryLoading = false;
let mediaLibraryReqSeq = 0;
let mediaLibraryRetryTimer = null;

async function loadMediaLibrary() {
  const reqSeq = ++mediaLibraryReqSeq;
  mediaLibraryLoading = true;
  if (mediaLibraryRetryTimer) {
    clearTimeout(mediaLibraryRetryTimer);
    mediaLibraryRetryTimer = null;
  }
  try {
    const res = await client.call('media.list', {});
    if (reqSeq !== mediaLibraryReqSeq) return;
    mediaLibraryItems = Array.isArray(res) ? res : (res && res.items ? res.items : []);
    mediaLibraryLoaded = true;
    updateMediaCounters();
    updateMediaDiskSpace();
    if (currentMediaSubView === 'calendar') {
      loadCalendarView();
    } else {
      renderMediaCards();
    }
  } catch (err) {
    console.error('Error cargando biblioteca:', err);
    if (!mediaLibraryLoaded && client.ws && client.ws.readyState === WebSocket.OPEN && !mediaLibraryRetryTimer) {
      mediaLibraryRetryTimer = setTimeout(() => {
        mediaLibraryRetryTimer = null;
        loadMediaLibrary();
      }, 1500);
    }
  } finally {
    if (reqSeq === mediaLibraryReqSeq) {
      mediaLibraryLoading = false;
    }
  }
}

function updateMediaCounters() {
  const total = mediaLibraryItems.length;
  const movies = mediaLibraryItems.filter(i => i.mediaType === 'movie').length;
  const tv = mediaLibraryItems.filter(i => i.mediaType === 'tv').length;
  const completed = mediaLibraryItems.filter(i => i.status === 'completed').length;
  const downloading = mediaLibraryItems.filter(i => i.status === 'downloading').length;
  const wanted = mediaLibraryItems.filter(i => i.status === 'wanted').length;
  const unreleased = mediaLibraryItems.filter(i => i.status === 'unreleased').length;

  const setEl = (id, val) => { const el = document.getElementById(id); if (el) el.textContent = `(${val})`; };
  const setBadge = (id, val) => { const el = document.getElementById(id); if (el) el.textContent = String(val); };
  setBadge('count-media-all', total);
  setBadge('count-media-movie', movies);
  setBadge('count-media-tv', tv);
  setBadge('count-media-quick-downloading', downloading);
  setEl('count-media-completed', completed);
  setEl('count-media-downloading', downloading);
  setEl('count-media-wanted', wanted);
  setEl('count-media-unreleased', unreleased);
  document.querySelector('#media-quick-filters [data-mquick="downloading"]')?.classList.toggle('has-live', downloading > 0);
  if (typeof window.syncShellNavigationState === 'function') {
    window.syncShellNavigationState();
  }
}

/**
 * Sincroniza el estado activo de las pestañas rápidas de Filmoteca.
 */
function syncQuickMediaFilterPills() {
  let activePreset = '';
  if (currentMediaStatusFilter === 'downloading' && currentMediaTypeFilter === 'all') {
    activePreset = 'downloading';
  } else if (currentMediaStatusFilter === 'all') {
    activePreset = currentMediaTypeFilter;
  }
  document.querySelectorAll('#media-quick-filters button[data-mquick]').forEach((b) => {
    const isActive = b.dataset.mquick === activePreset;
    b.classList.toggle('active', isActive);
    b.setAttribute('aria-pressed', isActive ? 'true' : 'false');
  });
}

/**
 * Aplica un filtro rápido visible desde las pestañas superiores de Filmoteca.
 */
function applyQuickMediaFilter(preset) {
  if (preset === 'downloading') {
    currentMediaTypeFilter = 'all';
    currentMediaStatusFilter = 'downloading';
  } else {
    currentMediaTypeFilter = preset === 'movie' || preset === 'tv' ? preset : 'all';
    currentMediaStatusFilter = 'all';
  }
  document.querySelectorAll('#media-status-filters button').forEach(b => {
    b.classList.toggle('active', b.dataset.mstatus === currentMediaStatusFilter);
  });
  syncQuickMediaFilterPills();
  if (typeof syncMediaStatusDropdownUI === 'function') {
    syncMediaStatusDropdownUI();
  }
  renderMediaCards();
}

function filterMediaByType(type) {
  currentMediaTypeFilter = type;
  document.querySelectorAll('#media-type-filters button').forEach(b => {
    const active = b.dataset.mtype === type;
    b.classList.toggle('active', active);
    b.setAttribute('aria-pressed', active ? 'true' : 'false');
  });
  syncQuickMediaFilterPills();
  renderMediaCards();
}

function filterMediaByStatus(status) {
  currentMediaStatusFilter = status;
  document.querySelectorAll('#media-status-filters button').forEach(b => {
    b.classList.toggle('active', b.dataset.mstatus === status);
  });
  syncQuickMediaFilterPills();
  renderMediaCards();
}

function filterMediaCards() {
  renderMediaCards();
}

// Sub-Vistas de Filmoteca (Cartelera vs Cola vs Calendario)
let currentMediaSubView = 'library';
let calendarDate = new Date();
let calendarViewMode = 'list';
try {
  const savedCalMode = localStorage.getItem('pulsecore_calendar_view_mode');
  if (savedCalMode === 'grid' || savedCalMode === 'list') {
    calendarViewMode = savedCalMode;
  }
} catch (err) {
  console.debug('No se pudo leer pulsecore_calendar_view_mode:', err);
}
let lastCalendarEvents = [];
let lastCalendarYear = calendarDate.getFullYear();
let lastCalendarMonth = calendarDate.getMonth();
let liveDownloadsStripCollapsed = false;

function switchMediaSubView(view) {
  currentMediaSubView = view;
  document.getElementById('btn-subview-library')?.classList.toggle('active', view === 'library');
  document.getElementById('btn-subview-queue')?.classList.toggle('active', view === 'queue');
  document.getElementById('btn-subview-calendar')?.classList.toggle('active', view === 'calendar');

  const libEl = document.getElementById('media-library-view-wrap');
  const queueEl = document.getElementById('tab-downloads');
  const calEl = document.getElementById('media-calendar-view-wrap');
  if (libEl) libEl.style.display = view === 'library' ? 'block' : 'none';
  if (queueEl) queueEl.style.display = view === 'queue' ? 'flex' : 'none';
  if (calEl) calEl.style.display = view === 'calendar' ? 'block' : 'none';

  if (view !== 'library' && typeof window.clearMediaAmbientBackdrop === 'function') {
    window.clearMediaAmbientBackdrop();
  }

  if (view === 'calendar') {
    loadCalendarView();
  } else if (view === 'queue') {
    renderDownloadsTable();
  } else if (!mediaLibraryLoaded) {
    loadMediaLibrary();
  } else {
    renderMediaCards();
  }
}

window.openDownloadInQueue = function(id) {
  const tabBtn = document.querySelector('.nav-btn[data-tab="tab-media"]');
  if (tabBtn && !tabBtn.classList.contains('active')) {
    tabBtn.click();
  }
  switchMediaSubView('queue');
  if (id) {
    setTimeout(() => {
      if (typeof selectDownload === 'function') selectDownload(id);
    }, 80);
  }
};

window.toggleLiveDownloadsStrip = function() {
  liveDownloadsStripCollapsed = !liveDownloadsStripCollapsed;
  const strip = document.getElementById('media-live-downloads-strip');
  const btn = document.getElementById('btn-toggle-live-strip');
  if (strip) strip.classList.toggle('collapsed', liveDownloadsStripCollapsed);
  if (btn) btn.textContent = liveDownloadsStripCollapsed ? '▸' : '▾';
};

function renderLiveDownloadsStrip(allDownloads) {
  const list = Array.isArray(allDownloads) ? allDownloads : [];
  const activeOrPending = list.filter(item => {
    const dl = item.snapshot || item;
    const st = (dl.status || '').toLowerCase();
    return st === 'downloading' || st === 'verifying' || st === 'completing' || st === 'waiting' || st === 'queued' || st === 'paused' || Boolean(dl.completionStage || dl.completion_stage);
  });
  const downloadingNow = activeOrPending.filter(item => {
    const dl = item.snapshot || item;
    const st = (dl.status || '').toLowerCase();
    return st === 'downloading' || st === 'verifying' || st === 'completing' || Boolean(dl.completionStage || dl.completion_stage);
  });

  const queueCountEl = document.getElementById('subview-queue-count');
  if (queueCountEl) queueCountEl.textContent = String(list.length);

  const navBadge = document.getElementById('nav-media-active-badge');
  if (navBadge) {
    if (downloadingNow.length > 0) {
      navBadge.textContent = String(downloadingNow.length);
      navBadge.style.display = 'inline-flex';
    } else {
      navBadge.style.display = 'none';
    }
  }

  const strip = document.getElementById('media-live-downloads-strip');
  const grid = document.getElementById('media-live-downloads-grid');
  const summary = document.getElementById('live-dl-strip-summary');
  if (!strip || !grid) return;

  if (activeOrPending.length === 0) {
    strip.style.display = 'none';
    grid.innerHTML = '';
    return;
  }

  strip.style.display = 'block';
  const totalRate = downloadingNow.reduce((acc, item) => {
    const dl = item.snapshot || item;
    return acc + (dl.downloadRateBps || dl.download_rate_bps || 0);
  }, 0);

  if (summary) {
    summary.textContent = totalRate > 0
      ? `${activeOrPending.length} en curso · ${formatSpeed(totalRate)}`
      : `${activeOrPending.length} en cola`;
  }

  // Priorizar las que descargan ahora
  const sorted = [...activeOrPending].sort((a, b) => {
    const da = a.snapshot || a;
    const db = b.snapshot || b;
    return (db.downloadRateBps || db.download_rate_bps || 0) - (da.downloadRateBps || da.download_rate_bps || 0);
  });

  const topItems = sorted.slice(0, 6);
  const nextIds = topItems.map(item => String((item.snapshot || item).id || item.id || ''));
  const existingCards = Array.from(grid.querySelectorAll('.live-dl-card'));
  const canPatchInPlace = existingCards.length === nextIds.length &&
    existingCards.every((card, idx) => (card.dataset.downloadId || '') === nextIds[idx]);

  if (canPatchInPlace) {
    topItems.forEach((item, idx) => {
      const dl = item.snapshot || item;
      const card = existingCards[idx];
      const rawName = dl.fileName || dl.file_name || 'Archivo';
      const total = dl.totalBytes || dl.total_bytes || 0;
      const received = dl.receivedBytes || dl.received_bytes || 0;
      const pct = total > 0 ? Math.min(100, (received / total) * 100) : (dl.progress ? Math.min(100, dl.progress * 100) : 0);
      const speed = dl.downloadRateBps || dl.download_rate_bps || 0;
      const sources = dl.sourceCount || dl.source_count || 0;
      const st = (dl.status || '').toLowerCase();
      const stageMeta = typeof getDownloadCompletionStageMeta === 'function' ? getDownloadCompletionStageMeta(dl) : { active: false };
      const leftStatusText = stageMeta.active
        ? stageMeta.pipelineTitle.replace(/^Paso \d\/\d · /, '')
        : (speed > 0 ? formatSpeed(speed) : (st === 'paused' ? 'En pausa' : 'Esperando'));

      card.classList.toggle('is-paused', st === 'paused');
      const pctEl = card.querySelector('.live-dl-pct');
      if (pctEl) pctEl.textContent = `${pct.toFixed(1)}%`;
      const barFill = card.querySelector('.live-dl-bar-fill');
      if (barFill) {
        barFill.style.width = `${pct.toFixed(1)}%`;
        barFill.classList.toggle('completing', !!(stageMeta.active || st === 'completing'));
        barFill.classList.toggle('paused', st === 'paused' && !stageMeta.active);
      }
      const statusEl = card.querySelector('.live-dl-status-text');
      if (statusEl) statusEl.textContent = leftStatusText;
      const sourcesEl = card.querySelector('.live-dl-sources-text');
      if (sourcesEl) sourcesEl.textContent = `${sources} ${sources === 1 ? 'fuente' : 'fuentes'}`;
    });
    if (typeof window.syncLiveDownloadsRail === 'function') {
      window.syncLiveDownloadsRail();
    }
    return;
  }

  grid.innerHTML = topItems.map(item => {
    const dl = item.snapshot || item;
    const id = dl.id || item.id || '';
    const rawName = dl.fileName || dl.file_name || 'Archivo';
    const rawClean = rawName.replace(/^⚡ \[Torrent\]\s*/i, '').replace(/^\[Torrent\]\s*/i, '');
    const displayName = fixMojibake(rawClean);
    const matchedMedia = typeof window.findMatchingMediaForDownload === 'function'
      ? window.findMatchingMediaForDownload(rawClean, dl.targetPath || dl.target_path || '', id)
      : null;
    const epInfo = typeof window.extractSeasonEpisodeInfo === 'function'
      ? window.extractSeasonEpisodeInfo(rawClean)
      : { season: null, episode: null, label: '' };
    const titleOnly = matchedMedia && matchedMedia.title ? matchedMedia.title : displayName;
    const coordChip = epInfo.label
      ? `<span class="live-dl-ep-chip">${escapeHtml(epInfo.label)}</span>`
      : (matchedMedia && matchedMedia.year ? `<span class="live-dl-ep-chip">${escapeHtml(String(matchedMedia.year))}</span>` : '');
    const posterSrc = typeof window.resolveDownloadPosterUrl === 'function'
      ? window.resolveDownloadPosterUrl(matchedMedia, epInfo.season)
      : (matchedMedia ? (matchedMedia.posterPath || matchedMedia.posterUrl || '/assets/poster-fallback.svg') : '/assets/poster-fallback.svg');

    const total = dl.totalBytes || dl.total_bytes || 0;
    const received = dl.receivedBytes || dl.received_bytes || 0;
    const pct = total > 0 ? Math.min(100, (received / total) * 100) : (dl.progress ? Math.min(100, dl.progress * 100) : 0);
    const speed = dl.downloadRateBps || dl.download_rate_bps || 0;
    const sources = dl.sourceCount || dl.source_count || 0;
    const st = (dl.status || '').toLowerCase();
    const stageMeta = typeof getDownloadCompletionStageMeta === 'function' ? getDownloadCompletionStageMeta(dl) : { active: false };
    const isTorrent = dl.protocol === 'torrent' || item.protocol === 'torrent' || rawName.startsWith('⚡ [Torrent]');
    const protoTag = isTorrent ? 'BT' : 'eD2k';
    const leftStatusText = stageMeta.active
      ? stageMeta.pipelineTitle.replace(/^Paso \d\/\d · /, '')
      : (speed > 0 ? formatSpeed(speed) : (st === 'paused' ? 'En pausa' : 'Esperando'));

    return `
      <button type="button" class="live-dl-card ${st === 'paused' ? 'is-paused' : ''}" data-media-action="open-download" data-download-id="${escapeHtml(id)}" title="${escapeHtml(displayName)}">
        <img class="live-dl-poster" src="${posterSrc}" alt="" width="32" height="46" loading="lazy" decoding="async" onerror="this.onerror=null;this.src='/assets/poster-fallback.svg';">
        <div class="live-dl-body">
          <div class="live-dl-card-top">
            <span class="live-dl-name">${escapeHtml(titleOnly)}</span>
            <span class="live-dl-pct tabular-nums">${pct.toFixed(1)}%</span>
          </div>
          <div class="live-dl-card-meta tabular-nums">
            <span class="live-dl-meta-left">
              ${coordChip}
              <span class="live-dl-proto-dot ${isTorrent ? 'is-bt' : 'is-ed2k'}">● ${protoTag}</span>
              <span class="live-dl-status-text">${escapeHtml(leftStatusText)}</span>
            </span>
            <span class="live-dl-sources-text">${sources} ${sources === 1 ? 'fuente' : 'fuentes'}</span>
          </div>
        </div>
        <div class="live-dl-bar"><div class="live-dl-bar-fill ${stageMeta.active || st === 'completing' ? 'completing' : (st === 'paused' ? 'paused' : '')}" style="width: ${pct.toFixed(1)}%"></div></div>
      </button>
    `;
  }).join('');
  if (typeof window.syncLiveDownloadsRail === 'function') {
    window.syncLiveDownloadsRail();
  }
}

function attachHorizontalRail(railEl, prevBtn, nextBtn, wrapEl) {
  if (!railEl) return () => {};
  const sync = () => {
    const maxScroll = Math.max(0, railEl.scrollWidth - railEl.clientWidth);
    const hasOverflow = maxScroll > 4;
    if (wrapEl) {
      wrapEl.classList.toggle('is-scrollable', hasOverflow);
    }
    if (prevBtn) {
      if (!wrapEl) prevBtn.style.display = hasOverflow ? 'inline-flex' : 'none';
      prevBtn.disabled = railEl.scrollLeft <= 2;
    }
    if (nextBtn) {
      if (!wrapEl) nextBtn.style.display = hasOverflow ? 'inline-flex' : 'none';
      nextBtn.disabled = railEl.scrollLeft >= maxScroll - 2;
    }
  };

  if (!railEl.dataset.railBound) {
    railEl.dataset.railBound = '1';
    railEl.addEventListener('scroll', sync, { passive: true });
    railEl.addEventListener('wheel', (e) => {
      if (railEl.scrollWidth <= railEl.clientWidth + 2) return;
      if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        e.preventDefault();
        railEl.scrollBy({ left: e.deltaY, behavior: 'auto' });
      }
    }, { passive: false });

    let isDown = false;
    let startX = 0;
    let startLeft = 0;
    let moved = false;

    railEl.addEventListener('mousedown', (e) => {
      if (e.button !== 0 || railEl.scrollWidth <= railEl.clientWidth + 2) return;
      isDown = true;
      moved = false;
      startX = e.pageX;
      startLeft = railEl.scrollLeft;
    });
    window.addEventListener('mousemove', (e) => {
      if (!isDown) return;
      const dx = e.pageX - startX;
      if (Math.abs(dx) > 5) {
        moved = true;
        railEl.classList.add('is-dragging');
        railEl.scrollLeft = startLeft - dx;
      }
    });
    window.addEventListener('mouseup', () => {
      if (!isDown) return;
      isDown = false;
      railEl.classList.remove('is-dragging');
      if (moved) {
        railEl.dataset.suppressClickUntil = String(Date.now() + 120);
      }
    });
    railEl.addEventListener('click', (e) => {
      const until = Number(railEl.dataset.suppressClickUntil || 0);
      if (Date.now() < until) {
        e.preventDefault();
        e.stopPropagation();
      }
    }, true);
    window.addEventListener('resize', sync, { passive: true });
  }
  requestAnimationFrame(sync);
  return sync;
}

window.syncLiveDownloadsRail = () => {
  return attachHorizontalRail(
    document.getElementById('media-live-downloads-grid'),
    document.getElementById('live-dl-prev'),
    document.getElementById('live-dl-next'),
    null
  )();
};

window.scrollLiveDownloadsRail = (delta) => {
  const rail = document.getElementById('media-live-downloads-grid');
  if (rail) rail.scrollBy({ left: Number(delta || 0), behavior: 'smooth' });
};

window.syncSeriesSeasonRail = () => {
  const tabsEl = document.getElementById('series-season-tabs');
  const wrapEl = tabsEl ? tabsEl.closest('.season-rail-wrap') : null;
  return attachHorizontalRail(
    tabsEl,
    document.getElementById('season-rail-prev'),
    document.getElementById('season-rail-next'),
    wrapEl
  )();
};

window.scrollSeasonRail = (delta) => {
  const tabsEl = document.getElementById('series-season-tabs');
  if (tabsEl) tabsEl.scrollBy({ left: Number(delta || 0), behavior: 'smooth' });
};

function changeCalendarMonth(delta) {
  calendarDate.setMonth(calendarDate.getMonth() + delta);
  loadCalendarView();
}

function resetCalendarToCurrentMonth() {
  calendarDate = new Date();
  loadCalendarView();
}

const MONTH_NAMES_ES = [
  'Enero', 'Febrero', 'Marzo', 'Abril', 'Mayo', 'Junio',
  'Julio', 'Agosto', 'Septiembre', 'Octubre', 'Noviembre', 'Diciembre'
];
const DAY_NAMES_ES = [
  'Domingo', 'Lunes', 'Martes', 'Miércoles', 'Jueves', 'Viernes', 'Sábado'
];

const SHORT_DAY_NAMES_MON_ES = ['Lun', 'Mar', 'Mié', 'Jue', 'Vie', 'Sáb', 'Dom'];

/**
 * Cambia entre la vista Lista y la vista Cuadrícula Mensual del calendario.
 */
function setCalendarViewMode(mode) {
  calendarViewMode = mode === 'grid' ? 'grid' : 'list';
  try {
    localStorage.setItem('pulsecore_calendar_view_mode', calendarViewMode);
  } catch (err) {
    console.debug('No se pudo guardar pulsecore_calendar_view_mode:', err);
  }
  syncCalendarViewToggleUI();
  renderCalendarEvents(lastCalendarEvents, lastCalendarYear, lastCalendarMonth);
}

function syncCalendarViewToggleUI() {
  document.getElementById('btn-cal-view-list')?.classList.toggle('active', calendarViewMode === 'list');
  document.getElementById('btn-cal-view-grid')?.classList.toggle('active', calendarViewMode === 'grid');
}

function renderCalendarEvents(list, year, month) {
  const container = document.getElementById('calendar-events-container');
  const emptyMsg = document.getElementById('calendar-empty-msg');
  if (!container) return;

  container.classList.remove('calendar-list-grid');

  const pad = (n) => String(n).padStart(2, '0');
  const todayObj = new Date();
  const todayStr = `${todayObj.getFullYear()}-${pad(todayObj.getMonth() + 1)}-${pad(todayObj.getDate())}`;

  // Agrupar por airDate
  const groups = {};
  for (const item of list) {
    const d = item.episode.airDate || 'Sin fecha';
    if (!groups[d]) groups[d] = [];
    groups[d].push(item);
  }

  if (calendarViewMode === 'grid') {
    container.classList.remove('calendar-list-grid');
    if (emptyMsg) emptyMsg.style.display = 'none';
    const firstOfMonth = new Date(year, month, 1);
    const daysInMonth = new Date(year, month + 1, 0).getDate();
    // Lunes = 0 .. Domingo = 6
    const startOffset = (firstOfMonth.getDay() + 6) % 7;
    const totalCells = Math.ceil((startOffset + daysInMonth) / 7) * 7;

    const headerHtml = SHORT_DAY_NAMES_MON_ES
      .map((d) => `<div class="calendar-grid-weekday">${d}</div>`)
      .join('');

    const cellsHtml = [];
    for (let i = 0; i < totalCells; i++) {
      const dayNum = i - startOffset + 1;
      const inCurrentMonth = dayNum >= 1 && dayNum <= daysInMonth;
      const cellDate = new Date(year, month, dayNum);
      const cellStr = `${cellDate.getFullYear()}-${pad(cellDate.getMonth() + 1)}-${pad(cellDate.getDate())}`;
      const isToday = cellStr === todayStr;
      const isPast = cellStr < todayStr;
      const dayItems = groups[cellStr] || [];

      const itemsHtml = dayItems.map((calItem) => {
        const ep = calItem.episode;
        const epCode = `S${String(ep.seasonNumber).padStart(2, '0')}E${String(ep.episodeNumber).padStart(2, '0')}`;
        const posterSrc = calItem.seriesPosterPath || '';
        const posterHtml = posterSrc
          ? `<img class="calendar-grid-chip-poster" src="${escapeHtml(posterSrc)}" alt="" loading="lazy">`
          : `<span class="calendar-grid-chip-poster is-fallback" aria-hidden="true">TV</span>`;
        let statusClass = 'is-upcoming';
        let statusText = 'Próximamente';
        let shortStatus = 'Próx.';
        if (ep.status === 'completed') {
          statusClass = 'is-completed';
          statusText = 'En disco';
          shortStatus = 'En disco';
        } else if (ep.status === 'downloading') {
          statusClass = 'is-downloading';
          statusText = 'Descargando';
          shortStatus = 'Bajando';
        } else if (isPast || isToday) {
          statusClass = 'is-wanted';
          statusText = 'Emitido · Buscando';
          shortStatus = 'Buscando';
        }
        return `
          <button type="button" class="calendar-grid-chip ${statusClass}" data-media-action="episode-releases" data-media-id="${escapeHtml(ep.mediaId)}" data-title="${escapeHtml(calItem.seriesTitle)}" data-season="${ep.seasonNumber}" data-episode="${ep.episodeNumber}" title="${escapeHtml(calItem.seriesTitle)} ${epCode} · ${escapeHtml(ep.title)} (${statusText})">
            ${posterHtml}
            <span class="calendar-grid-chip-body">
              <span class="calendar-grid-chip-title">${escapeHtml(calItem.seriesTitle)}</span>
              <span class="calendar-grid-chip-meta">
                <span class="calendar-grid-chip-code">${epCode}</span>
                <span class="calendar-grid-chip-status">${shortStatus}</span>
              </span>
            </span>
          </button>
        `;
      }).join('');

      cellsHtml.push(`
        <div class="calendar-grid-cell${inCurrentMonth ? '' : ' is-outside'}${isToday ? ' is-today' : ''}">
          <div class="calendar-grid-day-head">
            <span class="calendar-grid-day-num">${cellDate.getDate()}</span>
            ${isToday ? '<span class="calendar-grid-today-pill">Hoy</span>' : ''}
          </div>
          <div class="calendar-grid-day-events">${itemsHtml}</div>
        </div>
      `);
    }

    container.innerHTML = `
      <div class="calendar-month-grid-wrap">
        <div class="calendar-month-grid">
          ${headerHtml}
          ${cellsHtml.join('')}
        </div>
      </div>
    `;
    return;
  }

  if (list.length === 0) {
    container.classList.remove('calendar-list-grid');
    container.innerHTML = '';
    if (emptyMsg) emptyMsg.style.display = 'block';
    return;
  }
  if (emptyMsg) emptyMsg.style.display = 'none';
  container.classList.add('calendar-list-grid');

  const sortedDates = Object.keys(groups).sort();

  container.innerHTML = sortedDates.map(dateKey => {
    const parts = dateKey.split('-');
    let dayHeader = dateKey;
    let isToday = false;
    let isPast = false;

    if (parts.length === 3) {
      const dObj = new Date(parseInt(parts[0]), parseInt(parts[1]) - 1, parseInt(parts[2]));
      const dayName = DAY_NAMES_ES[dObj.getDay()] || '';
      isToday = dateKey === todayStr;
      isPast = dateKey < todayStr;
      const tag = isToday
        ? '<span class="badge badge-dl" style="margin-left:8px;">★ HOY</span>'
        : (isPast
          ? '<span class="badge badge-wait" style="margin-left:8px;">Emitido</span>'
          : '<span class="badge badge-ed2k" style="margin-left:8px;">Próximo estreno</span>');
      dayHeader = `${dayName}, ${parseInt(parts[2])} de ${MONTH_NAMES_ES[parseInt(parts[1]) - 1]} ${tag}`;
    }

    const dayBorder = isToday ? 'border: 1px solid var(--accent); box-shadow: 0 0 12px rgba(245, 158, 11, 0.2);' : 'border: 1px solid var(--border);';

    const episodesHtml = groups[dateKey].map(calItem => {
      const ep = calItem.episode;
      const epCode = `S${String(ep.seasonNumber).padStart(2, '0')}E${String(ep.episodeNumber).padStart(2, '0')}`;
      const posterSrc = calItem.seriesPosterPath || '';
      const posterHtml = posterSrc
        ? `<img src="${posterSrc}" style="width: 44px; height: 64px; object-fit: cover; border-radius: 4px; border: 1px solid var(--border);">`
        : `<div style="width: 44px; height: 64px; background: #1e293b; border-radius: 4px; display:flex; align-items:center; justify-content:center; font-size:1.2rem;">📺</div>`;

      let badgeHtml = '<span class="badge badge-wait">⚪ Próximamente</span>';
      if (ep.status === 'completed') {
        badgeHtml = '<span class="badge badge-dl">🟢 En Disco</span>';
      } else if (ep.status === 'downloading') {
        badgeHtml = '<span class="badge badge-ed2k">⬇ Descargando</span>';
      } else if (isPast || isToday) {
        badgeHtml = '<span class="badge badge-wait">⚡ Emitido (Buscando)</span>';
      }

      return `
        <div style="display: flex; align-items: center; gap: 12px; background: rgba(255,255,255,0.02); padding: 8px 12px; border-radius: 6px; border: 1px solid rgba(255,255,255,0.05);">
          ${posterHtml}
          <div style="flex: 1; min-width: 0;">
            <div style="font-weight: 700; font-size: 0.92rem; color: #fff; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">
              ${escapeHtml(calItem.seriesTitle)} <span style="color: var(--accent); font-family: var(--font-mono); font-weight: 600;">${epCode}</span>
            </div>
            <div style="font-size: 0.8rem; color: var(--text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">
              ${escapeHtml(ep.title)}
            </div>
          </div>
          <div style="display: flex; align-items: center; gap: 8px; flex-shrink: 0;">
            ${badgeHtml}
            <button class="btn btn-sm" data-media-action="episode-releases" data-media-id="${escapeHtml(ep.mediaId)}" data-title="${escapeHtml(calItem.seriesTitle)}" data-season="${ep.seasonNumber}" data-episode="${ep.episodeNumber}" title="Buscar fuentes">🔍 Fuentes</button>
            ${ep.status === 'completed' ? `<button class="btn btn-sm" data-media-action="open-subtitles" data-media-id="${escapeHtml(ep.mediaId)}" data-title="${escapeHtml(calItem.seriesTitle + ' ' + epCode)}" data-is-movie="0" data-season="${ep.seasonNumber}" data-episode="${ep.episodeNumber}" data-path="${escapeHtml(ep.filePath || '')}" title="Subtítulos">💬 Subs</button>` : ''}
          </div>
        </div>
      `;
    }).join('');

    return `
      <div style="background: var(--card-bg); ${dayBorder} border-radius: 8px; padding: 12px 14px;">
        <div style="font-weight: 700; font-size: 0.92rem; color: var(--text); margin-bottom: 10px; display: flex; align-items: center;">
          📅 ${dayHeader}
        </div>
        <div style="display: flex; flex-direction: column; gap: 8px;">
          ${episodesHtml}
        </div>
      </div>
    `;
  }).join('');
}

async function loadCalendarView() {
  const year = calendarDate.getFullYear();
  const month = calendarDate.getMonth();
  lastCalendarYear = year;
  lastCalendarMonth = month;
  syncCalendarViewToggleUI();

  const monthLabelEl = document.getElementById('calendar-current-month-label');
  if (monthLabelEl) {
    monthLabelEl.textContent = `${MONTH_NAMES_ES[month]} ${year}`;
  }

  const container = document.getElementById('calendar-events-container');
  const emptyMsg = document.getElementById('calendar-empty-msg');
  if (!container) return;

  container.classList.remove('calendar-list-grid');

  container.innerHTML = `
    <div class="skeleton-stack">
      <div class="skeleton-row"><div class="skeleton-thumb"></div><div class="skeleton-lines"><div class="skeleton-line w-60"></div><div class="skeleton-line w-40"></div></div></div>
      <div class="skeleton-row"><div class="skeleton-thumb"></div><div class="skeleton-lines"><div class="skeleton-line w-80"></div><div class="skeleton-line w-40"></div></div></div>
      <div class="skeleton-row"><div class="skeleton-thumb"></div><div class="skeleton-lines"><div class="skeleton-line w-60"></div><div class="skeleton-line w-40"></div></div></div>
      <div class="skeleton-caption">Cargando emisiones para ${MONTH_NAMES_ES[month]}...</div>
    </div>
  `;

  const endDay = new Date(year, month + 1, 0);
  const pad = (n) => String(n).padStart(2, '0');
  const startDateStr = `${year}-${pad(month + 1)}-01`;
  const endDateStr = `${year}-${pad(month + 1)}-${pad(endDay.getDate())}`;

  try {
    const events = await client.call('media.calendar', { startDate: startDateStr, endDate: endDateStr });
    lastCalendarEvents = Array.isArray(events) ? events : [];
    renderCalendarEvents(lastCalendarEvents, year, month);
  } catch (err) {
    if (emptyMsg) emptyMsg.style.display = 'none';
    container.innerHTML = `
      <div style="text-align:center; padding: 40px; color: #f85149;">
        <div style="margin-bottom: 12px;">Error cargando calendario: ${escapeHtml(err.message || String(err))}</div>
        <button type="button" class="btn btn-secondary btn-sm" onclick="loadCalendarView()">Reintentar</button>
      </div>
    `;
  }
}

async function updateMediaDiskSpace() {
  try {
    const res = await client.call('system.diskSpace', {});
    if (res && res.freeBytes) {
      const freeGb = (res.freeBytes / (1024 * 1024 * 1024)).toFixed(1);
      const totalGb = (res.totalBytes / (1024 * 1024 * 1024)).toFixed(1);
      const textEl = document.getElementById('media-disk-space-text');
      if (textEl) {
        textEl.textContent = `${freeGb} GB libres de ${totalGb} GB`;
      }
    }
  } catch (e) { console.warn('[Videodrome] error al cargar medios:', e); }
}

const mediaFlipDetailsCache = new Map();

async function prefetchFlipCardMeta(mediaId) {
  if (!mediaId) return;
  const existing = mediaFlipDetailsCache.get(mediaId);
  if (existing === 'loading') return;
  if (existing && typeof existing === 'object') {
    const extraEl = document.getElementById(`flip-extra-${mediaId}`);
    if (extraEl && existing.extraHtml) extraEl.innerHTML = existing.extraHtml;
    const synEl = document.getElementById(`flip-synopsis-${mediaId}`);
    if (synEl && existing.overview && synEl.dataset.fallback === '1') {
      synEl.textContent = existing.overview;
      synEl.dataset.fallback = '0';
    }
    return;
  }

  mediaFlipDetailsCache.set(mediaId, 'loading');
  try {
    const res = await client.call('media.get', { id: mediaId });
    const item = res?.item || {};
    const details = res?.details || {};
    const episodes = Array.isArray(res?.episodes) ? res.episodes : [];
    const chips = [];

    const tmdb = details.ratings?.tmdb;
    const imdb = details.ratings?.imdb;
    if (tmdb && tmdb > 0) {
      chips.push(`<span class="media-flip-chip is-rating">★ ${Number(tmdb).toFixed(1)}</span>`);
    } else if (imdb && imdb > 0) {
      chips.push(`<span class="media-flip-chip is-rating">★ ${Number(imdb).toFixed(1)}</span>`);
    }

    if (details.runtimeMins && details.runtimeMins > 0) {
      chips.push(`<span class="media-flip-chip">⏱ ${details.runtimeMins}m</span>`);
    }
    if (item.mediaType === 'tv' && episodes.length > 0) {
      const doneCount = episodes.filter(e => e.status === 'completed').length;
      chips.push(`<span class="media-flip-chip">${doneCount}/${episodes.length} ep.</span>`);
    }
    if (Array.isArray(details.genres)) {
      for (const g of details.genres.slice(0, 2)) {
        if (g) chips.push(`<span class="media-flip-chip">${escapeHtml(String(g))}</span>`);
      }
    }

    const extraHtml = chips.join('');
    const overview = (details.spanishOverview || item.overview || '').trim();
    mediaFlipDetailsCache.set(mediaId, { extraHtml, overview });

    const extraEl = document.getElementById(`flip-extra-${mediaId}`);
    if (extraEl && extraHtml) {
      extraEl.innerHTML = extraHtml;
    }
    const synEl = document.getElementById(`flip-synopsis-${mediaId}`);
    if (synEl && overview) {
      synEl.textContent = overview;
      synEl.dataset.fallback = '0';
    }
    const libEntry = (Array.isArray(mediaLibraryItems) ? mediaLibraryItems : []).find(x => x.id === mediaId);
    if (libEntry && overview) {
      libEntry.overview = overview;
    }
  } catch (err) {
    mediaFlipDetailsCache.delete(mediaId);
    console.debug('[Videodrome] flip metadata:', err);
  }
}

function formatReleaseCountdown(dateStr) {
  if (!dateStr || typeof dateStr !== 'string') return '';
  const m = dateStr.trim().match(/^(\d{4})-(\d{2})-(\d{2})/);
  if (!m) return dateStr;
  const targetUtc = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  const now = new Date();
  const todayUtc = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate());
  const diffDays = Math.round((targetUtc - todayUtc) / 86400000);
  if (diffDays <= 0) return `Hoy (${m[0]})`;
  if (diffDays === 1) return `Mañana (${m[0]})`;
  if (diffDays <= 90) return `En ${diffDays} días (${m[0]})`;
  return m[0];
}

function renderMediaCards() {
  const container = document.getElementById('media-grid-container');
  const emptyMsg = document.getElementById('media-empty-msg');
  if (!container) return;

  const textFilter = (document.getElementById('media-search-filter')?.value || '').toLowerCase().trim();

  const filtered = mediaLibraryItems.filter(item => {
    if (currentMediaTypeFilter !== 'all' && item.mediaType !== currentMediaTypeFilter) return false;
    if (currentMediaStatusFilter !== 'all' && item.status !== currentMediaStatusFilter) return false;
    if (textFilter) {
      const title = (item.title || '').toLowerCase();
      const orig = (item.originalTitle || '').toLowerCase();
      if (!title.includes(textFilter) && !orig.includes(textFilter)) return false;
    }
    return true;
  });

  if (currentMediaStatusFilter === 'unreleased') {
    filtered.sort((a, b) => {
      const da = a.digitalReleaseDate || a.releaseDate || '';
      const db = b.digitalReleaseDate || b.releaseDate || '';
      if (da && db) return da.localeCompare(db);
      if (da) return -1;
      if (db) return 1;
      return (a.year || 9999) - (b.year || 9999) || (a.title || '').localeCompare(b.title || '');
    });
  }

  if (filtered.length === 0) {
    container.innerHTML = '';
    if (emptyMsg) emptyMsg.style.display = 'block';
    return;
  }
  if (emptyMsg) emptyMsg.style.display = 'none';

/**
 * Extrae la resolución o formato real de un elemento multimedia para mostrarlo en la tarjeta.
 */
function resolveMediaQualityBadge(item) {
  const candidates = [
    item.quality,
    item.resolution,
    item.originalReleaseName,
    item.filePath,
    item.qualityProfile,
  ].filter(Boolean).join(' ');

  const lower = candidates.toLowerCase();
  let label = '';
  let tierClass = 'is-hd';

  if (/\b(2160p|4k|uhd)\b/.test(lower)) {
    label = '4K';
    tierClass = 'is-4k';
  } else if (/\b1080p\b/.test(lower)) {
    label = '1080p';
    tierClass = 'is-1080p';
  } else if (/\b720p\b/.test(lower)) {
    label = '720p';
    tierClass = 'is-720p';
  } else if (/\b(480p|sd)\b/.test(lower)) {
    label = '480p';
    tierClass = 'is-sd';
  } else if (/\bweb[-_. ]?dl\b/.test(lower)) {
    label = 'WEB-DL';
    tierClass = 'is-1080p';
  } else if (/\bweb[-_. ]?rip\b/.test(lower)) {
    label = 'WEBRip';
    tierClass = 'is-720p';
  } else if (/\b(remux|blu[-_. ]?ray|bdrip)\b/.test(lower)) {
    label = 'BluRay';
    tierClass = 'is-1080p';
  } else if (/\bhdrip\b/.test(lower)) {
    label = 'HDRip';
    tierClass = 'is-720p';
  } else {
    label = 'HD';
  }

  const profileRaw = String(item.qualityProfile || label);
  return { label, tierClass, tooltip: `Calidad: ${label} (Perfil: ${profileRaw})` };
}

function renderCardQualityLogo(item) {
  const q = (item && typeof item === 'object')
    ? resolveMediaQualityBadge(item)
    : resolveMediaQualityBadge({ qualityProfile: item });
  return `<span class="badge-quality-pill ${q.tierClass}" title="${escapeHtml(q.tooltip)}" aria-label="${escapeHtml(q.label)}">${escapeHtml(q.label)}</span>`;
}

  container.innerHTML = filtered.map(item => {
    const isMovie = item.mediaType === 'movie';
    const yearStr = item.year ? item.year : '';
    const qualityStr = item.qualityProfile || '1080p';

    // 1. Estado en carátula: distingue descarga activa real frente a serie en emisión esperando capítulo
    let statusBadge = '';
    let posterProgressBar = '';
    let backStatusLabel = '🟢 En disco';
    let backStatusClass = 'is-done';
    let cardStatusClass = '';

    const downloadingEps = Number(item.downloadingEpisodes || 0);
    const airedPendingEps = Number(item.airedPendingEpisodes || 0);
    const completedEps = Number(item.completedEpisodes || 0);
    const totalEps = Number(item.totalEpisodes || 0);
    const hasActiveSeriesDownload = !isMovie && downloadingEps > 0;
    const isOnAirWaiting = !isMovie
      && !hasActiveSeriesDownload
      && airedPendingEps === 0
      && item.status !== 'unreleased'
      && (Boolean(item.nextAirDate) || (item.status === 'downloading' && totalEps > 0 && completedEps < totalEps));
    const isEffectivelyDownloading = isMovie ? (item.status === 'downloading') : hasActiveSeriesDownload;
    const isEffectivelyWanted = !isEffectivelyDownloading && !isOnAirWaiting && (
      item.status === 'wanted' || (!isMovie && item.status === 'downloading' && airedPendingEps > 0)
    );

    if (isEffectivelyDownloading) {
      statusBadge = `<span class="badge badge-dl media-exception-badge">⬇ Descargando</span>`;
      backStatusLabel = '⬇ Descargando';
      backStatusClass = 'is-dl';
      let dlPct = 0;
      let dlSources = null;
      if (item.downloadId && window.latestDownloadsMap instanceof Map) {
        const dl = window.latestDownloadsMap.get(String(item.downloadId));
        if (dl) {
          const total = dl.totalBytes || dl.total_bytes || 0;
          const received = dl.receivedBytes || dl.received_bytes || 0;
          dlPct = total > 0 ? Math.min(100, (received / total) * 100) : (dl.progress ? Math.min(100, dl.progress * 100) : 0);
          dlSources = dl.sourceCount || dl.source_count || 0;
        }
      }
      cardStatusClass = dlSources === 0 ? ' media-card-no-sources' : ' media-card-wanted';
      if (dlPct > 0) {
        posterProgressBar = `<div class="media-poster-progress" aria-hidden="true"><div class="media-poster-progress-fill" style="width: ${dlPct.toFixed(1)}%;"></div></div>`;
      }
    } else if (isOnAirWaiting) {
      const countdown = item.nextAirDate ? formatReleaseCountdown(item.nextAirDate) : '';
      const tipText = item.nextAirDate
        ? `Esperando emisión del próximo capítulo (${countdown || item.nextAirDate})`
        : 'Serie en emisión esperando el próximo capítulo';
      statusBadge = `<span class="badge badge-on-air media-exception-badge" title="${escapeHtml(tipText)}">📡 En emisión</span>`;
      backStatusLabel = '';
      backStatusClass = '';
      cardStatusClass = ' media-card-on-air';
    } else if (isEffectivelyWanted) {
      const spanishUnavailable = item.lastAutoGrabStatus === 'spanish_unavailable';
      const noSourcesFound = item.lastAutoGrabStatus === 'no_results' || item.lastAutoGrabStatus === 'rejected_all';
      if (spanishUnavailable) {
        statusBadge = `<span class="badge badge-warn media-exception-badge" title="Sin versión en español; hay candidatos en Versión Original disponibles">🟠 Sin español (VO)</span>`;
        backStatusLabel = '🟠 Sin español (VO)';
        backStatusClass = 'is-warn';
        cardStatusClass = ' media-card-wanted';
      } else {
        statusBadge = noSourcesFound
          ? `<span class="badge badge-err media-exception-badge">🔴 Sin fuentes</span>`
          : `<span class="badge badge-wait media-exception-badge">🟡 Buscada</span>`;
        backStatusLabel = noSourcesFound ? '🔴 Sin fuentes' : '🟡 Buscada';
        backStatusClass = noSourcesFound ? 'is-err' : 'is-wait';
        cardStatusClass = noSourcesFound ? ' media-card-no-sources' : ' media-card-wanted';
      }
    } else if (item.status === 'unreleased') {
      const effectiveDate = item.digitalReleaseDate || item.releaseDate;
      const countdown = effectiveDate ? formatReleaseCountdown(effectiveDate) : '';
      const footerLabel = countdown ? `🗓 ${escapeHtml(countdown)}` : '🗓 A la espera';
      statusBadge = `
        <div class="media-unreleased-ribbon" aria-label="On release">ON RELEASE</div>
        <div class="media-unreleased-footer">${footerLabel}</div>
      `;
      backStatusLabel = '';
      backStatusClass = '';
      cardStatusClass = ' media-card-unreleased';
    }

    const safeTitleData = escapeHtml(item.title);
    const safeFilePathData = escapeHtml(item.filePath || '');
    const isMovieFlag = isMovie ? '1' : '0';

    // 2. Botones de acción directos en la cara trasera (Ficha, Fuentes, Carpeta, Eliminar)
    const quickActions = `
      <div class="media-flip-actions">
        <button class="btn-icon-overlay" data-media-action="open-detail" data-media-id="${escapeHtml(item.id)}" data-stop-prop="1" title="Ver ficha técnica">
          <svg viewBox="0 0 24 24" width="13" height="13" stroke="currentColor" stroke-width="2" fill="none"><circle cx="12" cy="12" r="10"></circle><line x1="12" y1="16" x2="12" y2="12"></line><line x1="12" y1="8" x2="12.01" y2="8"></line></svg>
          <span>Ficha</span>
        </button>
        <button class="btn-icon-overlay" data-media-action="open-releases" data-media-id="${escapeHtml(item.id)}" data-title="${safeTitleData}" data-is-movie="${isMovieFlag}" data-stop-prop="1" title="Buscar fuentes en Kad y trackers">
          <svg viewBox="0 0 24 24" width="13" height="13" stroke="currentColor" stroke-width="2" fill="none"><circle cx="11" cy="11" r="8"></circle><line x1="21" y1="21" x2="16.65" y2="16.65"></line></svg>
          <span>Fuentes</span>
        </button>
        <button class="btn-icon-overlay" data-media-action="open-folder" data-media-id="${escapeHtml(item.id)}" data-path="${safeFilePathData}" data-title="${safeTitleData}" data-stop-prop="1" title="Abrir carpeta de destino">
          <svg viewBox="0 0 24 24" width="13" height="13" stroke="currentColor" stroke-width="2" fill="none"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"></path></svg>
          <span>Carpeta</span>
        </button>
        <button class="btn-icon-overlay btn-danger-overlay btn-icon-only" data-media-action="delete-media" data-media-id="${escapeHtml(item.id)}" data-stop-prop="1" title="Eliminar de biblioteca" aria-label="Eliminar de biblioteca">
          <svg viewBox="0 0 24 24" width="13" height="13" stroke="currentColor" stroke-width="2" fill="none"><polyline points="3 6 5 6 21 6"></polyline><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"></path></svg>
        </button>
      </div>
    `;

    // 3. Icono diminuto vectorial según tipo junto al año
    const typeIcon = isMovie
      ? `<svg viewBox="0 0 24 24" width="13" height="13" stroke="currentColor" stroke-width="2" fill="none"><rect x="2" y="2" width="20" height="20" rx="2.18" ry="2.18"></rect><line x1="7" y1="2" x2="7" y2="22"></line><line x1="17" y1="2" x2="17" y2="22"></line><line x1="2" y1="12" x2="22" y2="12"></line><line x1="2" y1="7" x2="7" y2="7"></line><line x1="2" y1="17" x2="7" y2="17"></line><line x1="17" y1="17" x2="22" y2="17"></line><line x1="17" y1="7" x2="22" y2="7"></line></svg>`
      : `<svg viewBox="0 0 24 24" width="13" height="13" stroke="currentColor" stroke-width="2" fill="none"><rect x="2" y="7" width="20" height="15" rx="2" ry="2"></rect><polyline points="17 2 12 7 7 2"></polyline></svg>`;

    const posterHtml = item.posterPath
      ? `<img class="media-poster-img movie-poster-img" src="${escapeHtml(item.posterPath)}" alt="${escapeHtml(item.title)}" width="200" height="300" loading="lazy" onerror="this.onerror=null;this.style.display='none';if(this.nextElementSibling)this.nextElementSibling.style.display='flex';">
         <div class="media-poster-fallback" style="display: none;">${typeIcon}<br><strong style="margin-top:8px;color:#f1f5f9;">${escapeHtml(item.title)}</strong><small style="color:var(--text-muted);margin-top:4px;">${yearStr}</small></div>`
      : `<div class="media-poster-fallback">${typeIcon}<br><strong style="margin-top:8px;color:#f1f5f9;">${escapeHtml(item.title)}</strong><small style="color:var(--text-muted);margin-top:4px;">${yearStr}</small></div>`;

    const bgUrl = String(item.backdropPath || item.posterPath || '').replace(/\\/g, '\\\\').replace(/'/g, "\\'");
    const bgStyle = bgUrl ? `style="background-image: url('${escapeHtml(bgUrl)}');"` : '';
    const cachedMeta = mediaFlipDetailsCache.get(item.id);
    const cachedExtraHtml = (cachedMeta && typeof cachedMeta === 'object' && cachedMeta.extraHtml)
      ? cachedMeta.extraHtml
      : `<span class="media-flip-chip">${escapeHtml(qualityStr)}</span>`;
    const rawOverview = (item.overview || (cachedMeta && typeof cachedMeta === 'object' ? cachedMeta.overview : '') || '').trim();
    const hasOverview = rawOverview.length > 0;
    const synopsisText = hasOverview
      ? rawOverview
      : 'Haz clic para abrir la ficha completa, reparto y fuentes P2P.';
    const origHtml = (item.originalTitle && item.originalTitle.toLowerCase() !== (item.title || '').toLowerCase())
      ? `<div class="media-flip-orig">${escapeHtml(item.originalTitle)}</div>`
      : '';

    const flipDir = Math.random() < 0.5 ? 'left' : 'right';

    const epCountHtml = (!isMovie && typeof item.totalEpisodes === 'number' && item.totalEpisodes > 0)
      ? `<span class="media-meta-dot" aria-hidden="true">·</span><span class="media-ep-count" title="Episodios en disco (${Number(item.completedEpisodes || 0)} de ${item.totalEpisodes})">${Number(item.completedEpisodes || 0)}/${item.totalEpisodes}</span>`
      : '';
    const qualityBadgeHtml = renderCardQualityLogo(item);
    const qualityMetaHtml = qualityBadgeHtml
      ? `<span class="media-meta-dot" aria-hidden="true">·</span>${qualityBadgeHtml}`
      : '';

    return `
      <div class="media-card movie-card${cardStatusClass}" id="media-card-${escapeHtml(item.id)}" data-flip-dir="${flipDir}" data-media-action="open-detail" data-media-id="${escapeHtml(item.id)}" data-media-context="folder" data-path="${safeFilePathData}" data-title="${safeTitleData}" onmouseenter="prefetchFlipCardMeta('${escapeHtml(item.id)}')" onmouseleave="this.dataset.flipDir = Math.random() < 0.5 ? 'left' : 'right'">
        <div class="media-poster-box movie-poster-box">
          <div class="media-flip-inner">
            <div class="media-flip-face media-flip-front">
              ${statusBadge}
              ${posterHtml}
              ${posterProgressBar}
            </div>
            <div class="media-flip-face media-flip-back">
              <div class="media-flip-back-bg" ${bgStyle}></div>
              <div class="media-flip-header">
                <div class="media-flip-top-row">
                  <span class="media-flip-type">${isMovie ? '🎬' : '📺'} ${yearStr || '—'}</span>
                  ${backStatusLabel ? `<span class="media-flip-status ${backStatusClass}">${backStatusLabel}</span>` : ''}
                </div>
                <div class="media-flip-back-title">${escapeHtml(item.title)}</div>
                ${origHtml}
                <div class="media-flip-extra" id="flip-extra-${item.id}">${cachedExtraHtml}</div>
              </div>
              <div class="media-flip-synopsis" id="flip-synopsis-${item.id}" data-fallback="${hasOverview ? '0' : '1'}">${escapeHtml(synopsisText)}</div>
              ${quickActions}
            </div>
          </div>
        </div>
        <div class="media-card-body movie-info">
          <div class="media-card-title movie-title">${escapeHtml(item.title)}</div>
          <div class="media-card-meta movie-meta">
            <span class="media-meta-left" title="${isMovie ? 'Película' : 'Serie TV'}">
              ${typeIcon}
              <span>${yearStr}</span>
              ${epCountHtml}
              ${qualityMetaHtml}
            </span>
          </div>
        </div>
      </div>
    `;
  }).join('');
}

// Delegación centralizada para acciones de biblioteca multimedia (evita escapes frágiles en onclick)
document.addEventListener('click', (e) => {
  const el = e.target && e.target.closest ? e.target.closest('[data-media-action]') : null;
  if (!el) return;
  if (el.dataset.stopProp === '1') {
    e.stopPropagation();
  }
  if (el.dataset.closeDetail === '1' && typeof closeModal === 'function') {
    closeModal('modal-media-detail');
  }

  const d = el.dataset;
  switch (d.mediaAction) {
    case 'open-download':
      if (typeof openDownloadInQueue === 'function') openDownloadInQueue(d.downloadId);
      break;
    case 'open-detail':
      if (typeof openMediaDetail === 'function') openMediaDetail(d.mediaId);
      break;
    case 'play-movie':
      if (typeof window.openPulseVideoPlayer === 'function') {
        window.openPulseVideoPlayer({
          source: 'movie',
          id: d.mediaId,
          title: d.title || '',
          subtitle: d.subtitle || ''
        });
      }
      break;
    case 'play-episode':
      if (typeof window.openPulseVideoPlayer === 'function') {
        window.openPulseVideoPlayer({
          source: 'episode',
          id: d.episodeId,
          title: d.title || '',
          subtitle: d.subtitle || ''
        });
      }
      break;
    case 'play-external-movie':
      if (typeof window.openExternalMediaPlayer === 'function') {
        window.openExternalMediaPlayer({
          source: 'movie',
          id: d.mediaId,
          title: d.title || '',
          subtitle: d.subtitle || ''
        });
      }
      break;
    case 'play-external-episode':
      if (typeof window.openExternalMediaPlayer === 'function') {
        window.openExternalMediaPlayer({
          source: 'episode',
          id: d.episodeId,
          title: d.title || '',
          subtitle: d.subtitle || ''
        });
      }
      break;
    case 'open-releases':
      if (typeof openReleasesModal === 'function') openReleasesModal(d.mediaId, d.title || '', d.isMovie === '1');
      break;
    case 'open-folder':
      if (typeof openDestinationFolder === 'function') {
        openDestinationFolder({
          mediaId: d.mediaId || undefined,
          path: d.path || '',
          title: d.title || ''
        });
      }
      break;
    case 'delete-media':
      if (typeof deleteMediaItem === 'function') deleteMediaItem(d.mediaId);
      break;
    case 'single-autograb':
      if (typeof triggerSingleAutoGrab === 'function') triggerSingleAutoGrab(d.mediaId, d.episodeId || null, d.title || '');
      break;
    case 'replace-modal':
      if (typeof openCastilianReplacementModal === 'function') {
        openCastilianReplacementModal(
          d.mediaId,
          d.title || '',
          d.isMovie === '1',
          d.episodeId || null,
          d.season ? Number(d.season) : null,
          d.episode ? Number(d.episode) : null
        );
      }
      break;
    case 'replace-auto':
      if (typeof triggerReplaceWrongLanguage === 'function') {
        triggerReplaceWrongLanguage(
          d.mediaId,
          d.episodeId || null,
          d.season ? Number(d.season) : null,
          d.title || '',
          true
        );
      }
      break;
    case 'open-subtitles':
      if (typeof openSubtitlesModal === 'function') {
        openSubtitlesModal(
          d.mediaId,
          d.title || '',
          d.isMovie === '1',
          d.season ? Number(d.season) : undefined,
          d.episode ? Number(d.episode) : undefined,
          d.path || undefined
        );
      }
      break;
    case 'season-autograb':
      if (typeof triggerSeasonAutoGrab === 'function') triggerSeasonAutoGrab(d.mediaId, Number(d.season), d.title || '');
      break;
    case 'season-only':
      if (typeof setOnlySeasonMonitored === 'function') setOnlySeasonMonitored(d.mediaId, Number(d.season));
      break;
    case 'season-toggle':
      if (typeof toggleSeasonMonitored === 'function') toggleSeasonMonitored(d.mediaId, Number(d.season), d.monitored === '1');
      break;
    case 'season-releases':
      if (typeof openSeasonReleaseSearch === 'function') openSeasonReleaseSearch(d.mediaId, d.title || '', Number(d.season));
      break;
    case 'season-delete':
      if (typeof deleteMediaSeason === 'function') deleteMediaSeason(d.mediaId, Number(d.season), d.title || '');
      break;
    case 'episode-releases':
      if (typeof openEpisodeReleaseSearch === 'function') {
        openEpisodeReleaseSearch(d.mediaId, d.title || '', Number(d.season), Number(d.episode), d.episodeId || undefined);
      }
      break;
    case 'delete-indexer':
      if (typeof deleteIndexer === 'function') deleteIndexer(d.indexerId, d.indexerName || '');
      break;
  }
});

document.addEventListener('contextmenu', (e) => {
  const card = e.target && e.target.closest ? e.target.closest('[data-media-context="folder"]') : null;
  if (!card) return;
  e.preventDefault();
  if (typeof openDestinationFolder === 'function') {
    openDestinationFolder({
      mediaId: card.dataset.mediaId || undefined,
      path: card.dataset.path || '',
      title: card.dataset.title || ''
    });
  }
});

