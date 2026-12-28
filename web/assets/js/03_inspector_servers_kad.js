// Videodrome WebUI — Panel inspector inferior, gestión de servidores eD2K y red Kademlia DHT.
// Extraído de web/index.html.

// === GESTIÓN DEL PANEL INSPECTOR INFERIOR ===
let inspectorRequestSeq = 0;
let inspectorPeersFilter = 'all';
let lastRenderedPeersList = [];
let lastRenderedPeersKey = '';
let lastRenderedPartsKey = '';
let lastSourcesRefreshAt = 0;
const INSPECTOR_SOURCES_POLL_MS = 5000;
const INSPECTOR_MIN_HEIGHT_PX = 180;
const INSPECTOR_MAX_HEIGHT_PX = 520;
const INSPECTOR_PERF_MAX_SAMPLES = 60;

window.perDownloadPerfHistory = window.perDownloadPerfHistory || new Map();

window.recordDownloadPerfSample = (id, primaryBps, secondaryBps = 0) => {
  if (!id) return;
  let entry = window.perDownloadPerfHistory.get(id);
  if (!entry) {
    entry = { primary: [], secondary: [] };
    window.perDownloadPerfHistory.set(id, entry);
  }
  entry.primary.push(Math.max(0, Number(primaryBps) || 0));
  entry.secondary.push(Math.max(0, Number(secondaryBps) || 0));
  if (entry.primary.length > INSPECTOR_PERF_MAX_SAMPLES) entry.primary.shift();
  if (entry.secondary.length > INSPECTOR_PERF_MAX_SAMPLES) entry.secondary.shift();
};

window.renderInspectorDownloadPerf = (id) => {
  const inspPerf = document.getElementById('insp-perf');
  if (!inspPerf || inspPerf.style.display === 'none' || !id) return false;

  const entry = window.perDownloadPerfHistory.get(id) || { primary: [0, 0], secondary: [0, 0] };
  const primary = entry.primary.length >= 2 ? entry.primary : [0, entry.primary[0] || 0];
  const secondary = primary.map((_, idx, arr) => {
    const start = Math.max(0, idx - 5);
    const slice = arr.slice(start, idx + 1);
    return slice.reduce((a, b) => a + b, 0) / slice.length;
  });

  const curDown = primary[primary.length - 1] || 0;
  const curSec = secondary[secondary.length - 1] || 0;
  const perfDownEl = document.getElementById('insp-perf-down');
  const perfUpEl = document.getElementById('insp-perf-up');
  const secLabelEl = document.getElementById('insp-perf-secondary-label');
  if (perfDownEl) perfDownEl.textContent = formatSpeed(curDown);
  if (perfUpEl) perfUpEl.textContent = formatSpeed(curSec);
  if (secLabelEl) secLabelEl.textContent = 'Media móvil';

  const perfSvg = document.getElementById('insp-perf-svg');
  if (!perfSvg) return true;
  const maxPerf = Math.max(...primary, ...secondary, 10240);
  const w = 500;
  const h = 140;

  const makePathData = (arr) => {
    const pts = arr.map((val, idx) => {
      const x = Math.round((idx / Math.max(1, arr.length - 1)) * w);
      const y = Math.round(h - (val / maxPerf) * (h - 14) - 6);
      return `${x},${y}`;
    });
    return {
      polylineStr: pts.join(' '),
      fillD: `M 0,${h} L ${pts.join(' L ')} L ${w},${h} Z`,
    };
  };

  const downData = makePathData(primary);
  const secData = makePathData(secondary);
  const pDownLine = document.getElementById('perf-down-line');
  const pDownFill = document.getElementById('perf-down-fill');
  if (pDownLine) pDownLine.setAttribute('points', downData.polylineStr);
  if (pDownFill) pDownFill.setAttribute('d', downData.fillD);

  const pUpLine = document.getElementById('perf-up-line');
  const pUpFill = document.getElementById('perf-up-fill');
  if (pUpLine) pUpLine.setAttribute('points', secData.polylineStr);
  if (pUpFill) pUpFill.setAttribute('d', secData.fillD);
  return true;
};

let inspectorCloseTimer = null;
let inspectorSwitchTimer = null;

window.selectDownload = (id) => {
  const inspector = document.getElementById('download-inspector');
  const prevId = selectedDownloadId;
  const wasActive = inspector.classList.contains('active') && !inspector.classList.contains('is-closing');

  if (inspectorCloseTimer) {
    clearTimeout(inspectorCloseTimer);
    inspectorCloseTimer = null;
  }
  inspector.classList.remove('is-closing');

  selectedDownloadId = id;
  lastRenderedPeersKey = '';
  lastRenderedPartsKey = '';
  inspector.classList.add('active');

  if (wasActive && prevId && prevId !== id) {
    inspector.classList.remove('is-switching');
    void inspector.offsetWidth;
    inspector.classList.add('is-switching');
    if (inspectorSwitchTimer) clearTimeout(inspectorSwitchTimer);
    inspectorSwitchTimer = setTimeout(() => {
      inspector.classList.remove('is-switching');
      inspectorSwitchTimer = null;
    }, 240);
  }

  document.querySelectorAll('#downloads-list tr').forEach(r => {
    r.classList.toggle('selected-row', r.dataset.id === id);
  });
  refreshInspector(true);
};

window.closeInspector = () => {
  const inspector = document.getElementById('download-inspector');
  if (!inspector || (!inspector.classList.contains('active') && !selectedDownloadId)) return;

  selectedDownloadId = null;
  window.selectedDownloadSnap = null;
  document.querySelectorAll('#downloads-list tr').forEach(r => r.classList.remove('selected-row'));

  if (inspectorSwitchTimer) {
    clearTimeout(inspectorSwitchTimer);
    inspectorSwitchTimer = null;
  }
  inspector.classList.remove('is-switching');
  inspector.classList.add('is-closing');

  if (inspectorCloseTimer) clearTimeout(inspectorCloseTimer);
  inspectorCloseTimer = setTimeout(() => {
    inspector.classList.remove('active', 'is-closing');
    inspectorCloseTimer = null;
  }, 170);
};

// Minimizar el inspector al hacer clic fuera de él y fuera de las filas de descargas
document.addEventListener('click', (e) => {
  if (!selectedDownloadId) return;
  const target = e.target;
  if (!target || !target.closest) return;
  if (
    target.closest('#download-inspector')
    || target.closest('#downloads-list tr.clickable-row')
    || target.closest('#context-menu')
    || target.closest('.modal-overlay, .pc-modal-backdrop, #pc-video-player-overlay')
  ) {
    return;
  }
  window.closeInspector();
});

/**
 * Normaliza un texto para comparar títulos de descargas con la Filmoteca.
 */
