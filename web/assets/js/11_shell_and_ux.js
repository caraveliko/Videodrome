/* ==========================================================================
   Videodrome — Controlador del Shell Responsivo, Navegación y UX Usuario Final
   Regla de idioma: todos los comentarios están redactados en español de España.
   ========================================================================== */

(() => {
  'use strict';

  const UI_MODE_STORAGE_KEY = 'pulsecore_ui_mode';
  const USAGE_MODE_STORAGE_KEY = 'pulsecore_usage_mode';
  const SIDEBAR_COLLAPSED_KEY = 'pulsecore_sidebar_collapsed';

  /**
   * Indica si el perfil de uso activo es Descarga Directa.
   */
  window.isDirectUsageMode = function() {
    return document.documentElement.dataset.usageMode === 'direct';
  };

  /**
   * Lleva al usuario al buscador P2P integrado en Descargas (modo Descarga Directa).
   */
  window.focusDirectP2pSearch = function() {
    window.navigateShell('media-queue');
    setTimeout(() => {
      const inp = document.getElementById('direct-p2p-search-input');
      if (inp) {
        inp.focus();
        inp.select();
      }
    }, 60);
  };

  /**
   * Acción principal del botón «+ Añadir» adaptada al perfil de uso activo.
   */
  window.openPrimaryAddAction = function() {
    if (window.isDirectUsageMode()) {
      window.focusDirectP2pSearch();
      return;
    }
    if (typeof window.openMediaSearchModal === 'function') {
      window.openMediaSearchModal();
    }
  };

  /**
   * Genera el marcado SVG para cualquier icono duotono del sprite Videodrome.
   */
  window.pcIcon = function(id, cls = '', size = 16) {
    const safeCls = cls ? `pc-ico ${cls}` : 'pc-ico';
    return `<svg class="${safeCls}" width="${size}" height="${size}" aria-hidden="true"><use href="/assets/pulse-icons.svg?v=1#${id}"></use></svg>`;
  };

  const VIEW_META = {
    'media-library': {
      kicker: 'Colección personal',
      title: 'Filmoteca',
      sub: 'Películas, series y cartelera personal',
      emblem: 'emblem-cinema',
      icon: 'pc-cinema',
      motif: 'motif-cinema',
      accent: '#a855f7',
    },
    'media-queue': {
      kicker: 'Motor de transferencias',
      title: 'Descargas',
      sub: 'Cola activa eD2k y BitTorrent',
      emblem: 'emblem-downloads',
      icon: 'pc-downloads',
      motif: 'motif-downloads',
      accent: '#38bdf8',
    },
    'media-calendar': {
      kicker: 'Próximos lanzamientos',
      title: 'Calendario',
      sub: 'Estrenos y episodios programados',
      emblem: 'emblem-calendar',
      icon: 'pc-calendar',
      motif: 'motif-calendar',
      accent: '#f59e0b',
    },
    'tab-settings': {
      kicker: 'Configuración',
      title: 'Opciones',
      sub: 'Almacenamiento, calidad y preferencias',
      emblem: 'emblem-settings',
      icon: 'pc-settings',
      motif: 'motif-settings',
      accent: '#94a3b8',
    },
    'tab-servers': {
      kicker: 'Infraestructura P2P',
      title: 'Red P2P',
      sub: 'Servidores eD2k, Kademlia DHT y motor híbrido',
      emblem: 'emblem-network',
      icon: 'pc-network',
      motif: 'motif-network',
      accent: '#34d399',
    },
    'tab-kad': {
      kicker: 'Red descentralizada',
      title: 'Red P2P · Kademlia',
      sub: 'Nodos DHT y estado de cortafuegos',
      emblem: 'emblem-network',
      icon: 'pc-network',
      motif: 'motif-network',
      accent: '#34d399',
    },
    'tab-shares': {
      kicker: 'Carpetas publicadas',
      title: 'Compartidos',
      sub: 'Carpetas locales y ficheros publicados',
      emblem: 'emblem-shares',
      icon: 'pc-shares',
      motif: 'motif-shares',
      accent: '#38bdf8',
    },
    'tab-logs': {
      kicker: 'Diagnóstico en vivo',
      title: 'Registro del sistema',
      sub: 'Consola en vivo del daemon',
      emblem: 'emblem-logs',
      icon: 'pc-terminal',
      motif: 'motif-logs',
      accent: '#22d3ee',
    },
  };

  /**
   * Devuelve la clave lógica de navegación actual.
   */
  function getCurrentShellRoute() {
    const activePanel = document.querySelector('.view-panel.active');
    const panelId = activePanel ? activePanel.id : 'tab-media';
    if (panelId === 'tab-media') {
      const sub = typeof window.currentMediaSubView === 'string'
        ? window.currentMediaSubView
        : (document.getElementById('btn-subview-queue')?.classList.contains('active')
          ? 'queue'
          : (document.getElementById('btn-subview-calendar')?.classList.contains('active') ? 'calendar' : 'library'));
      return `media-${sub}`;
    }
    return panelId;
  }

  let lastSyncedRoute = '';

  /**
   * Construye el contador y subtítulo vivo del encabezado según la ruta y el estado actual.
   */
  function buildLiveTopbarMeta(route, fallbackSub) {
    if (route === 'media-library') {
      const countTxt = document.getElementById('count-media-all')?.textContent?.trim();
      if (countTxt && countTxt !== '0') {
        return { count: countTxt, sub: 'Películas y series en tu colección' };
      }
    } else if (route === 'media-queue') {
      const qCount = document.getElementById('subview-queue-count')?.textContent?.trim();
      const downTxt = document.getElementById('global-down')?.textContent?.trim();
      if (qCount && qCount !== '0') {
        const sub = downTxt && !downTxt.startsWith('0')
          ? `En cola · ↓ ${downTxt}`
          : 'Cola activa eD2k y BitTorrent';
        return { count: qCount, sub };
      }
    } else if (route === 'tab-servers' || route === 'tab-kad') {
      const ed2kTxt = document.getElementById('ed2k-status')?.textContent?.replace(/\s+/g, ' ').trim();
      const kadTxt = document.getElementById('kad-status')?.textContent?.replace(/\s+/g, ' ').trim();
      if (ed2kTxt && kadTxt) return { count: '', sub: `${ed2kTxt} · ${kadTxt}` };
    }
    return { count: '', sub: fallbackSub };
  }

  /**
   * Sincroniza el título superior y los estados activos de barra lateral y barra móvil.
   */
  function syncShellNavigationState() {
    const route = getCurrentShellRoute();
    const meta = VIEW_META[route] || VIEW_META['media-library'];

    const mediaSection = document.getElementById('tab-media');
    if (mediaSection && route.startsWith('media-')) {
      mediaSection.setAttribute('data-media-subview', route.replace('media-', ''));
    }

    const metaWrap = document.getElementById('topbar-view-meta');
    const titleEl = document.getElementById('topbar-view-title');
    const countEl = document.getElementById('topbar-view-count');
    const subEl = document.getElementById('topbar-view-sub');
    const liveMeta = buildLiveTopbarMeta(route, meta.sub);

    if (metaWrap && meta.accent) {
      metaWrap.style.setProperty('--section-accent', meta.accent);
    }
    const sidebarEl = document.getElementById('app-sidebar');
    if (sidebarEl) {
      // Dejar que --sidebar-accent herede --primary del tema activo en lugar de forzar el color de VIEW_META.
      sidebarEl.style.removeProperty('--sidebar-accent');
    }
    const emblemUseEl = document.getElementById('topbar-view-emblem-use');
    if (emblemUseEl && meta.icon) {
      emblemUseEl.setAttribute('href', `/assets/pulse-icons.svg?v=3#${meta.icon}`);
    }
    const motifWrapEl = document.getElementById('topbar-editorial-motif');
    const motifUseEl = document.getElementById('topbar-motif-use');
    if (motifUseEl) {
      motifUseEl.setAttribute('href', `/assets/topbar-motifs.svg?v=2#${meta.motif || 'motif-cinema'}`);
    }
    if (titleEl) titleEl.textContent = meta.title;
    if (countEl) countEl.textContent = liveMeta.count;
    if (subEl) subEl.textContent = liveMeta.sub;

    if (metaWrap && lastSyncedRoute && lastSyncedRoute !== route) {
      metaWrap.classList.remove('is-switching');
      void metaWrap.offsetWidth;
      metaWrap.classList.add('is-switching');
    }
    if (motifWrapEl && lastSyncedRoute && lastSyncedRoute !== route) {
      motifWrapEl.classList.remove('is-switching');
      void motifWrapEl.offsetWidth;
      motifWrapEl.classList.add('is-switching');
    }
    lastSyncedRoute = route;

    // La barra superior solo puede ocultarse automáticamente en Filmoteca; en el resto permanece estática
    if (route !== 'media-library') {
      document.querySelector('.app-topbar')?.classList.remove('topbar-hidden');
    }

    document.querySelectorAll('#app-sidebar .sidebar-nav-btn').forEach((btn) => {
      const shellTarget = btn.getAttribute('data-shell-nav');
      const tabTarget = btn.getAttribute('data-tab');
      let isActive = false;
      if (shellTarget) {
        isActive = shellTarget === route;
      } else if (tabTarget === 'tab-servers') {
        isActive = route === 'tab-servers' || route === 'tab-kad';
      } else if (tabTarget) {
        isActive = tabTarget === route;
      }
      btn.classList.toggle('active', isActive);
    });

    document.querySelectorAll('#mobile-bottom-nav .mobile-nav-btn[data-shell-nav]').forEach((btn) => {
      const target = btn.getAttribute('data-shell-nav');
      btn.classList.toggle('active', target === route);
    });
  }
  window.syncShellNavigationState = syncShellNavigationState;

  // Umbrales y enfriamiento para la ocultación automática de la barra superior en Filmoteca
  const TOPBAR_SHOW_TOP_PX = 16;
  const TOPBAR_HIDE_MIN_TOP_PX = 72;
  const TOPBAR_SCROLL_DELTA_PX = 8;
  const TOPBAR_MIN_SCROLLABLE_PX = 160;
  const TOPBAR_TOGGLE_COOLDOWN_MS = 320;

  let lastScrollTop = 0;
  let lastScrollEl = null;
  let lastTopbarToggleAt = 0;

  /**
   * Desplaza suavemente el contenedor activo hasta arriba del todo.
   */
  window.scrollContentToTop = function() {
    const target = (lastScrollEl && lastScrollEl.isConnected && lastScrollEl.scrollTop > 0)
      ? lastScrollEl
      : document.querySelector('.app-content');
    if (target) {
      target.scrollTo({ top: 0, behavior: 'smooth' });
    }
  };

  /**
   * Sincroniza el botón flotante de subir arriba y su anillo de progreso durante el scroll.
   */
  function syncScrollUi(scrollerEl) {
    const contentEl = document.querySelector('.app-content');
    const scrollBtn = document.getElementById('btn-scroll-top');
    const ringFg = document.getElementById('scroll-top-ring-fg');
    if (!contentEl) return;

    const activeScroller = (scrollerEl && scrollerEl.isConnected && scrollerEl.scrollHeight > scrollerEl.clientHeight + 2)
      ? scrollerEl
      : contentEl;
    const top = Math.max(0, activeScroller.scrollTop || 0);
    const maxScroll = Math.max(0, activeScroller.scrollHeight - activeScroller.clientHeight);
    if (lastScrollEl !== activeScroller) {
      lastScrollEl = activeScroller;
    }

    const topbarEl = document.querySelector('.app-topbar');
    if (topbarEl) {
      const isFilmoteca = getCurrentShellRoute() === 'media-library';
      if (!isFilmoteca) {
        topbarEl.classList.remove('topbar-hidden');
      } else {
        const hasOpenMenu = Boolean(
          document.querySelector('#topbar-add-split.open') ||
          document.querySelector('#notifications-popover.open')
        );
        const delta = top - lastScrollTop;
        const isHidden = topbarEl.classList.contains('topbar-hidden');
        const now = Date.now();
        if (top <= TOPBAR_SHOW_TOP_PX || hasOpenMenu) {
          if (isHidden) {
            topbarEl.classList.remove('topbar-hidden');
            lastTopbarToggleAt = now;
          }
        } else if (now - lastTopbarToggleAt >= TOPBAR_TOGGLE_COOLDOWN_MS) {
          if (!isHidden && top > TOPBAR_HIDE_MIN_TOP_PX && maxScroll >= TOPBAR_MIN_SCROLLABLE_PX && delta > TOPBAR_SCROLL_DELTA_PX) {
            topbarEl.classList.add('topbar-hidden');
            lastTopbarToggleAt = now;
          } else if (isHidden && delta < -TOPBAR_SCROLL_DELTA_PX) {
            topbarEl.classList.remove('topbar-hidden');
            lastTopbarToggleAt = now;
          }
        }
      }
    }
    lastScrollTop = top;

    if (scrollBtn) {
      scrollBtn.classList.toggle('visible', top > 260);
    }
    if (ringFg) {
      const safeMax = Math.max(1, maxScroll);
      const ratio = Math.min(1, Math.max(0, top / safeMax));
      const circ = 113.1;
      ringFg.style.strokeDashoffset = String((circ - circ * ratio).toFixed(2));
    }
  }

  /**
   * Navega de forma unificada hacia cualquier vista o subvista del shell.
   */
  window.navigateShell = function(target) {
    closeAllShellSheets();
    const contentEl = document.querySelector('.app-content');
    if (contentEl && contentEl.scrollTop > 0) {
      contentEl.scrollTop = 0;
    }
    if (lastScrollEl && lastScrollEl !== contentEl && lastScrollEl.isConnected && lastScrollEl.scrollTop > 0) {
      lastScrollEl.scrollTop = 0;
    }
    lastScrollTop = 0;
    lastScrollEl = contentEl;
    lastTopbarToggleAt = 0;
    document.querySelector('.app-topbar')?.classList.remove('topbar-hidden');
    syncScrollUi(contentEl);

    if (window.isDirectUsageMode() && (target === 'media-library' || target === 'media-calendar')) {
      target = 'media-queue';
    }

    /**
     * Ejecuta el cambio de vista usando View Transitions API cuando el navegador lo soporta
     * y no está activo el modo rendimiento ni la preferencia de movimiento reducido.
     */
    const runViewTransition = (applyChange) => {
      const reduced = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
      const perfMode = document.body && document.body.classList.contains('perf-mode');
      if (typeof document.startViewTransition === 'function' && !reduced && !perfMode) {
        document.startViewTransition(applyChange);
      } else {
        applyChange();
      }
    };

    if (target === 'media-library' || target === 'media-queue' || target === 'media-calendar') {
      const sub = target.replace('media-', '');
      runViewTransition(() => {
        document.querySelectorAll('.nav-btn').forEach((b) => b.classList.remove('active'));
        document.querySelectorAll('.view-panel').forEach((p) => p.classList.remove('active'));
        const mediaPanel = document.getElementById('tab-media');
        if (mediaPanel) mediaPanel.classList.add('active');
        const mediaBtn = document.querySelector('.nav-btn[data-tab="tab-media"]');
        if (mediaBtn) mediaBtn.classList.add('active');
        if (typeof window.switchMediaSubView === 'function') {
          window.switchMediaSubView(sub);
        }
        syncShellNavigationState();
      });
      return;
    }

    const navBtn = document.querySelector(`.nav-btn[data-tab="${target}"]`);
    if (navBtn) {
      runViewTransition(() => {
        navBtn.click();
        syncShellNavigationState();
      });
      return;
    }
    syncShellNavigationState();
  };

  /**
   * Cambia entre modo sencillo (usuario final) y modo avanzado (técnico).
   */
  window.setUiMode = function(mode, persist = true) {
    const normalized = mode === 'advanced' ? 'advanced' : 'simple';
    document.documentElement.dataset.uiMode = normalized;

    const sideToggle = document.getElementById('sidebar-advanced-toggle');
    if (sideToggle) sideToggle.checked = normalized === 'advanced';
    const mobToggle = document.getElementById('mobile-advanced-toggle');
    if (mobToggle) mobToggle.checked = normalized === 'advanced';

    if (typeof window.setOptionsViewMode === 'function') {
      window.setOptionsViewMode(normalized === 'advanced' ? 'advanced' : 'essential');
    }

    if (normalized === 'simple') {
      const route = getCurrentShellRoute();
      if (route === 'tab-servers' || route === 'tab-kad' || route === 'tab-shares' || route === 'tab-logs') {
        window.navigateShell(window.isDirectUsageMode() ? 'media-queue' : 'media-library');
      }
    }

    if (persist) {
      try {
        localStorage.setItem(UI_MODE_STORAGE_KEY, normalized);
      } catch (err) {
        console.debug('No se pudo guardar pulsecore_ui_mode en localStorage:', err);
      }
    }
  };

  /**
   * Alterna el colapso de la barra lateral en escritorio o su expansión temporal en ventana mediana.
   */
  window.toggleSidebarCollapsed = function() {
    if (window.innerWidth <= 1120 && window.innerWidth > 768) {
      document.body.classList.toggle('sidebar-expanded-overlay');
      syncLiveStatusIndicators();
      return;
    }
    const collapsed = document.body.classList.toggle('sidebar-collapsed');
    try {
      localStorage.setItem(SIDEBAR_COLLAPSED_KEY, collapsed ? '1' : '0');
    } catch (err) {
      console.debug('No se pudo guardar pulsecore_sidebar_collapsed:', err);
    }
    syncLiveStatusIndicators();
  };

  /**
   * Cambia la vista activa dentro del panel de telemetría ('network' o 'storage').
   */
  window.setTelemetrySheetView = function(view) {
    const sheet = document.getElementById('telemetry-sheet');
    if (!sheet) return;
    const mode = view === 'storage' ? 'storage' : 'network';
    sheet.dataset.telemetryView = mode;
    const titleEl = document.getElementById('telemetry-sheet-title');
    if (titleEl) {
      titleEl.textContent = mode === 'storage' ? 'Almacenamiento y Sistema' : 'Red y Tráfico P2P';
    }
    document.getElementById('btn-telemetry-view-network')?.classList.toggle('active', mode === 'network');
    document.getElementById('btn-telemetry-view-storage')?.classList.toggle('active', mode === 'storage');
  };

  /**
   * Abre o cierra el panel de telemetría bajo demanda.
   */
  window.toggleTelemetrySheet = function(forceState, section) {
    const sheet = document.getElementById('telemetry-sheet');
    const backdrop = document.getElementById('telemetry-sheet-backdrop');
    if (!sheet || !backdrop) return;
    const currentView = sheet.dataset.telemetryView || 'network';
    const isActive = sheet.classList.contains('active');
    if (typeof forceState !== 'boolean' && section && isActive && currentView !== section) {
      window.setTelemetrySheetView(section);
      return;
    }
    const willOpen = typeof forceState === 'boolean' ? forceState : !isActive;
    if (willOpen) {
      if (section) window.setTelemetrySheetView(section);
      closeAllShellSheets('telemetry');
    }
    sheet.classList.toggle('active', willOpen);
    backdrop.classList.toggle('active', willOpen);
  };

  /**
   * Abre o cierra el menú móvil «Más».
   */
  window.toggleMobileMoreSheet = function(forceState) {
    const sheet = document.getElementById('mobile-more-sheet');
    const backdrop = document.getElementById('mobile-more-backdrop');
    if (!sheet || !backdrop) return;
    const willOpen = typeof forceState === 'boolean' ? forceState : !sheet.classList.contains('active');
    if (willOpen) {
      closeAllShellSheets('more');
    }
    sheet.classList.toggle('active', willOpen);
    backdrop.classList.toggle('active', willOpen);
  };

  /**
   * Abre o cierra el selector rápido «+ Añadir».
   */
  window.openQuickAddSheet = function() {
    const sheet = document.getElementById('quick-add-sheet');
    const backdrop = document.getElementById('quick-add-sheet-backdrop');
    if (!sheet || !backdrop) return;
    closeAllShellSheets('quick-add');
    sheet.classList.add('active');
    backdrop.classList.add('active');
  };

  window.closeQuickAddSheet = function() {
    document.getElementById('quick-add-sheet')?.classList.remove('active');
    document.getElementById('quick-add-sheet-backdrop')?.classList.remove('active');
  };

  function closeAllShellSheets(except) {
    if (except !== 'system-ops' && typeof window.closeSystemOpsPopover === 'function') {
      window.closeSystemOpsPopover();
    }
    if (except !== 'telemetry') {
      document.getElementById('telemetry-sheet')?.classList.remove('active');
      document.getElementById('telemetry-sheet-backdrop')?.classList.remove('active');
    }
    if (except !== 'more') {
      document.getElementById('mobile-more-sheet')?.classList.remove('active');
      document.getElementById('mobile-more-backdrop')?.classList.remove('active');
    }
    if (except !== 'quick-add') {
      window.closeQuickAddSheet();
    }
    if (except !== 'dl-status') {
      const dd = document.getElementById('dl-status-dropdown');
      const trg = document.getElementById('dl-status-trigger');
      dd?.classList.remove('open');
      trg?.setAttribute('aria-expanded', 'false');
    }
    if (except !== 'topbar-add') {
      window.closeTopbarAddMenu();
    }
    if (except !== 'media-status') {
      document.getElementById('media-status-dropdown')?.classList.remove('open');
      document.getElementById('media-status-trigger')?.setAttribute('aria-expanded', 'false');
    }
    if (except !== 'srv-status') {
      document.getElementById('srv-status-dropdown')?.classList.remove('open');
      document.getElementById('srv-status-trigger')?.setAttribute('aria-expanded', 'false');
    }
    if (except !== 'srv-tools') {
      document.getElementById('srv-tools-dropdown')?.classList.remove('open');
      document.getElementById('btn-srv-tools-toggle')?.setAttribute('aria-expanded', 'false');
    }
  }

  const SRV_STATUS_META = {
    all: { label: 'Todos', color: 'var(--primary)' },
    ping: { label: 'Con ping', color: '#38bdf8' },
    enabled: { label: 'Habilitados', color: '#34d399' },
    disabled: { label: 'Deshabilitados', color: '#64748b' },
  };

  /**
   * Abre o cierra el selector único de estado en Servidores eD2k.
   */
  window.toggleSrvStatusDropdown = function(ev) {
    if (ev) ev.stopPropagation();
    const dd = document.getElementById('srv-status-dropdown');
    const trg = document.getElementById('srv-status-trigger');
    if (!dd) return;
    const willOpen = !dd.classList.contains('open');
    if (willOpen) closeAllShellSheets('srv-status');
    dd.classList.toggle('open', willOpen);
    if (trg) trg.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  };

  /**
   * Abre o cierra el menú de herramientas (engranaje) en Servidores eD2k.
   */
  window.toggleSrvToolsDropdown = function(ev) {
    if (ev) ev.stopPropagation();
    const dd = document.getElementById('srv-tools-dropdown');
    const btn = document.getElementById('btn-srv-tools-toggle');
    if (!dd) return;
    const willOpen = !dd.classList.contains('open');
    if (willOpen) closeAllShellSheets('srv-tools');
    dd.classList.toggle('open', willOpen);
    if (btn) btn.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  };

  function syncSrvStatusTrigger() {
    const activeBtn = document.querySelector('#servers-filter-pills .filter-btn.active');
    if (!activeBtn) return;
    const key = activeBtn.getAttribute('data-sfilter') || 'all';
    const meta = SRV_STATUS_META[key] || SRV_STATUS_META.all;
    const labelEl = document.getElementById('srv-status-label');
    const dotEl = document.getElementById('srv-status-dot');
    const countEl = document.getElementById('srv-status-count');

    if (labelEl) labelEl.textContent = meta.label;
    if (dotEl) dotEl.style.background = meta.color;
    if (countEl) {
      const span = activeBtn.querySelector('span[id^="cnt-srv-"]');
      const raw = span ? span.textContent.replace(/[()]/g, '').trim() : '0';
      countEl.textContent = raw || '0';
    }
  }

  const MEDIA_STATUS_META = {
    all: { label: 'Todos', color: 'var(--primary)' },
    completed: { label: 'En biblioteca', color: '#34d399' },
    downloading: { label: 'Descargando', color: '#38bdf8' },
    wanted: { label: 'Buscadas', color: '#fbbf24' },
    unreleased: { label: 'Por estrenar', color: '#a78bfa' },
  };

  /**
   * Abre o cierra el desplegable único de estado en Filmoteca.
   */
  window.toggleMediaStatusDropdown = function(ev) {
    if (ev) ev.stopPropagation();
    const dd = document.getElementById('media-status-dropdown');
    const trg = document.getElementById('media-status-trigger');
    if (!dd) return;
    const willOpen = !dd.classList.contains('open');
    if (willOpen) closeAllShellSheets('media-status');
    dd.classList.toggle('open', willOpen);
    if (trg) trg.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  };

  /**
   * Sincroniza la etiqueta, color y contador del selector único de estado en Filmoteca.
   */
  function syncMediaStatusTrigger() {
    const activeBtn = document.querySelector('#media-status-filters .filter-btn.active');
    if (!activeBtn) return;
    const key = activeBtn.getAttribute('data-mstatus') || 'all';
    const meta = MEDIA_STATUS_META[key] || MEDIA_STATUS_META.all;
    const labelEl = document.getElementById('media-status-label');
    const dotEl = document.getElementById('media-status-dot');
    const countEl = document.getElementById('media-status-count');

    if (labelEl) labelEl.textContent = meta.label;
    if (dotEl) dotEl.style.background = meta.color;
    if (countEl) {
      if (key === 'all') {
        const totalEl = document.getElementById('count-media-all');
        countEl.textContent = (totalEl ? totalEl.textContent.trim() : '0') || '0';
      } else {
        const span = activeBtn.querySelector('span[id^="count-media-"]');
        const raw = span ? span.textContent.replace(/[()]/g, '').trim() : '0';
        countEl.textContent = raw || '0';
      }
    }
  }

  /**
   * Abre o cierra el menú desplegable del botón principal «+ Añadir».
   */
  window.toggleTopbarAddMenu = function(ev) {
    if (ev) ev.stopPropagation();
    const wrap = document.getElementById('topbar-add-split');
    const btn = document.getElementById('btn-topbar-add-menu');
    if (!wrap) return;
    const willOpen = !wrap.classList.contains('open');
    if (willOpen) closeAllShellSheets('topbar-add');
    wrap.classList.toggle('open', willOpen);
    if (btn) btn.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  };

  window.closeTopbarAddMenu = function() {
    document.getElementById('topbar-add-split')?.classList.remove('open');
    document.getElementById('btn-topbar-add-menu')?.setAttribute('aria-expanded', 'false');
  };

  const DL_STATUS_META = {
    all: { label: 'Todas', color: 'var(--primary)' },
    downloading: { label: 'Descargando', color: '#38bdf8' },
    queued: { label: 'En cola', color: '#94a3b8' },
    completing: { label: 'Finalizando', color: '#fbbf24' },
    completed: { label: 'Completadas', color: '#34d399' },
    paused: { label: 'En pausa', color: '#64748b' },
  };

  /**
   * Abre o cierra el desplegable único de filtros de estado en Descargas.
   */
  window.toggleDownloadStatusDropdown = function(ev) {
    if (ev) ev.stopPropagation();
    const dd = document.getElementById('dl-status-dropdown');
    const trg = document.getElementById('dl-status-trigger');
    if (!dd) return;
    const willOpen = !dd.classList.contains('open');
    dd.classList.toggle('open', willOpen);
    if (trg) trg.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
  };

  /**
   * Sincroniza la etiqueta, color y contador del selector único de estado en Descargas.
   */
  function syncDownloadStatusTrigger() {
    const activeBtn = document.querySelector('#filter-status-group .filter-btn.active');
    if (!activeBtn) return;
    const key = activeBtn.getAttribute('data-filter') || 'all';
    const meta = DL_STATUS_META[key] || DL_STATUS_META.all;
    const labelEl = document.getElementById('dl-status-label');
    const dotEl = document.getElementById('dl-status-dot');
    const countEl = document.getElementById('dl-status-count');

    if (labelEl) labelEl.textContent = meta.label;
    if (dotEl) dotEl.style.background = meta.color;
    if (countEl) {
      const span = activeBtn.querySelector('span[id^="cnt-"]');
      const raw = span ? span.textContent.replace(/[()]/g, '').trim() : '0';
      countEl.textContent = raw || '0';
    }
  }

  function formatCompactRailSpeed(valStr) {
    const raw = String(valStr || '').trim();
    const m = raw.match(/^([\d.,]+)\s*([kmgt]?b)(?:\/s)?$/i);
    if (!m) return raw.replace(/\/s$/i, '');
    const num = parseFloat(m[1].replace(',', '.'));
    if (!Number.isFinite(num) || num <= 0) return '0';
    const unit = m[2].toUpperCase();
    if (unit === 'B') return `${Math.round(num)}B`;
    const letter = unit.charAt(0);
    if (num < 10) return `${num.toFixed(1).replace(/\.0$/, '')}${letter}`;
    return `${Math.round(num)}${letter}`;
  }

  /**
   * Indica si la barra lateral se está mostrando actualmente como rail estrecho de iconos.
   */
  function isSidebarInRailMode() {
    if (window.innerWidth <= 768) return false;
    if (window.innerWidth <= 1120) {
      return !document.body.classList.contains('sidebar-expanded-overlay');
    }
    return document.body.classList.contains('sidebar-collapsed') &&
      !document.body.classList.contains('sidebar-expanded-overlay');
  }

  /**
   * Comprueba si una cadena de velocidad formateada tiene tráfico real distinto de cero.
   */
  function hasNonZeroSpeed(raw) {
    const num = parseFloat(String(raw || '0').replace(',', '.'));
    return Number.isFinite(num) && num > 0.05;
  }

  /**
   * Sincroniza la píldora superior de estado y los contadores de descargas activas.
   */
  function syncLiveStatusIndicators() {
    const wsDot = document.getElementById('ws-indicator');
    const smartDot = document.getElementById('smart-status-dot');
    const smartText = document.getElementById('smart-status-text');
    const smartRailLabel = document.getElementById('smart-status-rail-label');
    const lowIdBanner = document.getElementById('lowid-warning-banner');
    const lowIdVisible = lowIdBanner && getComputedStyle(lowIdBanner).display !== 'none';
    let isOnline = false;

    if (smartDot && wsDot) {
      isOnline = wsDot.classList.contains('online');
      const isWarning = wsDot.classList.contains('warning') || lowIdVisible;
      const dotClass = 'smart-status-dot ' + (isOnline ? (isWarning ? 'warning' : 'online') : 'offline');
      smartDot.className = dotClass;
      const mobileDot = document.getElementById('mobile-status-dot');
      if (mobileDot) mobileDot.className = dotClass;
      if (smartText) {
        smartText.textContent = isOnline ? (lowIdVisible ? 'LowID' : 'En línea') : 'Sin conexión';
      }
    }

    const downVal = document.getElementById('global-down')?.textContent || '0.0 kB/s';
    const upVal = document.getElementById('global-up')?.textContent || '0.0 kB/s';
    const isRail = isSidebarInRailMode();
    const smartDown = document.getElementById('smart-status-down');
    const smartUp = document.getElementById('smart-status-up');
    if (smartDown) smartDown.textContent = isRail ? `↓ ${formatCompactRailSpeed(downVal)}` : `↓ ${downVal}`;
    if (smartUp) smartUp.textContent = isRail ? `↑ ${formatCompactRailSpeed(upVal)}` : `↑ ${upVal}`;

    if (smartRailLabel) {
      smartRailLabel.classList.remove('is-down', 'is-up', 'is-warn');
      if (hasNonZeroSpeed(downVal)) {
        smartRailLabel.textContent = `↓${formatCompactRailSpeed(downVal)}`;
        smartRailLabel.classList.add('is-down');
      } else if (hasNonZeroSpeed(upVal)) {
        smartRailLabel.textContent = `↑${formatCompactRailSpeed(upVal)}`;
        smartRailLabel.classList.add('is-up');
      } else if (!isOnline) {
        smartRailLabel.textContent = 'OFF';
        smartRailLabel.classList.add('is-warn');
      } else if (lowIdVisible) {
        smartRailLabel.textContent = 'LOW';
        smartRailLabel.classList.add('is-warn');
      } else {
        smartRailLabel.textContent = 'P2P';
      }
    }

    const statusSummary = isOnline ? (lowIdVisible ? 'En línea (LowID)' : 'En línea') : 'Sin conexión';
    const smartPill = document.getElementById('smart-status-pill');
    if (smartPill) {
      const tip = `Red P2P: ${statusSummary} · ↓ ${downVal} · ↑ ${upVal}`;
      smartPill.title = tip;
      smartPill.dataset.tooltip = tip;
    }

    const collapseBtn = document.getElementById('btn-collapse-sidebar');
    if (collapseBtn) {
      collapseBtn.dataset.tooltip = isRail ? 'Expandir barra lateral' : 'Contraer barra lateral';
    }

    const activeBadge = document.getElementById('nav-media-active-badge');
    const mobileBadge = document.getElementById('mobile-dl-badge');
    if (activeBadge && mobileBadge) {
      const countText = activeBadge.textContent || '0';
      const hasActive = activeBadge.style.display !== 'none' && countText !== '0';
      mobileBadge.textContent = countText;
      mobileBadge.style.display = hasActive ? 'inline-flex' : 'none';
    }
  }

  /**
   * Instala tooltips flotantes instantáneos a la derecha para la barra lateral en modo rail.
   */
  function initSidebarRailTooltips() {
    const sidebar = document.getElementById('app-sidebar');
    if (!sidebar || document.getElementById('sidebar-rail-tooltip')) return;

    const tipEl = document.createElement('div');
    tipEl.id = 'sidebar-rail-tooltip';
    tipEl.className = 'sidebar-rail-tooltip';
    tipEl.setAttribute('role', 'tooltip');
    tipEl.setAttribute('aria-hidden', 'true');
    document.body.appendChild(tipEl);

    let activeTrigger = null;

    const restoreTitle = (el) => {
      if (!el) return;
      const stashed = el.getAttribute('data-stashed-title');
      if (stashed !== null) {
        el.setAttribute('title', stashed);
        el.removeAttribute('data-stashed-title');
      }
    };

    const hideTip = () => {
      if (activeTrigger) {
        restoreTitle(activeTrigger);
        activeTrigger = null;
      }
      tipEl.classList.remove('is-visible');
      tipEl.setAttribute('aria-hidden', 'true');
    };

    const showTip = (trigger) => {
      if (!isSidebarInRailMode()) {
        hideTip();
        return;
      }
      const rawText = trigger.getAttribute('data-tooltip');
      if (!rawText || !rawText.trim()) {
        hideTip();
        return;
      }
      if (activeTrigger && activeTrigger !== trigger) {
        restoreTitle(activeTrigger);
      }
      activeTrigger = trigger;

      if (trigger.hasAttribute('title')) {
        trigger.setAttribute('data-stashed-title', trigger.getAttribute('title') || '');
        trigger.removeAttribute('title');
      }

      const itemAccent = trigger.style?.getPropertyValue('--item-accent')?.trim()
        || sidebar.style?.getPropertyValue('--sidebar-accent')?.trim()
        || '';
      if (itemAccent) {
        tipEl.style.setProperty('--tip-accent', itemAccent);
      } else {
        tipEl.style.removeProperty('--tip-accent');
      }

      tipEl.textContent = rawText.trim();
      tipEl.classList.add('is-visible');
      tipEl.setAttribute('aria-hidden', 'false');

      const rect = trigger.getBoundingClientRect();
      const sidebarRect = sidebar.getBoundingClientRect();
      const tipHeight = tipEl.offsetHeight || 30;
      const left = Math.round(Math.max(rect.right, sidebarRect.right) + 10);
      const centeredTop = rect.top + (rect.height - tipHeight) / 2;
      const clampedTop = Math.round(Math.min(window.innerHeight - tipHeight - 8, Math.max(8, centeredTop)));
      tipEl.style.left = `${left}px`;
      tipEl.style.top = `${clampedTop}px`;
    };

    sidebar.addEventListener('pointerover', (ev) => {
      if (ev.pointerType === 'touch') return;
      const trigger = ev.target.closest('[data-tooltip]');
      if (!trigger || !sidebar.contains(trigger)) {
        hideTip();
        return;
      }
      if (trigger !== activeTrigger) {
        showTip(trigger);
      }
    });

    sidebar.addEventListener('pointerleave', hideTip);
    sidebar.addEventListener('pointerdown', hideTip);
    sidebar.addEventListener('scroll', hideTip, { passive: true });
    sidebar.addEventListener('focusin', (ev) => {
      const trigger = ev.target.closest?.('[data-tooltip]');
      if (trigger && sidebar.contains(trigger)) showTip(trigger);
    });
    sidebar.addEventListener('focusout', hideTip);
    window.addEventListener('resize', hideTip, { passive: true });
  }

  function installNavigationHooks() {
    if (typeof window.switchMediaSubView === 'function' && !window.switchMediaSubView.__shellWrapped) {
      const originalSwitch = window.switchMediaSubView;
      const wrapped = function(view) {
        const res = originalSwitch.apply(this, arguments);
        syncShellNavigationState();
        return res;
      };
      wrapped.__shellWrapped = true;
      window.switchMediaSubView = wrapped;
    }

    document.querySelectorAll('.nav-btn').forEach((btn) => {
      btn.addEventListener('click', () => {
        setTimeout(syncShellNavigationState, 0);
      });
    });
  }

  function initShell() {
    let savedMode = 'simple';
    try {
      const stored = localStorage.getItem(UI_MODE_STORAGE_KEY);
      if (stored === 'advanced' || stored === 'simple') savedMode = stored;
      const storedUsage = localStorage.getItem(USAGE_MODE_STORAGE_KEY);
      if (storedUsage) {
        document.documentElement.dataset.usageMode = storedUsage;
      }
      if (localStorage.getItem(SIDEBAR_COLLAPSED_KEY) === '1') {
        document.body.classList.add('sidebar-collapsed');
      }
    } catch (err) {
      console.debug('No se pudo leer configuración de shell en localStorage:', err);
    }

    window.setUiMode(savedMode, false);
    installNavigationHooks();
    initSidebarRailTooltips();
    if (window.isDirectUsageMode()) {
      const route = getCurrentShellRoute();
      if (route === 'media-library' || route === 'media-calendar') {
        window.navigateShell('media-queue');
      }
    }
    syncShellNavigationState();
    syncLiveStatusIndicators();

    // Observar cambios de estado y velocidad en tiempo real sin sondeos costosos
    const observeTargets = ['ws-indicator', 'global-down', 'global-up', 'nav-media-active-badge', 'lowid-warning-banner'];
    const observer = new MutationObserver(() => {
      syncLiveStatusIndicators();
    });
    observeTargets.forEach((id) => {
      const el = document.getElementById(id);
      if (el) {
        observer.observe(el, {
          childList: true,
          characterData: true,
          subtree: true,
          attributes: true,
          attributeFilter: ['class', 'style'],
        });
      }
    });

    const appContentEl = document.querySelector('.app-content');
    if (appContentEl) {
      let scrollRaf = 0;
      let pendingTarget = appContentEl;
      appContentEl.addEventListener('scroll', (ev) => {
        const t = ev.target;
        if (t && t.nodeType === 1 && !t.closest('.modal, .context-menu, .popover')) {
          pendingTarget = t;
        }
        if (scrollRaf) return;
        scrollRaf = requestAnimationFrame(() => {
          scrollRaf = 0;
          syncScrollUi(pendingTarget);
        });
      }, { passive: true, capture: true });
      syncScrollUi(appContentEl);
    }

    document.addEventListener('keydown', (ev) => {
      if (ev.key === 'Escape') {
        closeAllShellSheets();
        if (typeof window.closeUsageModeModal === 'function') {
          window.closeUsageModeModal();
        }
        if (document.body.classList.contains('sidebar-expanded-overlay')) {
          document.body.classList.remove('sidebar-expanded-overlay');
          syncLiveStatusIndicators();
        }
      }
    });

    const statusGroup = document.getElementById('filter-status-group');
    if (statusGroup) {
      statusGroup.addEventListener('click', (ev) => {
        if (ev.target.closest('.filter-btn')) {
          setTimeout(() => {
            syncDownloadStatusTrigger();
            closeAllShellSheets('none');
          }, 0);
        }
      });
      const statusObs = new MutationObserver(() => syncDownloadStatusTrigger());
      statusObs.observe(statusGroup, { childList: true, characterData: true, subtree: true, attributes: true });
      syncDownloadStatusTrigger();
    }

    document.addEventListener('click', (ev) => {
      if (
        document.body.classList.contains('sidebar-expanded-overlay') &&
        !ev.target.closest('#app-sidebar') &&
        !ev.target.closest('#telemetry-sheet')
      ) {
        document.body.classList.remove('sidebar-expanded-overlay');
        syncLiveStatusIndicators();
      }
      if (!ev.target.closest('#dl-status-dropdown')) {
        document.getElementById('dl-status-dropdown')?.classList.remove('open');
        document.getElementById('dl-status-trigger')?.setAttribute('aria-expanded', 'false');
      }
      if (!ev.target.closest('#topbar-add-split')) {
        window.closeTopbarAddMenu();
      }
      if (!ev.target.closest('#media-status-dropdown')) {
        document.getElementById('media-status-dropdown')?.classList.remove('open');
        document.getElementById('media-status-trigger')?.setAttribute('aria-expanded', 'false');
      }
      if (!ev.target.closest('#srv-status-dropdown')) {
        document.getElementById('srv-status-dropdown')?.classList.remove('open');
        document.getElementById('srv-status-trigger')?.setAttribute('aria-expanded', 'false');
      }
      if (!ev.target.closest('#srv-tools-dropdown')) {
        document.getElementById('srv-tools-dropdown')?.classList.remove('open');
        document.getElementById('btn-srv-tools-toggle')?.setAttribute('aria-expanded', 'false');
      }
    });

    const srvStatusGroup = document.getElementById('servers-filter-pills');
    if (srvStatusGroup) {
      srvStatusGroup.addEventListener('click', (ev) => {
        if (ev.target.closest('.filter-btn')) {
          setTimeout(() => {
            syncSrvStatusTrigger();
            document.getElementById('srv-status-dropdown')?.classList.remove('open');
            document.getElementById('srv-status-trigger')?.setAttribute('aria-expanded', 'false');
          }, 0);
        }
      });
      const srvObs = new MutationObserver(() => syncSrvStatusTrigger());
      srvObs.observe(srvStatusGroup, { childList: true, characterData: true, subtree: true, attributes: true });
      syncSrvStatusTrigger();
    }

    document.getElementById('srv-tools-menu')?.addEventListener('click', () => {
      document.getElementById('srv-tools-dropdown')?.classList.remove('open');
      document.getElementById('btn-srv-tools-toggle')?.setAttribute('aria-expanded', 'false');
    });

    const mediaStatusGroup = document.getElementById('media-status-filters');
    if (mediaStatusGroup) {
      mediaStatusGroup.addEventListener('click', (ev) => {
        if (ev.target.closest('.filter-btn')) {
          setTimeout(() => {
            syncMediaStatusTrigger();
            document.getElementById('media-status-dropdown')?.classList.remove('open');
            document.getElementById('media-status-trigger')?.setAttribute('aria-expanded', 'false');
          }, 0);
        }
      });
      const mediaObs = new MutationObserver(() => syncMediaStatusTrigger());
      mediaObs.observe(mediaStatusGroup, { childList: true, characterData: true, subtree: true, attributes: true });
      const totalMediaCountEl = document.getElementById('count-media-all');
      if (totalMediaCountEl) {
        mediaObs.observe(totalMediaCountEl, { childList: true, characterData: true, subtree: true });
      }
      syncMediaStatusTrigger();
    }

    // Bloqueo inteligente del menú contextual nativo del navegador fuera de campos de texto
    document.addEventListener('contextmenu', (ev) => {
      if (ev.shiftKey) return;
      const target = ev.target;
      if (target && target.closest && target.closest('input, textarea, [contenteditable="true"]')) {
        return;
      }
      const sel = window.getSelection ? window.getSelection().toString().trim() : '';
      if (sel.length > 0) return;

      ev.preventDefault();
      if (!target || !target.closest || !target.closest('#downloads-list tr[data-id]')) {
        if (typeof window.closeRowContextMenu === 'function') {
          window.closeRowContextMenu();
        }
      }
    });

    // Pulsación larga (long-press) táctil en Descargas para abrir el menú de acciones en móvil
    const downloadsListEl = document.getElementById('downloads-list');
    if (downloadsListEl) {
      let lpTimer = null;
      let lpStartX = 0;
      let lpStartY = 0;
      let lpTriggered = false;

      const cancelLongPress = () => {
        if (lpTimer) {
          clearTimeout(lpTimer);
          lpTimer = null;
        }
      };

      downloadsListEl.addEventListener('touchstart', (ev) => {
        if (ev.touches.length !== 1) {
          cancelLongPress();
          return;
        }
        const row = ev.target.closest('tr[data-id]');
        if (!row || ev.target.closest('input, button, a')) return;
        const id = row.getAttribute('data-id');
        if (!id) return;

        lpStartX = ev.touches[0].clientX;
        lpStartY = ev.touches[0].clientY;
        lpTriggered = false;
        cancelLongPress();
        lpTimer = setTimeout(() => {
          lpTimer = null;
          lpTriggered = true;
          try {
            if (navigator.vibrate) navigator.vibrate(15);
          } catch (err) {
            console.debug('Vibración no disponible:', err);
          }
          if (typeof window.handleRowContextMenu === 'function') {
            window.handleRowContextMenu(null, id);
          }
        }, 450);
      }, { passive: true });

      downloadsListEl.addEventListener('touchmove', (ev) => {
        if (!lpTimer || ev.touches.length !== 1) return;
        const dx = Math.abs(ev.touches[0].clientX - lpStartX);
        const dy = Math.abs(ev.touches[0].clientY - lpStartY);
        if (dx > 10 || dy > 10) cancelLongPress();
      }, { passive: true });

      downloadsListEl.addEventListener('touchend', cancelLongPress, { passive: true });
      downloadsListEl.addEventListener('touchcancel', cancelLongPress, { passive: true });
      downloadsListEl.addEventListener('click', (ev) => {
        if (lpTriggered) {
          ev.preventDefault();
          ev.stopPropagation();
          lpTriggered = false;
        }
      }, true);
    }

    const sidebarEl = document.getElementById('app-sidebar');
    if (sidebarEl) {
      sidebarEl.addEventListener('click', (ev) => {
        const activeBtn = ev.target && ev.target.closest('.sidebar-nav-btn.active');
        if (activeBtn && typeof window.scrollContentToTop === 'function') {
          window.scrollContentToTop();
        }
      }, true);
    }

    const topbarTitleEl = document.getElementById('topbar-view-meta') || document.getElementById('topbar-view-title');
    if (topbarTitleEl) {
      topbarTitleEl.style.cursor = 'pointer';
      topbarTitleEl.title = 'Subir arriba del todo';
      topbarTitleEl.addEventListener('click', () => {
        if (typeof window.scrollContentToTop === 'function') {
          window.scrollContentToTop();
        }
      });
    }

  }

  /**
   * Abre el selector de Perfil de Uso Dinámico (mantiene compatibilidad con llamadas previas).
   */
  window.toggleUsageModeBanner = function toggleUsageModeBanner() {
    if (typeof window.openUsageModeModal === 'function') {
      window.openUsageModeModal();
    }
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', initShell);
  } else {
    initShell();
  }
})();
