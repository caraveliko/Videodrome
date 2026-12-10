// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

/**
 * Control rápido de operaciones del sistema (`system.*`) desde la barra superior.
 */
(function () {
  let boostPollTimer = null;

  function isDaemonConnected() {
    return typeof client !== 'undefined' && client.ws && client.ws.readyState === WebSocket.OPEN;
  }

  function setBoostIndicator(active, remainingSeconds) {
    const dot = document.getElementById('system-boost-dot');
    const statusEl = document.getElementById('system-boost-status');
    const cancelBtn = document.getElementById('btn-boost-cancel');
    if (dot) dot.style.display = active ? 'inline-block' : 'none';
    if (cancelBtn) cancelBtn.style.display = active ? 'inline-flex' : 'none';
    if (statusEl) {
      if (active && remainingSeconds > 0) {
        const mins = Math.max(1, Math.ceil(remainingSeconds / 60));
        statusEl.textContent = `Activo (${mins}m restantes)`;
        statusEl.style.color = '#fbbf24';
      } else {
        statusEl.textContent = 'Sin límite temporal';
        statusEl.style.color = 'var(--text-muted)';
      }
    }
  }

  async function refreshBoostStatus() {
    if (!isDaemonConnected()) return;
    try {
      const res = await client.call('system.bandwidthBoost', {});
      setBoostIndicator(!!res.active, Number(res.remainingSeconds || 0));
    } catch (err) {
      console.debug('Error al consultar estado de ancho de banda libre:', err);
    }
  }

  window.toggleSystemOpsPopover = function (ev) {
    if (ev) ev.stopPropagation();
    const pop = document.getElementById('system-ops-popover');
    const btn = document.getElementById('btn-system-ops');
    if (!pop || !btn) return;
    const willOpen = !pop.classList.contains('open');
    if (willOpen && typeof window.closeAllShellSheets === 'function') {
      window.closeAllShellSheets('system-ops');
    }
    pop.classList.toggle('open', willOpen);
    btn.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
    if (willOpen) {
      refreshBoostStatus();
    }
  };

  window.closeSystemOpsPopover = function () {
    document.getElementById('system-ops-popover')?.classList.remove('open');
    document.getElementById('btn-system-ops')?.setAttribute('aria-expanded', 'false');
  };

  function setOpButtonBusy(btn, busy) {
    if (!btn) return;
    btn.disabled = !!busy;
    btn.classList.toggle('is-busy', !!busy);
  }

  window.runSystemOp = async function (method, btnEl) {
    if (!isDaemonConnected()) {
      if (typeof showToast === 'function') showToast('Sin conexión con el daemon', 'warning');
      return;
    }
    setOpButtonBusy(btnEl, true);
    try {
      const res = await client.call(method, {});
      if (method === 'system.flushSourcesAndReask') {
        const count = res.resetSources ?? 0;
        showToast(`Fuentes re-sondeadas (${count} enfriamientos limpiados)`, 'success', '⚡');
      } else if (method === 'system.reconnectP2p') {
        showToast('Red P2P reconectada (Servidor + Kad + UPnP)', 'success', '🌐');
      } else if (method === 'system.optimizeDb') {
        const purged = res.purgedSources ?? 0;
        const beforeMb = ((res.dbSizeBeforeBytes || 0) / 1048576).toFixed(1);
        const afterMb = ((res.dbSizeAfterBytes || 0) / 1048576).toFixed(1);
        showToast(`BD optimizada: ${purged} fuentes purgadas (${beforeMb} → ${afterMb} MB)`, 'success', '🗜️');
      } else if (method === 'system.runMediaMaintenance') {
        const org = res.organizedCount ?? 0;
        const subs = res.subtitlesDownloaded ?? 0;
        showToast(`Filmoteca sincronizada (${org} organizados, ${subs} subtítulos)`, 'success', '🎬');
      } else if (method === 'system.selfCheck') {
        renderSelfCheckResults(res.checks || []);
      }
    } catch (err) {
      console.debug('Error ejecutando operación del sistema:', method, err);
      if (typeof showToast === 'function') {
        showToast(`Error: ${err?.message || 'Operación fallida'}`, 'error');
      }
    } finally {
      setOpButtonBusy(btnEl, false);
    }
  };

  function renderSelfCheckResults(checks) {
    const box = document.getElementById('system-self-check-results');
    if (!box) return;
    if (!Array.isArray(checks) || checks.length === 0) {
      box.style.display = 'none';
      return;
    }
    box.style.display = 'flex';
    box.innerHTML = checks.map((c) => {
      const st = c.status === 'ok' ? 'is-ok' : (c.status === 'warn' ? 'is-warn' : 'is-err');
      const icon = c.status === 'ok' ? '●' : (c.status === 'warn' ? '▲' : '✕');
      return `
        <div class="system-check-row ${st}">
          <span class="system-check-dot">${icon}</span>
          <span class="system-check-name">${escapeHtml(c.name || '')}</span>
          <span class="system-check-detail">${escapeHtml(c.detail || '')}</span>
        </div>
      `;
    }).join('');
  }

  window.setSystemBandwidthBoost = async function (minutes) {
    if (!isDaemonConnected()) return;
    try {
      const res = await client.call('system.bandwidthBoost', { minutes });
      setBoostIndicator(!!res.active, Number(res.remainingSeconds || 0));
      if (minutes > 0) {
        showToast(`Ancho de banda libre activado durante ${minutes} min`, 'info', '🌊');
      } else {
        showToast('Límites de velocidad normales restaurados', 'success', '✓');
      }
      if (boostPollTimer) clearInterval(boostPollTimer);
      if (res.active) {
        boostPollTimer = setInterval(refreshBoostStatus, 30000);
      }
    } catch (err) {
      console.debug('Error al cambiar ancho de banda libre:', err);
      showToast(`Error: ${err?.message || 'No se pudo aplicar'}`, 'error');
    }
  };

  window.exportDiagnosticBundle = async function (btnEl) {
    if (!isDaemonConnected()) return;
    setOpButtonBusy(btnEl, true);
    try {
      const bundle = await client.call('system.diagnosticBundle', {});
      const blob = new Blob([JSON.stringify(bundle, null, 2)], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
      a.href = url;
      a.download = `videodrome-diag-${stamp}.json`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
      showToast('Paquete de diagnóstico descargado', 'success', '📦');
    } catch (err) {
      console.debug('Error al exportar diagnóstico:', err);
      showToast(`Error al exportar: ${err?.message || 'Fallo'}`, 'error');
    } finally {
      setOpButtonBusy(btnEl, false);
    }
  };

  window.confirmRestartDaemon = async function (btnEl) {
    if (!isDaemonConnected()) return;
    if (!window.confirm('¿Reiniciar mule-daemon ahora? La interfaz se recargará automáticamente en unos segundos.')) {
      return;
    }
    setOpButtonBusy(btnEl, true);
    try {
      await client.call('system.restartDaemon', {});
      window.closeSystemOpsPopover();
      showToast('Reiniciando daemon… recargando interfaz al volver', 'info', '🔄');
      const started = Date.now();
      const poll = setInterval(async () => {
        if (Date.now() - started > 45000) {
          clearInterval(poll);
          return;
        }
        try {
          const r = await fetch('/health', { cache: 'no-store' });
          if (r.ok) {
            clearInterval(poll);
            window.location.reload();
          }
        } catch (e) {
          console.debug('Esperando reinicio de /health:', e);
        }
      }, 1500);
    } catch (err) {
      console.debug('Error al reiniciar daemon:', err);
      showToast(`Error al reiniciar: ${err?.message || 'Fallo'}`, 'error');
      setOpButtonBusy(btnEl, false);
    }
  };

  document.addEventListener('click', (ev) => {
    const pop = document.getElementById('system-ops-popover');
    if (pop && pop.classList.contains('open') && !ev.target.closest('#system-ops-container')) {
      window.closeSystemOpsPopover();
    }
  });
})();