function normalizeMediaMatchText(value) {
  return String(value || '')
    .toLowerCase()
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/[._-]+/g, ' ')
    .replace(/[^a-z0-9\s]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/**
 * Busca el elemento de la Filmoteca que mejor coincide con el identificador de descarga, nombre o ruta.
 */
function findMatchingMediaForDownload(rawName, targetPath, downloadId) {
  if (typeof mediaLibraryItems === 'undefined' || !Array.isArray(mediaLibraryItems) || mediaLibraryItems.length === 0) {
    return null;
  }
  const dlId = downloadId ? String(downloadId).trim() : '';
  if (dlId) {
    const byId = mediaLibraryItems.find((item) => (
      String(item.downloadId || '') === dlId
      || (Array.isArray(item.episodeDownloadIds) && item.episodeDownloadIds.includes(dlId))
    ));
    if (byId) return byId;
  }
  const haystack = normalizeMediaMatchText(`${rawName || ''} ${targetPath || ''}`);
  if (!haystack) return null;

  let bestItem = null;
  let bestScore = 0;

  mediaLibraryItems.forEach((item) => {
    const rawCandidates = [item.title, item.originalTitle].filter(Boolean);
    const expanded = [];
    rawCandidates.forEach((c) => {
      expanded.push(c);
      const withoutYear = String(c).replace(/\s*[\(\[]\d{4}[\)\]]\s*$/, '').trim();
      if (withoutYear && withoutYear !== c) expanded.push(withoutYear);
    });
    expanded.forEach((cand) => {
      const needle = normalizeMediaMatchText(cand);
      if (needle.length < 3) return;
      const matched = needle.length < 6
        ? (` ${haystack} `).includes(` ${needle} `)
        : haystack.includes(needle);
      if (matched && needle.length > bestScore) {
        bestScore = needle.length;
        bestItem = item;
      }
    });
  });

  return bestItem;
}
window.findMatchingMediaForDownload = findMatchingMediaForDownload;

const mediaSeasonPostersCache = new Map();
const mediaSeasonPostersPending = new Set();

/**
 * Extrae temporada y episodio de un nombre de archivo (p. ej. S26E03 o 27X03).
 */
window.extractSeasonEpisodeInfo = function(rawName) {
  const m = String(rawName || '').match(/\b(?:S(\d{1,2})E(\d{1,2})|(\d{1,2})x(\d{1,2}))\b/i);
  if (!m) return { season: null, episode: null, label: '' };
  const season = Number.parseInt(m[1] || m[3], 10);
  const episode = Number.parseInt(m[2] || m[4], 10);
  const label = (m[1] ? `S${String(season).padStart(2, '0')}E${String(episode).padStart(2, '0')}` : `${season}X${String(episode).padStart(2, '0')}`);
  return {
    season: Number.isFinite(season) ? season : null,
    episode: Number.isFinite(episode) ? episode : null,
    label,
  };
};

/**
 * Devuelve la URL de portada adecuada (priorizando la temporada concreta en series)
 * y precarga bajo demanda los pósters de temporada desde media.details.
 */
window.resolveDownloadPosterUrl = function(matchedMedia, seasonNumber) {
  if (!matchedMedia) return '/assets/poster-fallback.svg';
  const fallback = matchedMedia.posterPath || matchedMedia.posterUrl || '/assets/poster-fallback.svg';
  if (matchedMedia.mediaType !== 'tv' || !seasonNumber || seasonNumber <= 0) {
    return fallback;
  }

  const cachedMap = mediaSeasonPostersCache.get(matchedMedia.id);
  const seasonKey = String(seasonNumber);
  if (cachedMap) {
    return cachedMap[seasonKey] || fallback;
  }

  if (!mediaSeasonPostersPending.has(matchedMedia.id) && typeof client !== 'undefined') {
    mediaSeasonPostersPending.add(matchedMedia.id);
    client.call('media.get', { id: matchedMedia.id }).then((res) => {
      const map = (res && res.details && res.details.seasonPosters) ? res.details.seasonPosters : {};
      mediaSeasonPostersCache.set(matchedMedia.id, map);
      document.querySelectorAll(`img[data-media-id="${matchedMedia.id}"][data-season]`).forEach((imgEl) => {
        const sKey = imgEl.getAttribute('data-season');
        const nextUrl = (sKey && map[sKey]) ? map[sKey] : fallback;
        if (nextUrl && imgEl.getAttribute('src') !== nextUrl) {
          imgEl.setAttribute('src', nextUrl);
        }
      });
    }).catch((err) => {
      console.debug('No se pudieron cargar pósters de temporada:', err);
    }).finally(() => {
      mediaSeasonPostersPending.delete(matchedMedia.id);
    });
  }

  return fallback;
};

/**
 * Actualiza la tarjeta de portada multimedia dentro de la pestaña General del inspector.
 */
function updateInspectorMediaHero(rawName, targetPath, progressPct, isTorrent, targetId) {
  const posterEl = document.getElementById('insp-media-poster');
  const titleEl = document.getElementById('insp-media-title');
  const metaEl = document.getElementById('insp-media-meta');
  const progEl = document.getElementById('insp-media-progress-fill');
  const openBtn = document.getElementById('btn-insp-open-media');
  if (!posterEl || !titleEl || !metaEl) return;

  if (typeof mediaLibraryLoaded !== 'undefined' && !mediaLibraryLoaded && typeof loadMediaLibrary === 'function') {
    loadMediaLibrary().then(() => {
      if (selectedDownloadId === targetId) refreshInspector(false);
    }).catch((err) => console.debug('No se pudo precargar Filmoteca para portada:', err));
  }

  const matched = findMatchingMediaForDownload(rawName, targetPath);
  const epInfo = window.extractSeasonEpisodeInfo(rawName);
  const epLabel = epInfo.label;

  if (progEl) {
    const pctNum = Math.min(100, Math.max(0, Number.parseFloat(progressPct) || 0));
    progEl.style.width = `${pctNum}%`;
  }

  if (matched) {
    const posterUrl = window.resolveDownloadPosterUrl(matched, epInfo.season);
    posterEl.setAttribute('data-media-id', matched.id || '');
    posterEl.setAttribute('data-season', epInfo.season ? String(epInfo.season) : '');
    if (posterEl.getAttribute('src') !== posterUrl) {
      posterEl.setAttribute('src', posterUrl);
    }
    titleEl.textContent = matched.title || rawName;
    const kindLabel = matched.mediaType === 'tv' ? 'Serie' : 'Película';
    const partsMeta = [kindLabel];
    if (matched.year) partsMeta.push(String(matched.year));
    if (epLabel) partsMeta.push(epLabel);
    partsMeta.push(`${progressPct}%`);
    metaEl.textContent = partsMeta.join(' · ');

    if (openBtn) {
      openBtn.style.display = 'inline-flex';
      openBtn.onclick = () => {
        if (typeof window.openMediaDetail === 'function') {
          window.openMediaDetail(matched.id);
        }
      };
    }
  } else {
    posterEl.removeAttribute('data-media-id');
    posterEl.removeAttribute('data-season');
    posterEl.setAttribute('src', '/assets/poster-fallback.svg');
    titleEl.textContent = String(rawName || 'Descarga').replace(/^⚡ \[Torrent\]\s*/i, '');
    const protoLabel = isTorrent ? 'BitTorrent' : 'eD2k';
    metaEl.textContent = epLabel ? `${protoLabel} · ${epLabel} · ${progressPct}%` : `${protoLabel} · ${progressPct}%`;
    if (openBtn) {
      openBtn.style.display = 'none';
      openBtn.onclick = null;
    }
  }
}

async function refreshInspector(resetView = false) {
  if (!selectedDownloadId) return;
  const targetId = selectedDownloadId;
  const reqSeq = ++inspectorRequestSeq;
  try {
    const detail = await client.call('downloads.get', { id: targetId });
    if (!detail || reqSeq !== inspectorRequestSeq || selectedDownloadId !== targetId) return;

    const snap = detail.snapshot || detail;
    window.selectedDownloadSnap = snap;
    const rawName = snap.fileName || snap.file_name || 'Archivo';
    const currentHash = detail.ed2kHash || detail.ed2k_hash || snap.ed2kHash || '';
    const isTorrent = snap.protocol === 'torrent'
      || detail.protocol === 'torrent'
      || rawName.startsWith('⚡ [Torrent]')
      || (currentHash.length === 40 && !(detail.parts || snap.parts || []).length);
    const name = fixMojibake(rawName);

    document.getElementById('insp-title').textContent = name;
    document.getElementById('insp-proto-badge').textContent = isTorrent ? 'Torrent' : 'eD2k';
    document.getElementById('insp-proto-badge').className = isTorrent ? 'badge badge-torrent' : 'badge badge-ed2k';
    const hashLabelEl = document.getElementById('insp-hash-label');
    if (hashLabelEl) hashLabelEl.textContent = isTorrent ? 'InfoHash BT:' : 'Hash eD2k:';
    document.getElementById('insp-hash').textContent = currentHash || '-';
    const destFallback = (typeof window.getStorageDestinationLabel === 'function' && window.getStorageDestinationLabel() === 'NAS') ? 'Carpeta de almacenamiento' : 'Carpeta de descargas';
    document.getElementById('insp-dest').textContent = detail.targetPath || detail.target_path || destFallback;
    document.getElementById('insp-temp').textContent = detail.tempPath || detail.temp_path || '-';

    const transferred = snap.receivedBytes || snap.received_bytes || 0;
    const total = snap.totalBytes || snap.total_bytes || 0;
    const progress = total > 0 ? ((transferred / total) * 100).toFixed(1) : '0.0';
    document.getElementById('insp-transfer').textContent = `${formatBytes(transferred)} de ${formatBytes(total)} (${progress}%)`;
    updateInspectorMediaHero(name, detail.targetPath || detail.target_path || '', progress, isTorrent, targetId);

    const speed = snap.downloadRateBps || snap.download_rate_bps || 0;
    let etaText = 'Desconocido';
    if (detail.etaSeconds && detail.etaSeconds > 0) {
      const s = detail.etaSeconds;
      const h = Math.floor(s / 3600);
      const m = Math.floor((s % 3600) / 60);
      etaText = h > 0 ? `${h}h ${m}m` : `${m}m ${s % 60}s`;
    } else if (speed > 0 && total > transferred) {
      const rem = Math.ceil((total - transferred) / speed);
      const h = Math.floor(rem / 3600);
      const m = Math.floor((rem % 3600) / 60);
      etaText = h > 0 ? `${h}h ${m}m` : `${m}m`;
    }
    document.getElementById('insp-speed-eta').textContent = `${formatSpeed(speed)} | ETA: ${etaText}`;

    // Fase y Ubicación de Almacenamiento
    const statusLower = (snap.status || '').toLowerCase();
    const togglePauseBtn = document.getElementById('btn-insp-toggle-pause');
    if (togglePauseBtn) {
      const isPaused = statusLower === 'paused';
      const isDone = statusLower === 'completed' || (total > 0 && transferred >= total);
      togglePauseBtn.style.display = isDone ? 'none' : '';
      togglePauseBtn.innerHTML = isPaused
        ? `<svg class="pc-ico" width="13" height="13" aria-hidden="true"><use href="/assets/pulse-icons.svg?v=1#pc-play"></use></svg> Reanudar`
        : `<svg class="pc-ico" width="13" height="13" aria-hidden="true"><use href="/assets/pulse-icons.svg?v=1#pc-pause"></use></svg> Pausar`;
      togglePauseBtn.dataset.paused = isPaused ? '1' : '0';
    }
    const stageMeta = typeof getDownloadCompletionStageMeta === 'function' ? getDownloadCompletionStageMeta(snap) : { active: false };
    const stageBox = document.getElementById('insp-stage-box');
    const stageText = document.getElementById('insp-stage-text');
    const stageDot = document.getElementById('insp-stage-dot');
    if (stageBox && stageText) {
      if (stageMeta.active) {
        const isVerify = stageMeta.key === 'verifying_hashes';
        const isReconstruct = stageMeta.key === 'reconstructing';
        const isOrg = stageMeta.key === 'organizing';
        const color = isVerify ? '#c084fc' : (isReconstruct ? '#38bdf8' : (isOrg ? '#34d399' : '#fbbf24'));
        const bg = isVerify ? 'rgba(168, 85, 247, 0.08)' : (isReconstruct ? 'rgba(56, 189, 248, 0.08)' : (isOrg ? 'rgba(16, 185, 129, 0.08)' : 'rgba(245, 158, 11, 0.08)'));
        const border = isVerify ? 'rgba(168, 85, 247, 0.4)' : (isReconstruct ? 'rgba(56, 189, 248, 0.4)' : (isOrg ? 'rgba(16, 185, 129, 0.4)' : 'rgba(245, 158, 11, 0.4)'));
        stageBox.style.borderColor = border;
        stageBox.style.background = bg;
        if (stageDot) stageDot.style.background = color;
        stageText.innerHTML = `<strong style="color:${color};">${escapeHtml(stageMeta.pipelineTitle)}:</strong> ${escapeHtml(stageMeta.pipelineSub)}`;
      } else if (statusLower === 'completing') {
        stageBox.style.borderColor = 'rgba(245, 158, 11, 0.4)';
        stageBox.style.background = 'rgba(245, 158, 11, 0.08)';
        if (stageDot) stageDot.style.background = '#fbbf24';
        stageText.innerHTML = `<strong style="color:#fbbf24;">Consolidando archivo:</strong> Escribiendo datos definitivos en destino...`;
      } else if (statusLower === 'completed' || (total > 0 && transferred >= total)) {
        stageBox.style.borderColor = 'rgba(16, 185, 129, 0.4)';
        stageBox.style.background = 'rgba(16, 185, 129, 0.08)';
        if (stageDot) stageDot.style.background = '#34d399';
        stageText.innerHTML = `<strong style="color:#34d399;">Completado y verificado:</strong> Disponible en el almacenamiento y compartido en la red.`;
      } else if (statusLower === 'verifying') {
        stageBox.style.borderColor = 'rgba(168, 85, 247, 0.4)';
        stageBox.style.background = 'rgba(168, 85, 247, 0.08)';
        if (stageDot) stageDot.style.background = '#c084fc';
        stageText.innerHTML = `<strong style="color:#c084fc;">Verificando hashes:</strong> Comprobando integridad del archivo...`;
      } else if (statusLower === 'paused') {
        stageBox.style.borderColor = 'rgba(245, 158, 11, 0.35)';
        stageBox.style.background = 'rgba(245, 158, 11, 0.07)';
        if (stageDot) stageDot.style.background = '#fbbf24';
        stageText.innerHTML = `<strong style="color:#fbbf24;">Descarga en pausa:</strong> Pulsa «▶ Reanudar» cuando quieras continuar.`;
      } else {
        stageBox.style.borderColor = 'rgba(56, 189, 248, 0.3)';
        stageBox.style.background = 'rgba(56, 189, 248, 0.06)';
        if (stageDot) stageDot.style.background = '#38bdf8';
        const destTarget = typeof window.getStorageDestinationLabel === 'function' ? window.getStorageDestinationLabel() : 'disco';
        stageText.innerHTML = destTarget === 'NAS'
          ? `<strong style="color:#38bdf8;">Descarga activa:</strong> Recibiendo fragmentos en unidad local rápida (SSD). Al 100 % se moverá al almacenamiento destino.`
          : `<strong style="color:#38bdf8;">Descarga activa:</strong> Recibiendo fragmentos en disco local. Al 100% se organizará en tu carpeta de destino.`;
      }
    }

    const prioSel = document.getElementById('insp-priority-select');
    if (prioSel && document.activeElement !== prioSel) {
      prioSel.value = (snap.priority || 'auto').toLowerCase();
    }

    // Partes (con renderizado diferencial y mapa de disponibilidad)
    const parts = detail.parts || snap.parts || [];
    document.getElementById('insp-parts-count').textContent = parts.length;
    renderExpandedParts(parts);

    // Actualizar gráfico por descarga si la pestaña Tráfico está visible
    if (inspectorActiveTab === 'insp-perf') {
      window.renderInspectorDownloadPerf(targetId);
    }

    const nowMs = Date.now();
    // Polling inteligente de fuentes (solo eD2K)
    if (isTorrent) {
      const badge = document.getElementById('insp-peers-count');
      if (badge) badge.textContent = '-';
      if (inspectorActiveTab === 'insp-peers') {
        const summary = document.getElementById('insp-peers-summary');
        const tbody = document.getElementById('insp-peers-list');
        if (summary) summary.textContent = 'Enjambre BitTorrent gestionado por DHT/PEX';
        if (tbody) tbody.innerHTML = '<tr><td colspan="6" style="text-align: center; color: var(--text-muted); padding: 20px;">Los pares BitTorrent se gestionan automáticamente por DHT/PEX en el motor BT.</td></tr>';
      }
    } else if (currentHash && (resetView || inspectorActiveTab === 'insp-peers' || nowMs - lastSourcesRefreshAt >= INSPECTOR_SOURCES_POLL_MS)) {
      lastSourcesRefreshAt = nowMs;
      client.call('sources.list', { fileHash: currentHash }).then(sources => {
        if (selectedDownloadId !== targetId) return;
        const list = Array.isArray(sources) ? sources : (sources.sources || []);
        const badge = document.getElementById('insp-peers-count');
        if (badge) badge.textContent = list.length;
        lastRenderedPeersList = list;
        if (inspectorActiveTab === 'insp-peers') {
          renderInspectorPeersTable(list);
        }
      }).catch(e => console.warn('Error fetching peer count:', e));
    }
  } catch (e) {
    console.error('Error refreshing inspector:', e);
  }
}

function renderExpandedParts(parts) {
  const grid = document.getElementById('insp-parts-grid');
  if (!grid) return;
  if (parts.length === 0) {
    lastRenderedPartsKey = '';
    grid.innerHTML = '<div style="color: var(--text-muted); font-size: 0.85rem; padding: 10px;">Información de partes aún no disponible para esta descarga.</div>';
    document.getElementById('insp-parts-summary').textContent = '0 partes totales';
    return;
  }

  const partsKey = parts
    .map(p => `${p.partIndex}:${p.state || 'm'}:${p.receivedBytes || p.received_bytes || 0}:${p.availableSourceCount ?? p.available_source_count ?? -1}`)
    .join('|');
  if (lastRenderedPartsKey === partsKey && grid.children.length === parts.length) {
    return;
  }
  lastRenderedPartsKey = partsKey;

  let verifiedCount = 0;
  let downloadingCount = 0;
  let zeroSourcesCount = 0;
  let html = '';
  parts.forEach(p => {
    const state = (p.state || 'missing').toLowerCase();
    const recvBytes = p.receivedBytes || p.received_bytes || 0;
    const partSize = p.size || 0;
    const avail = p.availableSourceCount ?? p.available_source_count;
    const availNum = typeof avail === 'number' ? avail : -1;

    let cls = state;
    if (state === 'verified' || state === 'completed') {
      verifiedCount++;
    } else if (state === 'downloading') {
      downloadingCount++;
    } else if (availNum === 0) {
      cls += ' avail-zero';
      zeroSourcesCount++;
    } else if (availNum > 0 && availNum <= 2) {
      cls += ' avail-rare';
    } else if (availNum > 2 && availNum <= 6) {
      cls += ' avail-mid';
    } else if (availNum > 6) {
      cls += ' avail-high';
    }

    const availText = availNum >= 0 ? ` · Fuentes: ${availNum}` : '';
    const sizeText = partSize > 0 ? `${formatBytes(recvBytes)} / ${formatBytes(partSize)}` : formatBytes(recvBytes);
    html += `<div class="part-block ${cls}" title="Parte #${p.partIndex}: ${state.toUpperCase()} · ${sizeText}${availText}"></div>`;
  });
  grid.innerHTML = html;
  const warnZero = zeroSourcesCount > 0 ? ` | ⚠ ${zeroSourcesCount} sin fuentes` : '';
  document.getElementById('insp-parts-summary').textContent = `${parts.length} partes totales | ${verifiedCount} verificadas | ${downloadingCount} descargando${warnZero}`;
}

function classifyPeerBucket(statusLower) {
  if (statusLower === 'connected') return 'connected';
  if (statusLower === 'allowed' || statusLower === 'candidate') return 'available';
  return 'issues';
}

function renderInspectorPeersTable(list) {
  lastRenderedPeersList = list;
  document.getElementById('insp-peers-count').textContent = list.length;

  let cntConnected = 0;
  let cntAvailable = 0;
  let cntIssues = 0;
  list.forEach(s => {
    const b = classifyPeerBucket((s.status || 'allowed').toLowerCase());
    if (b === 'connected') cntConnected++;
    else if (b === 'available') cntAvailable++;
    else cntIssues++;
  });
  document.getElementById('insp-peers-summary').textContent =
    `${list.length} fuentes (${cntConnected} conectadas · ${cntAvailable} disponibles · ${cntIssues} fallos/cooldown)`;

  const tbody = document.getElementById('insp-peers-list');
  if (!tbody) return;
  if (list.length === 0) {
    lastRenderedPeersKey = '';
    tbody.innerHTML = '<tr><td colspan="6" style="text-align: center; color: var(--text-muted); padding: 20px;">Buscando fuentes activas en servidores eD2k y red Kad...</td></tr>';
    return;
  }

  const priorityRank = (st) => {
    if (st === 'connected') return 0;
    if (st === 'allowed' || st === 'candidate') return 1;
    if (st === 'cooldown' || st === 'tried') return 2;
    return 3;
  };

  const filtered = list
    .filter(s => {
      if (inspectorPeersFilter === 'all') return true;
      return classifyPeerBucket((s.status || 'allowed').toLowerCase()) === inspectorPeersFilter;
    })
    .slice()
    .sort((a, b) => {
      const ra = priorityRank((a.status || 'allowed').toLowerCase());
      const rb = priorityRank((b.status || 'allowed').toLowerCase());
      if (ra !== rb) return ra - rb;
      return (a.failCount || 0) - (b.failCount || 0);
    });

  if (filtered.length === 0) {
    lastRenderedPeersKey = '';
    tbody.innerHTML = '<tr><td colspan="6" style="text-align: center; color: var(--text-muted); padding: 20px;">No hay fuentes que coincidan con este filtro.</td></tr>';
    return;
  }

  const peersKey = `${inspectorPeersFilter}:` + filtered
    .map(s => `${s.address || `${s.ip}:${s.port}`}-${s.status}-${s.failCount}-${s.cooldownUntilUnixMs}`)
    .join('|');
  if (lastRenderedPeersKey === peersKey && tbody.children.length === filtered.length) {
    // Nada ha cambiado en la lista filtrada de pares, evitar repintado del DOM
    return;
  }
  lastRenderedPeersKey = peersKey;

  let html = '';
  filtered.forEach(s => {
    const origin = escapeHtml(s.origin || 'Kad / eD2k');
    const addrText = escapeHtml(s.address || `${s.ip}:${s.port}`);
    const swText = s.software
      ? escapeHtml(s.software)
      : '<span style="color: var(--text-muted);">eMule Compatible</span>';
    const status = (s.status || 'Allowed').toLowerCase();
    let statusBadge = '<span class="badge badge-wait">Disponible</span>';
    if (status === 'connected') statusBadge = '<span class="badge badge-dl">Conectado</span>';
    else if (status === 'cooldown') statusBadge = '<span class="badge badge-pause">Cooldown</span>';
    else if (status === 'rejected' || status === 'failed') statusBadge = '<span class="badge badge-error">Rechazado</span>';

    html += `
      <tr>
        <td class="peer-cell-addr"><code>${addrText}</code></td>
        <td class="peer-cell-sw">${swText}</td>
        <td class="peer-cell-origin"><span style="font-size: 0.8rem; color: var(--text-muted);">${origin}</span></td>
        <td class="peer-cell-status">${statusBadge}</td>
        <td class="peer-cell-fails">${s.failCount || 0}</td>
        <td class="peer-cell-cooldown">${s.cooldownUntilUnixMs ? Math.max(0, Math.ceil((s.cooldownUntilUnixMs - Date.now()) / 1000)) + ' s' : '-'}</td>
      </tr>
    `;
  });
  tbody.innerHTML = html;
}

async function refreshInspectorPeers(fileHash) {
  if (!fileHash) return;
  try {
    const sources = await client.call('sources.list', { fileHash });
    const list = Array.isArray(sources) ? sources : (sources.sources || []);
    renderInspectorPeersTable(list);
  } catch (e) {
    console.error('Error fetching sources for inspector:', e);
  }
}

// Configurar pestañas del inspector
document.querySelectorAll('.insp-tab-btn').forEach(btn => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('.insp-tab-btn').forEach(b => b.classList.remove('active'));
    document.querySelectorAll('.insp-view-panel').forEach(p => p.style.display = 'none');
    btn.classList.add('active');
    inspectorActiveTab = btn.dataset.inspTab;
    const target = document.getElementById(inspectorActiveTab);
    if (target) {
      target.style.display = 'block';
      if (inspectorActiveTab === 'insp-peers') {
        refreshInspector(true);
      } else if (inspectorActiveTab === 'insp-perf' && selectedDownloadId) {
        window.renderInspectorDownloadPerf(selectedDownloadId);
      }
    }
  });
});

// Filtros rápidos de la pestaña Pares
document.querySelectorAll('#insp-peers-filter-bar .insp-filter-pill').forEach(pill => {
  pill.addEventListener('click', () => {
    document.querySelectorAll('#insp-peers-filter-bar .insp-filter-pill').forEach(p => p.classList.remove('active'));
    pill.classList.add('active');
    inspectorPeersFilter = pill.dataset.pfilter || 'all';
    renderInspectorPeersTable(lastRenderedPeersList);
  });
});

// Botón rápido Pausar / Reanudar en la cabecera del inspector
const togglePauseBtn = document.getElementById('btn-insp-toggle-pause');
if (togglePauseBtn) {
  togglePauseBtn.onclick = async () => {
    if (!selectedDownloadId) return;
    const wasPaused = togglePauseBtn.dataset.paused === '1';
    togglePauseBtn.disabled = true;
    try {
      await client.call(wasPaused ? 'downloads.resume' : 'downloads.pause', { id: selectedDownloadId });
      await refreshDownloads();
      await refreshInspector(true);
    } catch (e) {
      appNotify('Error cambiando estado de la descarga: ' + (e.message || JSON.stringify(e)), 'error', '❌');
    } finally {
      togglePauseBtn.disabled = false;
    }
  };
}

// Cerrar inspector con la tecla Esc
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || !selectedDownloadId) return;
  const openModal = document.querySelector('.modal.active, .modal-overlay.active, dialog[open]');
  if (openModal) return;
  window.closeInspector();
});

// Redimensionado vertical arrastrable del inspector con persistencia en localStorage
(function initInspectorResizer() {
  const handle = document.getElementById('inspector-resize-handle');
  const content = document.querySelector('#download-inspector .inspector-content');
  if (!handle || !content) return;

  try {
    const saved = Number(localStorage.getItem('pulse_inspector_height'));
    if (saved >= INSPECTOR_MIN_HEIGHT_PX && saved <= INSPECTOR_MAX_HEIGHT_PX) {
      content.style.maxHeight = `${saved}px`;
      content.style.height = `${saved}px`;
    }
  } catch (err) {
    console.warn('[Videodrome] No se pudo leer altura guardada del inspector:', err);
  }

  let dragging = false;
  let startY = 0;
  let startH = 0;

  handle.addEventListener('mousedown', (e) => {
    dragging = true;
    startY = e.clientY;
    startH = content.getBoundingClientRect().height || 260;
    document.body.style.userSelect = 'none';
  });

  document.addEventListener('mousemove', (e) => {
    if (!dragging) return;
    const nextH = Math.max(
      INSPECTOR_MIN_HEIGHT_PX,
      Math.min(INSPECTOR_MAX_HEIGHT_PX, Math.round(startH - (e.clientY - startY)))
    );
    content.style.maxHeight = `${nextH}px`;
    content.style.height = `${nextH}px`;
  });

  document.addEventListener('mouseup', () => {
    if (!dragging) return;
    dragging = false;
    document.body.style.userSelect = '';
    try {
      const finalH = Math.round(content.getBoundingClientRect().height);
      if (finalH >= INSPECTOR_MIN_HEIGHT_PX) {
        localStorage.setItem('pulse_inspector_height', String(finalH));
      }
    } catch (err) {
      console.warn('[Videodrome] No se pudo guardar altura del inspector:', err);
    }
  });
})();

document.getElementById('btn-close-inspector').onclick = window.closeInspector;

document.getElementById('btn-save-insp-priority').onclick = async () => {
  if (!selectedDownloadId) return;
  const priority = document.getElementById('insp-priority-select').value;
  try {
    await client.call('downloads.setPriority', { id: selectedDownloadId, priority });
    addLog('info', `Prioridad cambiada a ${priority.toUpperCase()} para la descarga actual.`);
    refreshDownloads();
  } catch (e) {
    appNotify('Error cambiando prioridad: ' + (e.message || JSON.stringify(e)), 'error', '❌');
  }
};

document.getElementById('btn-add-manual-peer').onclick = async () => {
  if (!selectedDownloadId) return;
  const addr = prompt('Introduce la dirección IP:Puerto del peer (Ej: 192.168.1.50:4662):');
  if (!addr) return;
  try {
    const hash = document.getElementById('insp-hash').textContent;
    await client.call('sources.addManual', { fileHash: hash, address: addr.trim() });
    addLog('success', `Fuente manual ${addr} añadida con éxito.`);
    refreshInspectorPeers(hash);
  } catch (e) {
    appNotify('Error al añadir fuente: ' + (e.message || JSON.stringify(e)), 'error', '❌');
  }
};

const btnInspReaskSources = document.getElementById('btn-insp-reask-sources');
if (btnInspReaskSources) {
  btnInspReaskSources.onclick = async () => {
    if (!selectedDownloadId) return;
    btnInspReaskSources.disabled = true;
    try {
      const res = await client.call('downloads.reaskSources', { id: selectedDownloadId });
      if (res && res.ok) {
        const parts = [];
        if (res.kadTriggered) parts.push('Kad DHT');
        if (res.udpServersQueried > 0) parts.push(`${res.udpServersQueried} servidores UDP`);
        if (res.tcpTriggered) parts.push('servidor TCP');
        const msg = parts.length > 0 ? `Buscando fuentes en ${parts.join(', ')}...` : 'Búsqueda de fuentes lanzada.';
        appNotify(msg, 'success', '🔍');
        addLog('info', msg);
      } else {
        appNotify((res && res.message) || 'Enfriamiento activo, espera unos segundos.', 'info', '⏳');
      }
    } catch (e) {
      appNotify('Error buscando fuentes: ' + (e.message || JSON.stringify(e)), 'error', '❌');
    } finally {
      btnInspReaskSources.disabled = false;
    }
  };
}

// === SERVIDORES ED2K ===
let cachedServers = [];
let cachedServerStatus = null;
let currentServerFilter = 'all';
const SERVER_LOGO_PALETTE = [
  { fg: '#7dd3fc', bg: 'rgba(56, 189, 248, 0.14)', border: 'rgba(56, 189, 248, 0.35)' },
  { fg: '#c4b5fd', bg: 'rgba(167, 139, 250, 0.14)', border: 'rgba(167, 139, 250, 0.35)' },
  { fg: '#5eead4', bg: 'rgba(45, 212, 191, 0.14)', border: 'rgba(45, 212, 191, 0.35)' },
  { fg: '#fcd34d', bg: 'rgba(251, 191, 36, 0.14)', border: 'rgba(251, 191, 36, 0.35)' },
  { fg: '#f9a8d4', bg: 'rgba(244, 114, 182, 0.14)', border: 'rgba(244, 114, 182, 0.35)' },
];

function computeServerMonogram(name) {
  const cleaned = String(name || 'eD2k')
    .replace(/[!¡\[\]().]+/g, ' ')
    .replace(/\bNo\.?\s*\d+\b/gi, ' ')
    .trim();
  const parts = cleaned.split(/[\s\-_]+/).filter(Boolean);
  if (parts.length >= 2) {
    return (parts[0][0] + parts[1][0]).toUpperCase();
  }
  const single = parts[0] || 'ED';
  return single.slice(0, 2).toUpperCase();
}

function pickServerLogoPalette(key) {
  let hash = 0;
  for (let i = 0; i < key.length; i += 1) {
    hash = ((hash * 31) + key.charCodeAt(i)) >>> 0;
  }
  return SERVER_LOGO_PALETTE[hash % SERVER_LOGO_PALETTE.length];
}

function resolveCachedServerLogoUrl(server) {
  const hay = `${server?.name || ''} ${server?.description || ''}`.toLowerCase();
  if (hay.includes('sharing-devils') || hay.includes('sharing devils')) {
    return '/assets/server-logos/sharing-devils.ico';
  }
  if (hay.includes('emule-security') || hay.includes('emule security')) {
    return '/assets/server-logos/emule-security.ico';
  }
  return null;
}

function renderServerLogoHtml(server, small = false) {
  const name = server?.name || 'Servidor eD2k';
  const initials = escapeHtml(computeServerMonogram(name));
  const tone = pickServerLogoPalette(name.toLowerCase());
  const logoUrl = resolveCachedServerLogoUrl(server);
  const sizeCls = small ? ' is-sm' : '';
  const fallbackSpan = `<span class="srv-logo-fallback" style="color:${tone.fg};${logoUrl ? 'display:none;' : ''}">${initials}</span>`;
  const imgTag = logoUrl
    ? `<img src="${logoUrl}" alt="" loading="lazy" onerror="this.style.display='none';if(this.nextElementSibling)this.nextElementSibling.style.display='inline';">`
    : '';
  const boxStyle = logoUrl ? '' : `background:${tone.bg};border-color:${tone.border};`;
  return `<span class="srv-logo-badge${sizeCls}" style="${boxStyle}" aria-hidden="true">${imgTag}${fallbackSpan}</span>`;
}

function formatServerCountCompact(n) {
  const num = Number(n || 0);
  if (!Number.isFinite(num) || num <= 0) return '0';
  if (num >= 1_000_000) return `${(num / 1_000_000).toFixed(2).replace('.', ',')} M`;
  if (num >= 1_000) return `${(num / 1_000).toFixed(1).replace('.', ',')} k`;
  return String(num);
}

function formatServerStatsLine(s) {
  const files = Number(s?.files || 0);
  const users = Number(s?.users || 0);
  if (files <= 0 && users <= 0) return '';
  const parts = [];
  if (files > 0) parts.push(`${formatServerCountCompact(files)} arch.`);
  if (users > 0) parts.push(`${users.toLocaleString('es-ES')} usr.`);
  return parts.join(' · ');
}

let currentServerViewMode = 'table';
let currentServerSort = { key: 'ping', asc: true };

function setServersFilter(filter) {
  currentServerFilter = filter;
  document.querySelectorAll('#servers-filter-pills button').forEach(b => {
    b.classList.toggle('active', b.dataset.sfilter === filter);
  });
  renderServersView();
}

function setServersViewMode(mode) {
  currentServerViewMode = mode;
  document.querySelectorAll('#servers-view-toggle button').forEach(b => {
    b.classList.toggle('active', b.dataset.sview === mode);
  });
  renderServersView();
}

function sortServersBy(key) {
  if (currentServerSort.key === key) {
    currentServerSort.asc = !currentServerSort.asc;
  } else {
    currentServerSort = { key, asc: true };
  }
  renderServersView();
}

function formatServerPingBadge(ping) {
  const p = Number(ping) || 0;
  if (p <= 0) return '<span class="srv-ping-none">—</span>';
  if (p < 50) return `<span class="srv-ping-badge srv-ping-good">● ${p} ms</span>`;
  if (p <= 120) return `<span class="srv-ping-badge srv-ping-med">● ${p} ms</span>`;
  return `<span class="srv-ping-badge srv-ping-bad">● ${p} ms</span>`;
}

function isServerEnabledFlag(s) {
  return s && s.enabled !== false;
}

async function toggleServerEnabled(address, enabled) {
  try {
    await client.call('servers.setEnabled', { address, enabled });
    showToast(enabled ? `Servidor ${address} habilitado` : `Servidor ${address} deshabilitado`, 'info', enabled ? '✅' : '⏸️');
    await refreshServers();
  } catch (e) {
    showToast(`Error al actualizar servidor: ${e.message || e}`, 'error', '❌');
  }
}

async function deleteServerEntry(address, name) {
  try {
    await client.call('servers.delete', { address });
    showToast(`Servidor eliminado: ${name || address}`, 'info', '🗑');
    await refreshServers();
  } catch (e) {
    showToast(`Error al eliminar servidor: ${e.message || e}`, 'error', '❌');
  }
}

async function restoreServersFromUrl(btn, defaultLabel) {
  const prevText = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = 'Descargando server.met...';
  }
  try {
    const res = await client.call('servers.updateFromUrl', {});
    const count = res.imported || res.totalCount || 0;
    const pruned = Number(res.prunedCount || 0);
    const msg = pruned > 0
      ? `Lista actualizada: ${count} servidores (${pruned} obsoletos eliminados)`
      : `Servidores restaurados con éxito: ${count}`;
    appNotify(msg, 'success', '✅');
    await refreshServers();
  } catch (e) {
    appNotify('Error actualizando lista: ' + (e.message || JSON.stringify(e)), 'error', '❌');
  } finally {
    if (btn) {
      btn.disabled = false;
      btn.textContent = defaultLabel || prevText || '🔄 Actualizar server.met desde URL';
    }
  }
}

async function clearAllServers() {
  if (!confirm('¿Seguro que deseas vaciar toda la lista de servidores eD2K? (Se guardará una copia de seguridad local para poder restaurarla)')) return;
  try {
    const res = await client.call('servers.clear', {});
    showToast(`Lista vaciada (${res.deletedCount || 0} servidores eliminados)`, 'info', '🧹');
    await refreshServers();
  } catch (e) {
    showToast(`Error al vaciar servidores: ${e.message || e}`, 'error', '❌');
  }
}

function renderServersView() {
  const tbody = document.getElementById('servers-list');
  const tableWrap = document.getElementById('servers-table-wrap');
  const cardsGrid = document.getElementById('servers-cards-grid');
  if (!tbody) return;

  const sStatus = cachedServerStatus;
  const statusStr = (sStatus && sStatus.status ? sStatus.status : '').toLowerCase();
  const query = (document.getElementById('servers-search-input')?.value || '').trim().toLowerCase();

  // Contadores de píldoras
  const totalCount = cachedServers.length;
  const pingCount = cachedServers.filter(s => (Number(s.ping) || 0) > 0).length;
  const enabledCount = cachedServers.filter(isServerEnabledFlag).length;
  const disabledCount = totalCount - enabledCount;
  const setCnt = (id, v) => { const el = document.getElementById(id); if (el) el.textContent = `(${v})`; };
  setCnt('cnt-srv-all', totalCount);
  setCnt('cnt-srv-ping', pingCount);
  setCnt('cnt-srv-enabled', enabledCount);
  setCnt('cnt-srv-disabled', disabledCount);

  // Actualizar indicadores de ordenación en cabecera
  ['name', 'ping', 'status'].forEach(k => {
    const el = document.getElementById(`srv-sort-${k}`);
    if (el) el.textContent = currentServerSort.key === k ? (currentServerSort.asc ? '▲' : '▼') : '';
  });

  let filtered = cachedServers.filter(s => {
    if (currentServerFilter === 'ping' && !(Number(s.ping) > 0)) return false;
    if (currentServerFilter === 'enabled' && !isServerEnabledFlag(s)) return false;
    if (currentServerFilter === 'disabled' && isServerEnabledFlag(s)) return false;
    if (query) {
      const hay = `${s.name || ''} ${s.address || ''} ${s.description || ''}`.toLowerCase();
      if (!hay.includes(query)) return false;
    }
    return true;
  });

  // Ordenar: servidor conectado siempre primero
  filtered.sort((a, b) => {
    const aConn = statusStr === 'connected' && sStatus.serverAddress === a.address ? 1 : 0;
    const bConn = statusStr === 'connected' && sStatus.serverAddress === b.address ? 1 : 0;
    if (aConn !== bConn) return bConn - aConn;

    const dir = currentServerSort.asc ? 1 : -1;
    if (currentServerSort.key === 'ping') {
      const pa = Number(a.ping) > 0 ? Number(a.ping) : 999999;
      const pb = Number(b.ping) > 0 ? Number(b.ping) : 999999;
      if (pa !== pb) return (pa - pb) * dir;
    } else if (currentServerSort.key === 'status') {
      const ea = isServerEnabledFlag(a) ? 1 : 0;
      const eb = isServerEnabledFlag(b) ? 1 : 0;
      if (ea !== eb) return (eb - ea) * dir;
    }
    return (a.name || '').localeCompare(b.name || '') * dir;
  });

  if (tableWrap && cardsGrid) {
    tableWrap.style.display = currentServerViewMode === 'table' ? 'block' : 'none';
    cardsGrid.style.display = currentServerViewMode === 'cards' ? 'grid' : 'none';
  }

  if (filtered.length === 0) {
    const emptyHtml = cachedServers.length === 0
      ? `<div style="display:flex;flex-direction:column;align-items:center;gap:12px;">
           <div>No hay servidores en la lista. Pulsa el botón para restaurar la lista recomendada automáticamente.</div>
           <button type="button" class="btn btn-primary" onclick="restoreServersFromUrl(this, '🔄 Restaurar lista de servidores automáticamente')">🔄 Restaurar lista de servidores automáticamente</button>
         </div>`
      : 'Ningún servidor coincide con el filtro actual.';
    tbody.innerHTML = `<tr><td colspan="6" style="text-align:center; padding: 25px; color: var(--text-muted);">${emptyHtml}</td></tr>`;
    if (cardsGrid) {
      cardsGrid.innerHTML = `<div style="grid-column: 1 / -1; text-align:center; padding: 25px; color: var(--text-muted);">${emptyHtml}</div>`;
    }
    return;
  }

  if (currentServerViewMode === 'cards' && cardsGrid) {
    cardsGrid.innerHTML = filtered.map(s => {
      const isConnected = statusStr === 'connected' && sStatus.serverAddress === s.address;
      const isRecommended = Boolean(window.cachedRecommendedServerAddress && window.cachedRecommendedServerAddress === s.address);
      const enabled = isServerEnabledFlag(s);
      const pingHtml = formatServerPingBadge(s.ping);
      const safeAddr = escapeHtml(s.address || '');
      const safeName = escapeHtml(s.name || 'Servidor eD2k');
      const safeDesc = escapeHtml(s.description || 'Sin descripción');
      const isIpv6 = (s.address || '').includes('[') || (s.description || '').toLowerCase().includes('ipv6');
      const ipv6Chip = isIpv6 ? '<span class="srv-chip-ipv6">IPv6</span>' : '';
      const recChip = isRecommended ? '<span class="badge badge-tone-success" style="margin-left:6px;font-size:0.65rem;padding:1px 6px;">★ Recomendado</span>' : '';
      const statsLine = formatServerStatsLine(s);
      const logoHtml = renderServerLogoHtml(s, false);
      const statusBadge = isConnected
        ? '<span class="badge badge-completed">🟢 Conectado</span>'
        : (enabled ? '<span class="badge badge-wait">⚪ Disponible</span>' : '<span class="badge" style="background: rgba(100,116,139,0.2); color: #94a3b8;">⏸ Deshabilitado</span>');

      return `
        <div class="srv-card-item ${isConnected ? 'is-connected' : ''} ${!enabled ? 'is-disabled' : ''}">
          <div style="display: flex; justify-content: space-between; align-items: flex-start; gap: 8px;">
            <div style="display: flex; align-items: center; gap: 10px; min-width: 0;">
              ${logoHtml}
              <div style="min-width: 0;">
                <div style="font-weight: 700; color: #fff; font-size: 0.92rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;">${safeName}${ipv6Chip}${recChip}</div>
                <code style="font-size: 0.76rem; color: var(--text-muted);">${safeAddr}${statsLine ? ` · ${escapeHtml(statsLine)}` : ''}</code>
              </div>
            </div>
            ${pingHtml}
          </div>
          <div style="font-size: 0.78rem; color: var(--text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis;" title="${safeDesc}">${safeDesc}</div>
          <div style="display: flex; justify-content: space-between; align-items: center; gap: 8px; margin-top: auto; padding-top: 6px; border-top: 1px solid rgba(255,255,255,0.06);">
            ${statusBadge}
            <div class="srv-row-actions">
              <button type="button" class="srv-icon-btn" data-addr="${safeAddr}" data-enable="${!enabled}" onclick="toggleServerEnabled(this.dataset.addr, this.dataset.enable === 'true')" title="${enabled ? 'Deshabilitar' : 'Habilitar'}">${enabled ? '⏸' : '▶'}</button>
              <button type="button" class="srv-icon-btn is-danger" data-addr="${safeAddr}" data-name="${safeName}" onclick="deleteServerEntry(this.dataset.addr, this.dataset.name)" title="Eliminar">🗑</button>
              ${isConnected
                ? `<button type="button" class="btn btn-sm btn-danger" onclick="disconnectServer()">Desconectar</button>`
                : `<button type="button" class="btn btn-sm btn-primary" data-addr="${safeAddr}" onclick="connectServer(this.dataset.addr)" ${!enabled ? 'disabled' : ''}>Conectar</button>`}
            </div>
          </div>
        </div>
      `;
    }).join('');
    return;
  }

  let html = '';
  filtered.forEach(s => {
    const isConnected = statusStr === 'connected' && sStatus.serverAddress === s.address;
    const isRecommended = Boolean(window.cachedRecommendedServerAddress && window.cachedRecommendedServerAddress === s.address);
    const enabled = isServerEnabledFlag(s);
    const safeAddr = escapeHtml(s.address || '');
    const safeName = escapeHtml(s.name || 'Servidor eD2k');
    const safeDesc = escapeHtml(s.description || '—');
    const isIpv6 = (s.address || '').includes('[') || (s.description || '').toLowerCase().includes('ipv6');
    const ipv6Chip = isIpv6 ? '<span class="srv-chip-ipv6">IPv6</span>' : '';
    const recChip = isRecommended ? '<span class="badge badge-tone-success" style="margin-left:6px;font-size:0.65rem;padding:1px 6px;">★ Recomendado</span>' : '';
    const statusBadge = isConnected
      ? '<span class="badge badge-completed">🟢 Conectado</span>'
      : (enabled ? '<span class="badge badge-wait">⚪ Disponible</span>' : '<span class="badge" style="background: rgba(100,116,139,0.2); color: #94a3b8;">⏸ Deshabilitado</span>');

    html += `
      <tr class="${isConnected ? 'srv-row-connected' : ''} ${!enabled ? 'srv-row-disabled' : ''}">
        <td><div style="display: inline-flex; align-items: center; gap: 8px;">${renderServerLogoHtml(s, true)}<strong style="color: #fff;">${safeName}</strong>${ipv6Chip}${recChip}</div></td>
        <td><code>${safeAddr}</code></td>
        <td style="color: var(--text-muted); font-size: 0.8rem; max-width: 260px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;" title="${safeDesc}">${safeDesc}</td>
        <td>${formatServerPingBadge(s.ping)}</td>
        <td>${statusBadge}</td>
        <td style="text-align: right;">
          <div class="srv-row-actions">
            <button type="button" class="srv-icon-btn" onclick="toggleServerEnabled('${safeAddr}', ${!enabled})" title="${enabled ? 'Deshabilitar servidor' : 'Habilitar servidor'}">${enabled ? '⏸' : '▶'}</button>
            <button type="button" class="srv-icon-btn is-danger" onclick="deleteServerEntry('${safeAddr}', '${safeName}')" title="Eliminar servidor">🗑</button>
            ${isConnected
              ? `<button type="button" class="btn btn-sm btn-danger" onclick="disconnectServer()">Desconectar</button>`
              : `<button type="button" class="btn btn-sm btn-primary" onclick="connectServer('${safeAddr}')" ${!enabled ? 'disabled' : ''}>Conectar</button>`}
          </div>
        </td>
      </tr>
    `;
  });
  tbody.innerHTML = html;
}

async function refreshServers() {
  try {
    const res = await client.call('servers.list');
    const servers = res.servers || [];
    cachedServers = servers;
    window.cachedRecommendedServerAddress = res.recommendedAddress || null;
    document.getElementById('servers-summary').textContent = `${servers.length} servidores configurados`;

    const sStatus = await client.call('servers.status');
    cachedServerStatus = sStatus;
    const connCard = document.getElementById('connected-server-card');
    const headerEd2k = document.getElementById('ed2k-status');

    const statusStr = (sStatus && sStatus.status ? sStatus.status : '').toLowerCase();
    if (statusStr === 'connected') {
      connCard.style.display = 'block';
      document.getElementById('cs-name').textContent = sStatus.serverName || sStatus.serverAddress || 'Servidor';
      document.getElementById('cs-desc').textContent = `Dirección: ${sStatus.serverAddress || '-'}${sStatus.serverDesc ? ` · ${sStatus.serverDesc}` : ''}`;
      document.getElementById('cs-highid-badge').textContent = sStatus.isHighId ? 'HighID ✔' : 'LowID ⚠';
      document.getElementById('cs-highid-badge').className = sStatus.isHighId ? 'badge badge-completed' : 'badge badge-completing';
      document.getElementById('cs-stats').textContent = `${(sStatus.currentUsers || 0).toLocaleString('es-ES')} users · ${(sStatus.currentFiles || 0).toLocaleString('es-ES')} files`;

      headerEd2k.innerHTML = `<span class="sb-lbl">eD2k</span> <span style="color: ${sStatus.isHighId ? '#34d399' : '#fbbf24'};">${sStatus.isHighId ? 'HighID' : 'LowID'}</span>`;
      headerEd2k.style.color = '';
      const p2pDot = document.getElementById('p2p-net-dot');
      if (p2pDot) {
        p2pDot.textContent = '';
        p2pDot.style.background = sStatus.isHighId ? '#34d399' : '#fbbf24';
        p2pDot.style.boxShadow = sStatus.isHighId ? '0 0 6px rgba(52, 211, 153, 0.6)' : '0 0 6px rgba(251, 191, 36, 0.5)';
      }

      // Chequeo proactivo de LowID para ofrecer tutorial
      evaluateLowIdState(sStatus.isHighId, null);
    } else if (statusStr === 'connecting') {
      connCard.style.display = 'none';
      headerEd2k.innerHTML = '<span class="sb-lbl">eD2k</span> <span style="color: #fbbf24;">Conectando...</span>';
      headerEd2k.style.color = '';
      const p2pDot = document.getElementById('p2p-net-dot');
      if (p2pDot) {
        p2pDot.textContent = '';
        p2pDot.style.background = '#fbbf24';
        p2pDot.style.boxShadow = 'none';
      }
    } else {
      connCard.style.display = 'none';
      headerEd2k.innerHTML = '<span class="sb-lbl">eD2k</span> <span style="color: var(--text-muted);">Off</span>';
      headerEd2k.style.color = '';
      const p2pDot = document.getElementById('p2p-net-dot');
      if (p2pDot) {
        p2pDot.textContent = '';
        p2pDot.style.background = '#64748b';
        p2pDot.style.boxShadow = 'none';
      }
    }

    renderServersView();
  } catch (e) {
    console.error('Error refreshing servers:', e);
  }
}

// === KADEMLIA STATUS & CONTACTOS ===
async function refreshKad() {
  try {
    const kStatus = await client.call('kad.status');
    const kadHeader = document.getElementById('kad-status');
    const natPill = document.getElementById('nat-pill');

    if (kStatus && kStatus.isUdpActive) {
      const count = kStatus.totalContacts || kStatus.dbContactsCount || 0;
      kadHeader.innerHTML = `<span class="sb-lbl">Kad</span> <span class="sb-val" style="color: ${count > 0 ? '#e2e8f0' : '#fbbf24'};">${count} nodos</span>`;
      kadHeader.style.color = '';

      document.getElementById('kad-card-state').textContent = count > 0 ? '🟢 Conectado (DHT Activo)' : '🟡 Conectando...';
      document.getElementById('kad-card-state').style.color = count > 0 ? '#34d399' : '#fbbf24';
      document.getElementById('kad-card-bind').textContent = `UDP: ${kStatus.udpBindAddress || '0.0.0.0:4672'}`;
      document.getElementById('kad-card-nodes').textContent = kStatus.totalContacts || 0;
      document.getElementById('kad-card-db-nodes').textContent = `${kStatus.dbContactsCount || 0} contactos en DB`;

      const fw = kStatus.udpFirewallStatus || 'unverified';
      let fwLabel = 'Abierto (OK)';
      let fwColor = 'var(--download-color)';
      if (fw === 'firewalled') {
        fwLabel = 'Tras NAT (Firewalled)';
        fwColor = 'var(--warning)';
      } else if (fw === 'testing' || fw === 'unverified') {
        fwLabel = 'Verificando...';
        fwColor = 'var(--text-muted)';
      }
      document.getElementById('kad-card-firewall').textContent = fwLabel;
      document.getElementById('kad-card-firewall').style.color = fwColor;
      natPill.textContent = `Kad: ${fwLabel}`;
      natPill.style.color = fwColor;

      document.getElementById('kad-card-packets').textContent = `⬇ ${kStatus.packetsReceived || 0} pkts / ⬆ ${kStatus.packetsSent || 0} pkts`;

      // Evaluar si Kad está en estado firewalled
      evaluateLowIdState(null, fw);
    } else {
      kadHeader.textContent = '⚪ Kad: Desconectado';
      kadHeader.style.color = 'var(--text-muted)';
      document.getElementById('kad-card-state').textContent = '⚪ Desconectado';
      document.getElementById('kad-card-state').style.color = 'var(--text-muted)';
      natPill.textContent = 'Kad: Desconectado';
      natPill.style.color = 'var(--text-muted)';
    }
  } catch (e) {
    console.error('Error refreshing Kad:', e);
  }
}

async function refreshKadContacts() {
  try {
    const res = await client.call('kad.listContacts', { limit: 100 });
    const list = res.contacts || [];
    const tbody = document.getElementById('kad-contacts-list');
    document.getElementById('kad-contacts-summary').textContent = `${list.length} contactos en tabla de enrutamiento`;

    if (list.length === 0) {
      tbody.innerHTML = `<tr><td colspan="5" style="text-align:center; padding: 25px; color: var(--text-muted);">No hay contactos en memoria. Pulsa "Bootstrap Kad desde URL" para descubrir nodos.</td></tr>`;
      return;
    }

    let html = '';
    list.slice(0, 50).forEach(c => {
      html += `
        <tr>
          <td><code>${c.ip}:${c.udpPort}</code></td>
          <td><code style="font-size: 0.75rem; color: var(--text-muted);">${(c.kadId || '').substring(0, 16)}...</code></td>
          <td>v${c.version || 0}</td>
          <td>${c.verified ? '<span class="badge badge-dl">Sí</span>' : '<span class="badge badge-wait">No</span>'}</td>
          <td>${c.failCount || 0}</td>
        </tr>
      `;
    });
    tbody.innerHTML = html;
  } catch (e) {
    console.error('Error fetching Kad contacts:', e);
  }
}

let sharesCache = [];
let sharesFilter = 'all';
let sharesSearch = '';
let sharesSortKey = 'name';
let sharesSortDir = 'asc';
let sharesViewMode = (() => {
  try {
    const saved = localStorage.getItem('pulsecore_shares_view_mode');
    return (saved === 'table' || saved === 'folders' || saved === 'grid') ? saved : 'grid';
  } catch (_) {
    return 'grid';
  }
})();
const sharesOpenFolders = new Set();
let sharePosterCacheLibLen = -1;
const sharePosterCache = new Map();

function classifyShare(sf) {
  const name = sf.fileName || '';
  const path = sf.filePath || '';
  const isSeries = /\/series\//i.test(path) || /\/tv shows\//i.test(path) || /S\d{1,2}E\d{1,2}/i.test(name);
  const kind = isSeries ? 'series' : 'movies';

  const resMatch = name.match(/\b(2160p|4K|1080p|720p|480p|SD)\b/i);
  const resolution = resMatch ? resMatch[1].toUpperCase() : '';
  const extMatch = name.match(/\.([a-z0-9]{2,5})$/i);
  const ext = extMatch ? extMatch[1].toUpperCase() : '';

  const normalized = path.replace(/\\/g, '/');
  const parts = normalized.split('/').filter(Boolean);
  const parentParts = parts.length > 1 ? parts.slice(0, -1) : [];
  const cleanParts = parentParts.map(p => p.replace(/\s*\[(tmdb|tvdb)id-\d+\]/gi, '').trim()).filter(Boolean);
  const relFolder = cleanParts.slice(-2).join(' › ');
  const folderGroup = cleanParts.length > 0
    ? (/^season\s+\d+/i.test(cleanParts[cleanParts.length - 1]) && cleanParts.length >= 2
        ? cleanParts[cleanParts.length - 2]
        : cleanParts[cleanParts.length - 1])
    : (isSeries ? 'Series' : 'Películas');

  return { kind, resolution, ext, relFolder, folderGroup };
}

function updateSharesKpisAndCounts(list, p2pRatio = null) {
  let totalSize = 0;
  let totalUploaded = 0;
  let activeRate = 0;
  let activeCount = 0;
  let moviesCount = 0;
  let seriesCount = 0;
  let withUploadsCount = 0;

  list.forEach(sf => {
    totalSize += sf.fileSize || 0;
    totalUploaded += sf.uploadedBytes || 0;
    if ((sf.uploadRateBps || 0) > 0) {
      activeRate += sf.uploadRateBps;
      activeCount++;
    }
    if ((sf.uploadedBytes || 0) > 0) withUploadsCount++;
    const meta = classifyShare(sf);
    if (meta.kind === 'series') seriesCount++;
    else moviesCount++;
  });

  const badge = document.getElementById('shares-count-badge');
  if (badge) badge.textContent = `${list.length} archivos`;

  const kpiFiles = document.getElementById('shares-kpi-files');
  const kpiSize = document.getElementById('shares-kpi-size');
  const kpiUploaded = document.getElementById('shares-kpi-uploaded');
  const kpiWithUploads = document.getElementById('shares-kpi-with-uploads');
  const kpiRatio = document.getElementById('shares-kpi-ratio');
  const kpiRatioSub = document.getElementById('shares-kpi-ratio-sub');
  const kpiLive = document.getElementById('shares-kpi-live');
  const kpiLiveSub = document.getElementById('shares-kpi-live-sub');
  const kpiLiveCard = document.getElementById('shares-kpi-live-card');

  if (kpiFiles) kpiFiles.textContent = `${list.length} archivos`;
  if (kpiSize) kpiSize.textContent = `${formatBytes(totalSize)} compartidos`;
  if (kpiUploaded) kpiUploaded.textContent = formatBytes(totalUploaded);
  if (kpiWithUploads) kpiWithUploads.textContent = `${withUploadsCount} archivos con tráfico`;
  if (kpiRatio) {
    const fallbackRatio = totalSize > 0 ? (totalUploaded / totalSize) : 0;
    let displayRatio = fallbackRatio;
    let subText = 'Subido / tamaño';
    let healthCls = '';
    let tooltip = '';

    if (p2pRatio && typeof p2pRatio === 'object') {
      const hasP2pDl = typeof p2pRatio.p2pRatio === 'number' && Number.isFinite(p2pRatio.p2pRatio);
      const libRatio = typeof p2pRatio.libraryRatio === 'number' ? p2pRatio.libraryRatio : fallbackRatio;
      displayRatio = hasP2pDl ? p2pRatio.p2pRatio : libRatio;
      if (p2pRatio.udRatioLimitActive) {
        subText = 'Límite ratio eMule (<20 KB/s subida)';
      } else if (hasP2pDl) {
        subText = `Subido / descargado · Biblio ${libRatio.toFixed(2)}×`;
      } else {
        subText = 'Subido / tamaño en disco';
      }
      if (p2pRatio.health === 'healthy') healthCls = 'is-ratio-healthy';
      else if (p2pRatio.health === 'warning') healthCls = 'is-ratio-warn';
      else if (p2pRatio.health === 'low') healthCls = 'is-ratio-low';
      tooltip = `P2P acumulado: ↑ ${formatBytes(p2pRatio.uploadedBytes || 0)} / ↓ ${formatBytes(p2pRatio.downloadedBytes || 0)} · Biblioteca: ${libRatio.toFixed(2)}×`;
    }

    kpiRatio.textContent = `${displayRatio.toFixed(2)}×`;
    kpiRatio.classList.remove('is-ratio-healthy', 'is-ratio-warn', 'is-ratio-low');
    if (healthCls) kpiRatio.classList.add(healthCls);
    if (tooltip) kpiRatio.title = tooltip;
    if (kpiRatioSub) kpiRatioSub.textContent = subText;
  }
  if (kpiLive) kpiLive.textContent = activeCount > 0 ? `${formatBytes(activeRate)}/s` : '-';
  if (kpiLiveSub) {
    kpiLiveSub.textContent = activeCount > 0
      ? `${activeCount} ${activeCount === 1 ? 'subida activa' : 'subidas activas'}`
      : 'Sin envíos activos';
  }
  if (kpiLiveCard) kpiLiveCard.classList.toggle('is-live', activeCount > 0);

  const setCnt = (id, val) => {
    const el = document.getElementById(id);
    if (el) el.textContent = `(${val})`;
  };
  setCnt('shares-cnt-all', list.length);
  setCnt('shares-cnt-uploading', activeCount);
  setCnt('shares-cnt-movies', moviesCount);
  setCnt('shares-cnt-series', seriesCount);
  setCnt('shares-cnt-uploaded', withUploadsCount);
}

function getFilteredAndSortedShares() {
  const q = sharesSearch.trim().toLowerCase();
  const filtered = sharesCache.filter(sf => {
    const meta = classifyShare(sf);
    if (sharesFilter === 'uploading' && !(sf.uploadRateBps > 0)) return false;
    if (sharesFilter === 'movies' && meta.kind !== 'movies') return false;
    if (sharesFilter === 'series' && meta.kind !== 'series') return false;
    if (sharesFilter === 'uploaded' && !(sf.uploadedBytes > 0)) return false;

    if (q) {
      const hay = `${sf.fileName || ''} ${sf.filePath || ''} ${meta.relFolder}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });

  const dir = sharesSortDir === 'asc' ? 1 : -1;
  filtered.sort((a, b) => {
    switch (sharesSortKey) {
      case 'size':
        return ((a.fileSize || 0) - (b.fileSize || 0)) * dir;
      case 'uploaded':
        return ((a.uploadedBytes || 0) - (b.uploadedBytes || 0)) * dir;
      case 'rate':
        return ((a.uploadRateBps || 0) - (b.uploadRateBps || 0)) * dir;
      case 'priority':
        return String(a.upPriority || 'normal').localeCompare(String(b.upPriority || 'normal')) * dir;
      case 'name':
      default:
        return String(a.fileName || '').localeCompare(String(b.fileName || ''), 'es', { sensitivity: 'base' }) * dir;
    }
  });
  return filtered;
}

function updateSharesSortIcons() {
  ['name', 'size', 'priority', 'uploaded', 'rate'].forEach(k => {
    const el = document.getElementById(`shares-sort-${k}`);
    if (el) {
      el.textContent = sharesSortKey === k ? (sharesSortDir === 'asc' ? '▲' : '▼') : '';
    }
  });
}

function renderShareBadgesHtml(meta) {
  let badges = '';
  if (meta.resolution) {
    badges += `<span class="share-meta-chip is-res">${escapeHtml(meta.resolution)}</span>`;
  }
  if (meta.ext) {
    badges += `<span class="share-meta-chip">${escapeHtml(meta.ext)}</span>`;
  }
  return badges;
}

function renderShareTypeIcon(kind) {
  if (kind === 'series') {
    return `<span class="share-type-icon is-series" title="Serie"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="15" x="2" y="7" rx="2" ry="2"/><polyline points="17 2 12 7 7 2"/></svg></span>`;
  }
  return `<span class="share-type-icon is-movie" title="Película"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18"/><path d="M17 3v18"/><path d="M3 12h18"/></svg></span>`;
}

/**
 * Limpia del nombre mostrado la extensión y etiquetas de resolución redundantes (ya visibles en badges).
 */
function formatShareDisplayName(rawName) {
  if (!rawName) return '';
  return rawName
    .replace(/\.(mkv|mp4|avi|mov|wmv|flv|webm|m4v|ts|mpg|mpeg)$/i, '')
    .replace(/\s*\[(4k|2160p|1080p|720p|480p|hdr|hevc|x265|x264)\]/gi, '')
    .trim();
}

/**
 * Resuelve y cachea la portada de Filmoteca y episodio asociado para un archivo compartido.
 */
function resolveSharePosterMeta(rawName, filePath) {
  const lib = (typeof mediaLibraryItems !== 'undefined' && Array.isArray(mediaLibraryItems)) ? mediaLibraryItems : [];
  if (lib.length !== sharePosterCacheLibLen) {
    sharePosterCache.clear();
    sharePosterCacheLibLen = lib.length;
  }

  const key = `${rawName || ''}|${filePath || ''}`;
  if (sharePosterCache.has(key)) {
    return sharePosterCache.get(key);
  }

  const epInfo = typeof window.extractSeasonEpisodeInfo === 'function'
    ? window.extractSeasonEpisodeInfo(rawName)
    : { season: null, episode: null, label: '' };
  const matched = typeof window.findMatchingMediaForDownload === 'function'
    ? window.findMatchingMediaForDownload(rawName, filePath)
    : null;

  let posterUrl = '';
  let mediaId = null;
  if (matched) {
    mediaId = matched.id || null;
    const resolved = typeof window.resolveDownloadPosterUrl === 'function'
      ? window.resolveDownloadPosterUrl(matched, epInfo.season)
      : (matched.posterPath || matched.posterUrl || '');
    if (resolved && !String(resolved).endsWith('poster-fallback.svg')) {
      posterUrl = resolved;
    }
  }

  const result = { posterUrl, mediaId, epLabel: epInfo.label || '' };
  sharePosterCache.set(key, result);
  return result;
}

/**
 * Renderiza la miniatura o portada de un archivo compartido con fallback al icono de tipo.
 */
function renderSharePosterThumb(sf, meta, sizeClass = 'card') {
  const poster = resolveSharePosterMeta(sf.fileName || '', sf.filePath || '');
  const cls = `share-poster-thumb share-poster-thumb--${sizeClass}`;
  const fallbackCls = `share-poster-fallback share-poster-fallback--${sizeClass}`;
  const fallbackIcon = renderShareTypeIcon(meta.kind);
  const canOpenDetail = poster.mediaId && typeof window.openMediaDetail === 'function';
  const clickAttr = canOpenDetail
    ? ` onclick="event.stopPropagation(); window.openMediaDetail(${poster.mediaId})" title="Ver ficha en Filmoteca"`
    : '';
  const clickableCls = canOpenDetail ? ' is-clickable' : '';

  if (!poster.posterUrl) {
    return `<div class="${fallbackCls}${clickableCls}"${clickAttr}>${fallbackIcon}</div>`;
  }

  return `
    <div class="share-poster-box share-poster-box--${sizeClass}${clickableCls}"${clickAttr}>
      <img class="${cls}" src="${escapeHtml(poster.posterUrl)}" alt="" loading="lazy" decoding="async" onerror="this.style.display='none'; if(this.nextElementSibling) this.nextElementSibling.style.display='inline-flex';">
      <div class="${fallbackCls}" style="display: none;">${fallbackIcon}</div>
    </div>
  `;
}

function renderSharesGrid(list) {
  const container = document.getElementById('shares-grid-list');
  if (!container) return;
  if (list.length === 0) {
    container.innerHTML = `<div class="shares-empty-state">No hay archivos compartidos que coincidan con los filtros actuales.</div>`;
    return;
  }

  container.innerHTML = list.map((sf) => {
    const meta = classifyShare(sf);
    const poster = resolveSharePosterMeta(sf.fileName || '', sf.filePath || '');
    const fileSize = sf.fileSize || 0;
    const uploaded = sf.uploadedBytes || 0;
    const rate = sf.uploadRateBps || 0;
    const isUploading = rate > 0;
    const sizeStr = formatBytes(fileSize);
    const upTotalStr = formatBytes(uploaded);
    const rateStr = isUploading ? `${formatBytes(rate)}/s` : '';
    const priority = sf.upPriority || 'normal';
    const ratio = fileSize > 0 ? (uploaded / fileSize) : 0;
    const ratioWidth = Math.min(100, Math.round(ratio * 100));
    const ratioLabel = ratio >= 0.05 ? `${ratio.toFixed(1)}×` : '';
    const hash = sf.fileHash || sf.hash || '';
    const copyBtn = hash
      ? `<button type="button" class="share-copy-btn" onclick="copyShareEd2kLink('${escapeHtml(hash)}', '${encodeURIComponent(sf.fileName || '')}', ${fileSize})" title="Copiar enlace eD2k" aria-label="Copiar enlace eD2k"><svg class="pc-ico pc-ico--xs" aria-hidden="true"><use href="/assets/pulse-icons.svg?v=1#pc-link"></use></svg></button>`
      : '';

    return `
      <article class="share-media-card ${isUploading ? 'is-uploading' : ''}" title="${escapeHtml(sf.filePath || sf.fileName || '')}">
        ${renderSharePosterThumb(sf, meta, 'card')}
        <div class="share-card-body">
          <div class="share-card-head">
            <div class="share-card-title-wrap">
              <span class="share-card-title">${escapeHtml(formatShareDisplayName(sf.fileName || ''))}</span>
              ${poster.epLabel ? `<span class="share-ep-chip">${escapeHtml(poster.epLabel)}</span>` : ''}
            </div>
            ${copyBtn}
          </div>
          <div class="share-file-meta-row">
            ${renderShareBadgesHtml(meta)}
            <span class="share-path-sub">${escapeHtml(meta.relFolder || sf.filePath || '')}</span>
          </div>
          <div class="share-card-footer tabular-nums">
            <div class="share-card-stats">
              <span class="share-card-size">${sizeStr}</span>
              <span class="badge badge-sub" style="text-transform: capitalize;">${escapeHtml(priority)}</span>
              <span class="share-card-up ${uploaded > 0 ? 'has-traffic' : ''}">↑ ${upTotalStr}</span>
              ${uploaded > 0 ? `<span class="share-ratio-wrap"><span class="share-ratio-bar"><span class="share-ratio-fill" style="width: ${ratioWidth}%"></span></span>${ratioLabel ? `<span class="share-ratio-badge">${ratioLabel}</span>` : ''}</span>` : ''}
            </div>
            ${isUploading ? `<span class="share-live-rate"><span class="share-live-dot"></span>${rateStr}</span>` : ''}
          </div>
        </div>
      </article>
    `;
  }).join('');
}

function renderSharesTableRows(list) {
  const tbody = document.getElementById('shares-list');
  if (!tbody) return;
  if (list.length === 0) {
    tbody.innerHTML = `<tr><td colspan="5" style="text-align:center; padding: 28px; color: var(--text-muted);">No hay archivos compartidos que coincidan con los filtros actuales.</td></tr>`;
    return;
  }

  let html = '';
  list.forEach(sf => {
    const meta = classifyShare(sf);
    const fileSize = sf.fileSize || 0;
    const uploaded = sf.uploadedBytes || 0;
    const rate = sf.uploadRateBps || 0;
    const isUploading = rate > 0;
    const sizeStr = formatBytes(fileSize);
    const upTotalStr = formatBytes(uploaded);
    const rateStr = isUploading ? `${formatBytes(rate)}/s` : '-';
    const priority = sf.upPriority || 'normal';
    const ratio = fileSize > 0 ? (uploaded / fileSize) : 0;
    const ratioWidth = Math.min(100, Math.round(ratio * 100));
    const ratioLabel = ratio >= 0.05 ? `${ratio.toFixed(1)}×` : '';

    html += `
      <tr class="${isUploading ? 'share-row-uploading' : ''}">
        <td title="${escapeHtml(sf.filePath || sf.fileName || '')}">
          <div class="share-file-cell">
            ${renderSharePosterThumb(sf, meta, 'mini')}
            <div style="min-width: 0; flex: 1;">
              <div class="share-file-title-row">
                <span class="share-file-name">${escapeHtml(formatShareDisplayName(sf.fileName || ''))}</span>
              </div>
              <div class="share-file-meta-row">
                ${renderShareBadgesHtml(meta)}
                <span class="share-path-sub">${escapeHtml(meta.relFolder || sf.filePath || '')}</span>
              </div>
            </div>
          </div>
        </td>
        <td class="tabular-nums shares-col-num">${sizeStr}</td>
        <td class="shares-col-center"><span class="badge badge-sub" style="text-transform: capitalize;">${escapeHtml(priority)}</span></td>
        <td class="tabular-nums shares-col-num">
          <div style="color: ${uploaded > 0 ? 'var(--text)' : 'var(--text-dim)'}; font-weight: ${uploaded > 0 ? '600' : '400'};">${upTotalStr}</div>
          ${uploaded > 0 ? `<div class="share-ratio-wrap"><div class="share-ratio-bar"><div class="share-ratio-fill" style="width: ${ratioWidth}%"></div></div>${ratioLabel ? `<span class="share-ratio-badge">${ratioLabel}</span>` : ''}</div>` : ''}
        </td>
        <td class="tabular-nums shares-col-num">
          ${isUploading
            ? `<span class="share-live-rate"><span class="share-live-dot"></span>${rateStr}</span>`
            : `<span style="color: var(--text-dim);">-</span>`}
        </td>
      </tr>
    `;
  });
  tbody.innerHTML = html;
}

function renderSharesFolders(list) {
  const container = document.getElementById('shares-folders-list');
  if (!container) return;
  if (list.length === 0) {
    container.innerHTML = `<div style="text-align:center; padding: 28px; color: var(--text-muted); background: var(--card-bg); border: 1px solid var(--border-subtle); border-radius: 10px;">No hay carpetas que coincidan con los filtros actuales.</div>`;
    return;
  }

  const groupsMap = new Map();
  list.forEach(sf => {
    const meta = classifyShare(sf);
    const key = `${meta.kind}:${meta.folderGroup}`;
    if (!groupsMap.has(key)) {
      groupsMap.set(key, {
        key,
        name: meta.folderGroup,
        kind: meta.kind,
        items: [],
        totalSize: 0,
        totalUploaded: 0,
        activeRate: 0,
      });
    }
    const g = groupsMap.get(key);
    g.items.push({ sf, meta });
    g.totalSize += sf.fileSize || 0;
    g.totalUploaded += sf.uploadedBytes || 0;
    g.activeRate += sf.uploadRateBps || 0;
  });

  const groups = Array.from(groupsMap.values());
  let html = '';
  groups.forEach(g => {
    const isOpen = sharesOpenFolders.has(g.key) || sharesSearch.trim().length > 0 || sharesFilter === 'uploading';
    const safeKey = encodeURIComponent(g.key);
    const groupRatio = (g.totalSize > 0 && g.totalUploaded > 0) ? (g.totalUploaded / g.totalSize) : 0;
    const groupRatioStr = groupRatio >= 0.05 ? `${groupRatio.toFixed(1)}×` : '';
    const leadItem = g.items[0];
    html += `
      <div class="share-folder-card ${isOpen ? 'open' : ''}">
        <button type="button" class="share-folder-head" onclick="toggleShareFolder('${safeKey}')">
          <div style="display: flex; align-items: center; gap: 10px; min-width: 0;">
            <span class="share-folder-chevron">▶</span>
            ${leadItem ? renderSharePosterThumb(leadItem.sf, leadItem.meta, 'folder') : renderShareTypeIcon(g.kind)}
            <span class="share-folder-title">${escapeHtml(g.name)}</span>
            <span class="badge badge-sub">${g.items.length} ${g.items.length === 1 ? 'archivo' : 'archivos'}</span>
            ${g.activeRate > 0 ? `<span class="share-live-rate" style="font-size: 0.74rem;"><span class="share-live-dot"></span>${formatBytes(g.activeRate)}/s</span>` : ''}
          </div>
          <div class="share-folder-meta tabular-nums">
            <span>${formatBytes(g.totalSize)}</span>
            <span style="color: ${g.totalUploaded > 0 ? 'var(--primary)' : 'var(--text-dim)'};">↑ ${formatBytes(g.totalUploaded)}</span>
            ${groupRatioStr ? `<span class="share-ratio-badge">${groupRatioStr}</span>` : ''}
          </div>
        </button>
        <div class="share-folder-body">
          ${g.items.map(({ sf, meta }) => {
            const rate = sf.uploadRateBps || 0;
            const uploaded = sf.uploadedBytes || 0;
            return `
              <div class="share-folder-row ${rate > 0 ? 'is-uploading' : ''}">
                <div style="display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1;">
                  <span class="share-file-name">${escapeHtml(sf.fileName || '')}</span>
                  ${renderShareBadgesHtml(meta)}
                </div>
                <div class="share-folder-row-stats tabular-nums">
                  <span>${formatBytes(sf.fileSize || 0)}</span>
                  <span style="color: ${uploaded > 0 ? 'var(--text)' : 'var(--text-dim)'};">↑ ${formatBytes(uploaded)}</span>
                  <span style="min-width: 72px; text-align: right;">${rate > 0 ? `<span class="share-live-rate">${formatBytes(rate)}/s</span>` : '<span style="color: var(--text-dim);">-</span>'}</span>
                </div>
              </div>
            `;
          }).join('')}
        </div>
      </div>
    `;
  });
  container.innerHTML = html;
}

function renderSharesView() {
  updateSharesSortIcons();
  const sortSelect = document.getElementById('shares-sort-select');
  if (sortSelect) {
    const spec = `${sharesSortKey}:${sharesSortDir}`;
    if (Array.from(sortSelect.options).some(o => o.value === spec)) {
      sortSelect.value = spec;
    }
  }
  document.querySelectorAll('#shares-view-toggle .opt-mode-btn').forEach(btn => {
    btn.classList.toggle('active', btn.getAttribute('data-shares-view') === sharesViewMode);
  });

  const filtered = getFilteredAndSortedShares();
  const gridWrap = document.getElementById('shares-grid-wrap');
  const tableWrap = document.getElementById('shares-table-wrap');
  const foldersWrap = document.getElementById('shares-folders-wrap');

  if (sharesViewMode === 'folders') {
    if (gridWrap) gridWrap.style.display = 'none';
    if (tableWrap) tableWrap.style.display = 'none';
    if (foldersWrap) foldersWrap.style.display = 'block';
    renderSharesFolders(filtered);
  } else if (sharesViewMode === 'table') {
    if (gridWrap) gridWrap.style.display = 'none';
    if (tableWrap) tableWrap.style.display = 'block';
    if (foldersWrap) foldersWrap.style.display = 'none';
    renderSharesTableRows(filtered);
  } else {
    if (gridWrap) gridWrap.style.display = 'block';
    if (tableWrap) tableWrap.style.display = 'none';
    if (foldersWrap) foldersWrap.style.display = 'none';
    renderSharesGrid(filtered);
  }
}

window.setSharesFilter = function(filter) {
  sharesFilter = filter;
  document.querySelectorAll('#shares-filter-group .filter-btn').forEach(btn => {
    btn.classList.toggle('active', btn.getAttribute('data-shares-filter') === filter);
  });
  renderSharesView();
};

window.setSharesSearch = function(val) {
  sharesSearch = val || '';
  renderSharesView();
};

window.setSharesSortSelect = function(spec) {
  const [key, dir] = String(spec || 'name:asc').split(':');
  sharesSortKey = key || 'name';
  sharesSortDir = dir === 'desc' ? 'desc' : 'asc';
  renderSharesView();
};

window.sortSharesBy = function(key) {
  if (sharesSortKey === key) {
    sharesSortDir = sharesSortDir === 'asc' ? 'desc' : 'asc';
  } else {
    sharesSortKey = key;
    sharesSortDir = (key === 'name' || key === 'priority') ? 'asc' : 'desc';
  }
  renderSharesView();
};

window.setSharesViewMode = function(mode) {
  sharesViewMode = (mode === 'folders' || mode === 'table' || mode === 'grid') ? mode : 'grid';
  try {
    localStorage.setItem('pulsecore_shares_view_mode', sharesViewMode);
  } catch (err) {
    console.debug('localStorage no disponible para modo de vista:', err);
  }
  renderSharesView();
};

window.toggleShareFolder = function(encodedKey) {
  const key = decodeURIComponent(encodedKey);
  if (sharesOpenFolders.has(key)) {
    sharesOpenFolders.delete(key);
  } else {
    sharesOpenFolders.add(key);
  }
  renderSharesView();
};

window.copyShareEd2kLink = async function(hash, encodedName, size) {
  const name = decodeURIComponent(encodedName || '');
  const link = `ed2k://|file|${name}|${size}|${hash}|/`;
  try {
    await navigator.clipboard.writeText(link);
    showToast('Enlace eD2k copiado al portapapeles', 'success', '🔗');
  } catch (_) {
    showToast('No se pudo copiar al portapapeles', 'warning', '⚠️');
  }
};

async function refreshShares() {
  try {
    const res = await client.call('shares.list', {});
    sharesCache = res.sharedFiles || [];
    updateSharesKpisAndCounts(sharesCache, res.p2pRatio || null);
    renderSharesView();
    if (
      typeof mediaLibraryLoaded !== 'undefined' &&
      !mediaLibraryLoaded &&
      typeof loadMediaLibrary === 'function' &&
      !window.__sharesPreloadingMedia
    ) {
      window.__sharesPreloadingMedia = true;
      loadMediaLibrary()
        .then(() => {
          sharePosterCache.clear();
          renderSharesView();
        })
        .catch(() => {})
        .finally(() => {
          window.__sharesPreloadingMedia = false;
        });
    }
  } catch (e) {
    console.error('Error refreshing shares:', e);
    const tbody = document.getElementById('shares-list');
    if (tbody) {
      tbody.innerHTML = `<tr><td colspan="5" style="text-align:center; padding: 20px; color: #f85149;">Error al cargar compartidos: ${escapeHtml(e.message || String(e))}</td></tr>`;
    }
  }
}

async function rescanShares() {
  try {
    const res = await client.call('shares.rescan', {}, 60000);
    if ((res.added || 0) > 0 || (res.removed || 0) > 0) {
      showToast(`Compartidos actualizados: +${res.added || 0} añadidos, -${res.removed || 0} retirados`, 'success', '✅');
    }
  } catch (e) {
    showToast(`Error al reescanear compartidos: ${e.message || e}`, 'warning', '⚠️');
  }
  await refreshShares();
}

async function importNasShares() {
  let imported = 0;
  let enriched = 0;
  let scannedFiles = 0;
  try {
    const res = await client.call('shares.importKnownMet', {
      metPath: '~/.aMule/known.met',
      directory: '~/media',
      verify: false
    }, 60000);
    imported = res.imported || 0;
    enriched = res.enriched || 0;
    scannedFiles = res.scanned_files || 0;
  } catch (e) {
    console.warn('known.met import skipped/failed:', e);
  }
  try {
    const scanRes = await client.call('shares.rescan', {}, 60000);
    const added = scanRes.added || 0;
    showToast(
      `Almacenamiento sincronizado: ${imported} de known.met, ${added} nuevos desde biblioteca/descargas (${enriched} enriquecidos, ${scannedFiles} escaneados)`,
      'success',
      '✅'
    );
    await refreshShares();
  } catch (e) {
    showToast(`Error al sincronizar compartidos: ${e.message || e}`, 'error', '❌');
  }
}

