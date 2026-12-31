(() => {
  let state = {
    app_version: "",
    platform: {
      os: "desktop",
      os_label: "Desktop",
      engine_label: "Native Engine",
      supports_live: true,
      supports_startup: true,
      supports_fullscreen_pause: true,
      supports_battery_pause: true,
      supports_eco_fps: true,
    },
    wallpapers: [],
    active_wallpaper_id: null,
    per_monitor: {},
    monitors: [],
    settings: {
      fit_mode: "fill",
      theme: "dark",
      muted: true,
      volume: 0.4,
      pause_on_fullscreen: true,
      pause_on_battery: true,
      eco_mode: false,
      launch_on_startup: false,
      start_minimized: true,
      apply_to_all: true,
      clock: {
        enabled: false,
        style: "quartz",
        use_24h: true,
        show_seconds: true,
        leading_zero: true,
        blink_colon: true,
        colon_mode: "pulse",
        smooth_sweep: true,
        backing_plate: false,
        size: 1.0,
        pos_x: 0.5,
        pos_y: 0.5,
        opacity: 0.92,
        glow: 0.25,
        thickness: 1.0,
        spacing: 1.0,
        slant: 0.0,
        ghost: 0.0,
        color: "white",
        font_family: "Segoe UI Variable Display",
        font_weight: 300,
      },
    },
    pause_reason: "none",
    has_live: false,
    last_error: null,
    updater: {
      install_mode: "windows_portable",
      install_mode_label: "Desktop Build",
      config: { auto_check: "daily", last_checked_at: 0, skipped_version: null, channel: "stable" },
      state: { status: "idle" },
    },
  };

  let filter = "all";
  let query = "";
  let selectedMonitor = "all";
  let activeView = "library";
  let lastGridKey = "";
  let lastMonitorStructKey = "";
  let gridAnimatedOnce = false;
  let lastGlowThumb = "";
  let volRafPending = false;
  let pendingVol = 0.4;
  let settingsCloseTimer = null;
  let obHideTimer = null;

  function updateAdaptiveGlow(url) {
    const shell = $("studio-shell");
    if (!shell || !url || url === lastGlowThumb) return;
    lastGlowThumb = url;
    const probe = new Image();
    probe.onload = () => {
      try {
        const c = document.createElement("canvas");
        c.width = 8;
        c.height = 8;
        const ctx = c.getContext("2d");
        if (!ctx) return;
        ctx.drawImage(probe, 0, 0, 8, 8);
        const data = ctx.getImageData(0, 0, 8, 8).data;
        let r = 0, g = 0, b = 0, n = 0;
        for (let i = 0; i < data.length; i += 4) {
          const lum = data[i] * 0.299 + data[i + 1] * 0.587 + data[i + 2] * 0.114;
          if (lum > 18 && lum < 245) {
            r += data[i];
            g += data[i + 1];
            b += data[i + 2];
            n++;
          }
        }
        if (n > 0) {
          shell.style.setProperty("--glow-r", String(Math.round(r / n)));
          shell.style.setProperty("--glow-g", String(Math.round(g / n)));
          shell.style.setProperty("--glow-b", String(Math.round(b / n)));
        }
      } catch (_) {}
    };
    probe.src = url;
  }

  const $ = (id) => document.getElementById(id);

  const SVG_NS = "http://www.w3.org/2000/svg";
  let toastTimer = null;

  function showToast(message) {
    const el = $("bloom-toast");
    if (!el || !message) return;
    if (toastTimer) clearTimeout(toastTimer);
    el.textContent = message;
    el.classList.remove("hidden");
    requestAnimationFrame(() => el.classList.add("show"));
    toastTimer = setTimeout(() => {
      toastTimer = null;
      el.classList.remove("show");
      setTimeout(() => { if (!toastTimer) el.classList.add("hidden"); }, 220);
    }, 2000);
  }

  function createSvgIcon(kind, size = 14) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("width", String(size));
    svg.setAttribute("height", String(size));
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    const addPath = (d, filled = false, sw = 2) => {
      const p = document.createElementNS(SVG_NS, "path");
      p.setAttribute("d", d);
      if (filled) {
        p.setAttribute("fill", "currentColor");
      } else {
        p.setAttribute("fill", "none");
        p.setAttribute("stroke", "currentColor");
        p.setAttribute("stroke-width", String(sw));
        p.setAttribute("stroke-linecap", "round");
        p.setAttribute("stroke-linejoin", "round");
      }
      svg.appendChild(p);
    };
    const addRect = (x, y, w, h, rx, sw = 1.6) => {
      const r = document.createElementNS(SVG_NS, "rect");
      r.setAttribute("x", String(x));
      r.setAttribute("y", String(y));
      r.setAttribute("width", String(w));
      r.setAttribute("height", String(h));
      r.setAttribute("rx", String(rx));
      r.setAttribute("fill", "none");
      r.setAttribute("stroke", "currentColor");
      r.setAttribute("stroke-width", String(sw));
      svg.appendChild(r);
    };
    switch (kind) {
      case "sparkle":
        addPath("M12 2.5 14.3 9.2 21 11.5l-6.7 2.3L12 20.5l-2.3-6.7L3 11.5l6.7-2.3L12 2.5Z", true);
        break;
      case "play":
        addPath("M7 5.2v13.6a1 1 0 0 0 1.52.85l10.8-6.8a1 1 0 0 0 0-1.7L8.52 4.35A1 1 0 0 0 7 5.2Z", true);
        break;
      case "close":
        addPath("M18 6 6 18M6 6l12 12", false, 2.3);
        break;
      case "pin":
        addPath("M12 21s-6.5-5.6-6.5-10.5a6.5 6.5 0 1 1 13 0C18.5 15.4 12 21 12 21Z", false, 1.9);
        addPath("M12 12.5a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z", false, 1.9);
        break;
      case "alert":
        addPath("M12 9v4M12 17h.01M10.3 3.9 2.4 18a2 2 0 0 0 1.7 3h15.8a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z", false, 1.8);
        break;
      case "monitor":
        addRect(2.5, 4.5, 19, 12.5, 2.5, 1.5);
        addPath("M8.5 20.5h7M12 17v3.5", false, 1.5);
        break;
      default:
        addRect(3, 5, 18, 14, 3, 1.5);
        addPath("m21 15-5-5L5 19", false, 1.5);
        break;
    }
    return svg;
  }

  function post(type, payload = {}) {
    window.ipc.postMessage(JSON.stringify({ type, ...payload }));
  }

  function thumbUrl(item) {
    if (!item || !item.thumb_name) return null;
    if (
      item.thumb_name.includes("/") ||
      item.thumb_name.includes("\\") ||
      item.thumb_name.includes("..")
    ) {
      return null;
    }
    const prefix = item.builtin && !item.shader ? "/vault-thumb" : "/thumb";
    return `${prefix}/${encodeURIComponent(item.thumb_name)}`;
  }

  function getActiveForSelection() {
    if (state.settings.apply_to_all || selectedMonitor === "all") {
      return state.wallpapers.find((w) => w.id === state.active_wallpaper_id) || null;
    }
    const id = state.per_monitor[selectedMonitor] || state.active_wallpaper_id;
    return state.wallpapers.find((w) => w.id === id) || null;
  }

  function missingCount() {
    return state.wallpapers.filter((w) => w.missing).length;
  }

  function isSettingsOpen() {
    const m = $("settings-modal");
    return !m.classList.contains("hidden") && !m.classList.contains("closing");
  }

  function closeSettingsModal() {
    const m = $("settings-modal");
    if (m.classList.contains("hidden")) return;
    if (settingsCloseTimer) clearTimeout(settingsCloseTimer);
    m.classList.remove("open");
    m.classList.add("closing");
    settingsCloseTimer = setTimeout(() => {
      settingsCloseTimer = null;
      m.classList.add("hidden");
      m.classList.remove("closing");
    }, 160);
  }

  function openSettingsModal() {
    const m = $("settings-modal");
    if (settingsCloseTimer) {
      clearTimeout(settingsCloseTimer);
      settingsCloseTimer = null;
    }
    m.classList.remove("hidden", "closing");
    // Flush layout synchronously so CSS entrance plays AND clicks work immediately without waiting on rAF.
    void m.offsetWidth;
    m.classList.add("open");
  }

  function isEditableTarget(el) {
    if (!el) return false;
    if (el.isContentEditable) return true;
    const tag = el.tagName;
    if (tag === "TEXTAREA") return true;
    if (tag === "INPUT") {
      const t = (el.type || "").toLowerCase();
      return !["checkbox", "radio", "range", "button", "submit"].includes(t);
    }
    return false;
  }

  function isInteractiveTarget(el) {
    if (!el) return false;
    if (isEditableTarget(el)) return true;
    const tag = el.tagName;
    return (
      tag === "BUTTON" ||
      tag === "SELECT" ||
      tag === "INPUT" ||
      tag === "A" ||
      !!el.closest("button, select, label")
    );
  }

  function renderStatus() {
    const pill = $("status-pill");
    const dot = $("status-dot");
    pill.className = "status-pill";
    if (dot) dot.className = "status-dot";
    pill.title = state.last_error || "";

    if (state.has_live) {
      if (state.pause_reason === "none") {
        pill.textContent = "Live · Playing";
        pill.classList.add("live");
        if (dot) dot.classList.add("live");
      } else {
        const labelMap = {
          manual: "Paused",
          fullscreen: "Paused · Fullscreen",
          battery: "Paused · Battery",
          session_locked: "Paused · Locked",
          suspended: "Paused · Sleep",
        };
        pill.textContent = labelMap[state.pause_reason] || "Paused";
        pill.classList.add("paused");
      }
      return;
    }

    if (state.last_error) {
      pill.textContent = "Attention Needed";
      pill.classList.add("paused");
    } else if (state.active_wallpaper_id) {
      pill.textContent = "Static · 0% GPU";
    } else {
      pill.textContent = "Idle";
    }
  }

  function renderFeedbackBanners() {
    const missing = missingCount();
    const banner = $("error-banner");
    const msgEl = $("error-message");
    const rescanInBanner = $("error-rescan-btn");
    const strip = $("missing-strip");
    const stripText = $("missing-strip-text");

    if (state.last_error) {
      msgEl.textContent = state.last_error;
      banner.classList.remove("hidden");
      rescanInBanner.classList.toggle("hidden", missing === 0);
      strip.classList.add("hidden");
    } else {
      banner.classList.add("hidden");
      rescanInBanner.classList.add("hidden");
      if (missing > 0) {
        stripText.textContent =
          missing === 1
            ? "1 wallpaper file is missing or on a disconnected drive."
            : `${missing} wallpaper files are missing or on disconnected drives.`;
        strip.classList.remove("hidden");
      } else {
        strip.classList.add("hidden");
      }
    }
  }

  function renderPlatform() {
    const p = state.platform || {};
    const os = p.os || "desktop";
    const osLabel = p.os_label || "Desktop";
    const engineLabel = p.engine_label || "Native Engine";
    const version = state.app_version ? `v${state.app_version}` : "";

    $("empty-headline").textContent = `Motion & Stillness for ${osLabel}`;
    $("empty-engine-tag").textContent =
      os === "windows" ? "Direct3D 11" : os === "linux" ? "X11 / wlroots" : "Native Desktop";
    $("empty-power-tag").textContent = p.supports_live ? "Auto-Pause" : "Static Wallpapers";
    $("search-input").placeholder = os === "macos" ? "Search (⌘F)" : "Search (Ctrl+F)";

    const startupTitle = $("startup-title");
    const startupDesc = $("startup-desc");
    if (os === "windows") {
      startupTitle.textContent = "Launch on Windows startup";
      startupDesc.textContent = "Starts Bloom Live Wallpaper Studio minimized in the system tray";
    } else if (os === "linux") {
      startupTitle.textContent = "Launch on desktop login";
      startupDesc.textContent = "Launches Bloom Live Wallpaper Studio automatically on desktop login (XDG autostart)";
    } else {
      startupTitle.textContent = "Launch on login";
      startupDesc.textContent = `Startup registration is not enabled automatically on ${osLabel}`;
    }

    const setSupported = (rowId, inputId, supported, descId, descText) => {
      const row = $(rowId);
      const input = $(inputId);
      row.classList.toggle("disabled", !supported);
      input.disabled = !supported;
      if (descId && descText) {
        $(descId).textContent = descText;
      }
    };

    setSupported("setting-row-startup", "opt-startup", !!p.supports_startup, null, null);
    setSupported(
      "setting-row-fullscreen",
      "opt-fullscreen",
      !!p.supports_fullscreen_pause,
      "fullscreen-desc",
      p.supports_fullscreen_pause
        ? "Pauses video playback when a game or fullscreen app is active"
        : `Fullscreen auto-pause is not supported on ${osLabel}`
    );
    setSupported(
      "setting-row-battery",
      "opt-battery",
      !!p.supports_battery_pause,
      "battery-desc",
      p.supports_battery_pause
        ? "Saves battery when unplugged or in Energy Saver"
        : `Battery status monitoring is not supported on ${osLabel}`
    );
    setSupported(
      "setting-row-eco",
      "opt-eco",
      !!p.supports_eco_fps,
      "eco-desc",
      p.supports_eco_fps
        ? "Halves desktop composition wakeups for ultra-low CPU & battery use"
        : `30 FPS eco pacing applies to the Windows D3D11 engine (${osLabel} uses native backend)`
    );
    setSupported(
      "setting-row-all-monitors",
      "opt-all-monitors",
      !!p.supports_per_monitor,
      "all-monitors-desc",
      p.supports_per_monitor
        ? "Turn off to assign wallpapers per monitor"
        : `Per-display assignment requires Windows (${osLabel} applies across displays)`
    );
    setSupported(
      "setting-row-start-min",
      "opt-start-min",
      !!p.supports_tray,
      "start-min-desc",
      p.supports_tray
        ? "Keep this window closed on launch"
        : `System tray background mode is only available on Windows (${osLabel} opens Studio on launch)`
    );

    const liveControlsHidden = p.supports_live === false;
    $("clear-btn").classList.toggle("hidden", liveControlsHidden);
    $("play-pause-btn").classList.toggle("hidden", liveControlsHidden);
    $("mute-btn").classList.toggle("hidden", liveControlsHidden);
    $("volume-slider").classList.toggle("hidden", liveControlsHidden);

    const trayHint = p.supports_tray
      ? "Closing this window releases UI memory while your wallpaper keeps running in the system tray."
      : "Your desktop wallpaper persists after closing this window.";
    const verLabel = version ? `Bloom Live Wallpaper Studio ${version}` : "Bloom Live Wallpaper Studio";
    $("setting-about").textContent = `${verLabel} · ${engineLabel} on ${osLabel}. ${trayHint}`;

    const ecoBtn = $("eco-pill-btn");
    const ecoLabel = $("eco-pill-label");
    if (ecoBtn) {
      ecoBtn.classList.toggle("hidden", !p.supports_eco_fps);
      ecoBtn.classList.toggle("active", !!state.settings.eco_mode);
      ecoBtn.setAttribute("aria-pressed", state.settings.eco_mode ? "true" : "false");
      if (ecoLabel) ecoLabel.textContent = state.settings.eco_mode ? "Eco 30" : "Eco";
    }
  }

  function renderMonitors() {
    const sel = $("monitor-select");
    const prev = selectedMonitor;
    sel.replaceChildren();

    if (state.settings.apply_to_all || !state.platform.supports_per_monitor) {
      const opt = document.createElement("option");
      opt.value = "all";
      opt.textContent = `All Displays (${state.monitors.length || 1})`;
      sel.appendChild(opt);
      selectedMonitor = "all";
    } else {
      state.monitors.forEach((m, idx) => {
        const opt = document.createElement("option");
        opt.value = m.id;
        opt.textContent = `Display ${idx + 1} (${m.width}×${m.height})${m.is_primary ? " · Primary" : ""}`;
        sel.appendChild(opt);
      });
      if (state.monitors.some((m) => m.id === prev)) {
        selectedMonitor = prev;
      } else if (state.monitors.length > 0) {
        selectedMonitor = state.monitors[0].id;
      }
      sel.value = selectedMonitor;
    }

    renderMonitorStrip();
  }

  function renderMonitorStrip() {
    const strip = $("monitor-strip");
    const countBadge = $("nav-screen-count");
    const syncBtn = $("sync-all-btn");
    const hint = $("desk-hint");
    const monitors = state.monitors || [];

    if (countBadge) {
      countBadge.textContent = String(monitors.length || 1);
    }

    if (syncBtn) {
      syncBtn.classList.toggle("hidden", monitors.length < 2 || !state.platform.supports_per_monitor);
      syncBtn.classList.toggle("active", !!state.settings.apply_to_all);
      syncBtn.textContent = state.settings.apply_to_all ? "Sync All: On" : "Sync All";
    }

    if (!strip) return;
    if (monitors.length === 0) {
      lastMonitorStructKey = "";
      strip.classList.add("hidden");
      strip.replaceChildren();
      return;
    }

    if (hint) {
      if (state.settings.apply_to_all || monitors.length === 1) {
        hint.textContent =
          monitors.length > 1
            ? state.has_live
              ? "Synced · 1 Shared Decoder"
              : "Synced · All displays"
            : "Click any wallpaper below to apply";
      } else {
        const idx = monitors.findIndex((m) => m.id === selectedMonitor);
        hint.textContent =
          idx >= 0
            ? `Targeting Display ${idx + 1} · Drag any wallpaper onto a card`
            : "Click or drop onto a display card";
      }
    }

    // Structural key only changes when display topology changes; active/status updates happen in place.
    const monStructKey = monitors
      .map((m) => `${m.id}:${m.width}x${m.height}:${m.is_primary ? 1 : 0}`)
      .join("|");

    strip.classList.remove("hidden");

    if (monStructKey !== lastMonitorStructKey || strip.childElementCount !== monitors.length) {
      lastMonitorStructKey = monStructKey;
      strip.replaceChildren();

      monitors.forEach((m, idx) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "bento-display-card";
        btn.dataset.monitorId = m.id;
        btn.title = `Target Display ${idx + 1} (${m.width}×${m.height})`;

        const thumb = document.createElement("div");
        thumb.className = "display-thumb";
        btn.appendChild(thumb);

        const meta = document.createElement("div");
        meta.className = "display-meta";

        const title = document.createElement("div");
        title.className = "display-title";
        title.textContent = `Display ${idx + 1}${m.is_primary ? " · Primary" : ""}`;
        meta.appendChild(title);

        const res = document.createElement("div");
        res.className = "display-res";
        meta.appendChild(res);

        const wpName = document.createElement("div");
        wpName.className = "display-wp";
        meta.appendChild(wpName);

        btn.appendChild(meta);

        btn.onclick = () => {
          if (!state.platform.supports_per_monitor || monitors.length < 2) return;
          selectedMonitor = m.id;
          if (state.settings.apply_to_all) {
            state.settings.apply_to_all = false;
            renderMonitors();
            renderGrid();
            renderDock();
            renderSettings();
            post("update_settings", { apply_to_all: false });
          } else {
            syncMonitorStripState();
            syncGridActiveState();
            renderDock();
          }
        };

        // Drag-and-drop wallpaper card straight onto a display card
        btn.ondragover = (e) => {
          if (e.dataTransfer && Array.from(e.dataTransfer.types).includes("application/x-bloom-wp")) {
            e.preventDefault();
            btn.classList.add("drag-target");
          }
        };
        btn.ondragleave = () => {
          btn.classList.remove("drag-target");
        };
        btn.ondrop = (e) => {
          const wpId = e.dataTransfer ? e.dataTransfer.getData("application/x-bloom-wp") : "";
          btn.classList.remove("drag-target");
          if (!wpId) return;
          e.preventDefault();
          e.stopPropagation();
          selectedMonitor = m.id;
          const usePerMon = monitors.length > 1 && state.platform.supports_per_monitor;
          if (state.settings.apply_to_all && usePerMon) {
            state.settings.apply_to_all = false;
            post("update_settings", { apply_to_all: false });
          }
          optimisticApply(wpId, usePerMon ? m.id : null);
        };

        strip.appendChild(btn);
      });
    }

    syncMonitorStripState();
  }

  function syncMonitorStripState() {
    const strip = $("monitor-strip");
    if (!strip) return;
    const monitors = state.monitors || [];
    const hint = $("desk-hint");
    if (hint && monitors.length > 0) {
      if (state.settings.apply_to_all || monitors.length === 1) {
        hint.textContent =
          monitors.length > 1
            ? state.has_live
              ? "Synced · Shared Decoder"
              : "Synced · All displays"
            : "Ready";
      } else {
        const idx = monitors.findIndex((m) => m.id === selectedMonitor);
        hint.textContent =
          idx >= 0
            ? `Display ${idx + 1} · Drag to assign`
            : "Drag onto a display";
      }
    }

    monitors.forEach((m) => {
      const btn = Array.from(strip.children).find((el) => el.dataset.monitorId === m.id);
      if (!btn) return;
      const assignedId = state.settings.apply_to_all
        ? state.active_wallpaper_id
        : state.per_monitor[m.id] || state.active_wallpaper_id;
      const wp = state.wallpapers.find((w) => w.id === assignedId) || null;
      const isSelected =
        state.settings.apply_to_all || selectedMonitor === m.id || monitors.length === 1;
      btn.classList.toggle("active", isSelected);

      const thumb = btn.querySelector(".display-thumb");
      const tUrl = thumbUrl(wp);
      if (thumb) {
        const prevSrc = thumb.dataset.src || "";
        const nextSrc = tUrl || "";
        const phKind = wp ? (wp.kind === "video" || wp.kind === "scene" ? "play" : "image") : "monitor";
        if (prevSrc !== nextSrc || (!tUrl && thumb.dataset.ph !== phKind)) {
          thumb.dataset.src = nextSrc;
          thumb.dataset.ph = tUrl ? "" : phKind;
          thumb.replaceChildren();
          if (tUrl) {
            const img = document.createElement("img");
            img.src = tUrl;
            img.alt = wp ? wp.name : "";
            thumb.appendChild(img);
          } else {
            thumb.appendChild(createSvgIcon(phKind, 18));
          }
        }
      }

      const res = btn.querySelector(".display-res");
      if (res) {
        const monPaused =
          Array.isArray(state.paused_monitors) && state.paused_monitors.includes(m.id);
        const statusTag = wp
          ? wp.kind === "video" || wp.kind === "shader" || wp.kind === "package" || wp.kind === "scene"
            ? monPaused
              ? "Paused (Fullscreen)"
              : state.pause_reason === "none"
              ? wp.kind === "shader"
                ? "Shader · Live"
                : wp.kind === "package"
                ? "Package · Native"
                : wp.kind === "scene"
                ? "HTML · Live"
                : "Live"
              : "Paused"
            : "Static"
          : "Empty";
        res.textContent = `${m.width}×${m.height} · ${statusTag}`;
      }

      const wpName = btn.querySelector(".display-wp");
      if (wpName) {
        wpName.textContent = wp ? wp.name : "Click a wallpaper to assign";
      }
    });
  }

  function optimisticApply(id, monitorId) {
    const wp = state.wallpapers.find((w) => w.id === id);
    if (!wp || wp.missing) {
      post("apply", { id, monitor_id: monitorId });
      return;
    }
    const useGlobal =
      state.settings.apply_to_all || !state.platform.supports_per_monitor || !monitorId;
    if (useGlobal) {
      state.active_wallpaper_id = id;
    } else {
      state.per_monitor = { ...state.per_monitor, [monitorId]: id };
    }
    if ((wp.kind === "video" || wp.kind === "shader" || wp.kind === "package" || wp.kind === "scene") && state.platform.supports_live !== false) {
      state.has_live = true;
      state.pause_reason = "none";
    }
    syncGridActiveState();
    syncMonitorStripState();
    renderDock();
    renderStatus();
    post("apply", { id, monitor_id: monitorId });
  }

  function syncGridActiveState() {
    const grid = $("grid");
    if (!grid) return;
    const activeItem = getActiveForSelection();
    const activeId = activeItem ? activeItem.id : null;
    grid.querySelectorAll(".card").forEach((card) => {
      const isActive = activeId !== null && card.dataset.id === activeId;
      card.classList.toggle("active", isActive);
      const footer = card.querySelector(".card-footer");
      if (!footer) return;
      const existingDot = footer.querySelector(".active-dot");
      if (isActive && !existingDot) {
        const dot = document.createElement("div");
        dot.className = "active-dot";
        footer.appendChild(dot);
      } else if (!isActive && existingDot) {
        existingDot.remove();
      }
    });
  }

  function renderGrid() {
    const grid = $("grid");
    const empty = $("empty-state");
    const activeItem = getActiveForSelection();

    const showCosmic = state.settings.show_cosmic !== false;
    const htmlEnabled = !!state.settings.enable_html_pages;
    if (!htmlEnabled && filter === "scene") {
      filter = "all";
      document.querySelectorAll(".filter-btn").forEach((b) => {
        b.classList.toggle("active", b.dataset.filter === "all");
      });
    }
    const filterHtmlBtn = $("filter-html-btn");
    if (filterHtmlBtn) filterHtmlBtn.classList.toggle("hidden", !htmlEnabled);
    const addHtmlBtn = $("add-scene-btn");
    if (addHtmlBtn) addHtmlBtn.classList.toggle("hidden", !htmlEnabled);
    const visibleAll = state.wallpapers.filter(
      (item) => (showCosmic || !item.builtin || item.shader) && (htmlEnabled || item.kind !== "scene")
    );
    const items = visibleAll.filter((item) => {
      if (filter !== "all" && item.kind !== filter) return false;
      if (query && !item.name.toLowerCase().includes(query)) return false;
      return true;
    });

    const bentoScroll = document.querySelector(".bento-scroll");
    if (visibleAll.length === 0) {
      lastGridKey = "";
      grid.replaceChildren();
      empty.classList.remove("hidden");
      if (bentoScroll) bentoScroll.classList.add("is-empty");
      return;
    }

    if (bentoScroll) bentoScroll.classList.remove("is-empty");
    empty.classList.add("hidden");

    // activeItem.id is intentionally excluded so switching wallpapers never tears down the DOM or reloads images.
    const gridKey = [
      filter,
      query,
      showCosmic ? "c1" : "c0",
      state.platform.supports_live === false ? "0" : "1",
      ...items.map((i) => `${i.id}:${i.thumb_name || ""}:${i.missing ? 1 : 0}:${i.kind}`),
    ].join("|");

    if (gridKey === lastGridKey && grid.childElementCount === items.length) {
      syncGridActiveState();
      return;
    }
    const shouldReveal = !gridAnimatedOnce && items.length > 0;
    lastGridKey = gridKey;
    grid.replaceChildren();

    items.forEach((item, idx) => {
      const isActive = activeItem && activeItem.id === item.id;
      const card = document.createElement("div");
      card.dataset.id = item.id;
      card.className = `card${shouldReveal ? " reveal" : ""}${isActive ? " active" : ""}${item.missing ? " missing" : ""}${item.builtin ? " builtin" : ""}`;
      if (shouldReveal) {
        card.style.animationDelay = `${Math.min(idx * 22, 160)}ms`;
      }
      card.tabIndex = 0;
      card.draggable = !item.missing;
      card.ondragstart = (e) => {
        if (item.missing || !e.dataTransfer) return;
        e.dataTransfer.setData("application/x-bloom-wp", item.id);
        e.dataTransfer.effectAllowed = "copy";
      };

      const applyCard = () => {
        optimisticApply(item.id, state.settings.apply_to_all ? null : selectedMonitor);
      };

      card.onclick = applyCard;
      card.onkeydown = (e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          applyCard();
        }
      };

      const wrap = document.createElement("div");
      wrap.className = "thumb-wrap";

      const url = thumbUrl(item);
      if (url) {
        const img = document.createElement("img");
        img.src = url;
        img.loading = "lazy";
        img.alt = item.name;
        wrap.appendChild(img);
      } else {
        const fb = document.createElement("div");
        fb.className = "thumb-fallback";
        const fbKind = item.missing
          ? "alert"
          : item.kind === "video" || item.kind === "shader" || item.kind === "scene"
          ? "play"
          : "image";
        fb.appendChild(createSvgIcon(fbKind, 22));
        wrap.appendChild(fb);
      }

      const unsupportedLive =
        (item.kind === "video" || item.kind === "shader" || item.kind === "package" || item.kind === "scene") &&
        state.platform.supports_live === false;
      const badge = document.createElement("span");
      if (item.missing) {
        badge.className = "kind-badge missing";
        badge.appendChild(createSvgIcon("alert", 10));
        badge.appendChild(document.createTextNode("Missing"));
      } else if (unsupportedLive) {
        badge.className = "kind-badge missing";
        badge.textContent = "Unsupported";
      } else if (item.shader) {
        badge.className = "kind-badge shader-badge";
        badge.appendChild(createSvgIcon("sparkle", 10));
        badge.appendChild(document.createTextNode("Shader"));
      } else if (item.kind === "package") {
        badge.className = "kind-badge pkg-badge";
        badge.appendChild(createSvgIcon("sparkle", 10));
        badge.appendChild(document.createTextNode("Pkg"));
      } else if (item.kind === "scene") {
        badge.className = "kind-badge scene-badge";
        badge.appendChild(createSvgIcon("sparkle", 10));
        badge.appendChild(document.createTextNode("HTML"));
      } else if (item.builtin) {
        badge.className = "kind-badge builtin-badge";
        badge.appendChild(createSvgIcon("sparkle", 10));
        badge.appendChild(document.createTextNode("Cosmic"));
      } else {
        badge.className = `kind-badge ${item.kind}`;
        badge.textContent = item.kind === "video" ? "Live" : "Static";
      }
      wrap.appendChild(badge);

      if (item.missing) {
        const locateBtn = document.createElement("button");
        locateBtn.className = "locate-btn";
        locateBtn.title = "Locate moved or replacement source file";
        locateBtn.appendChild(createSvgIcon("pin", 11));
        locateBtn.appendChild(document.createTextNode("Locate"));
        locateBtn.onclick = (e) => {
          e.stopPropagation();
          post("relocate", { id: item.id });
        };
        wrap.appendChild(locateBtn);
      }

      if (!item.builtin) {
        const rm = document.createElement("button");
        rm.className = "remove-btn";
        rm.title = "Remove from library";
        rm.setAttribute("aria-label", `Remove ${item.name}`);
        rm.appendChild(createSvgIcon("close", 12));
        rm.onclick = (e) => {
          e.stopPropagation();
          post("remove", { id: item.id });
          showToast(`Removed ${item.name}`);
        };
        wrap.appendChild(rm);
      }

      const footer = document.createElement("div");
      footer.className = "card-footer";

      const titleGroup = document.createElement("div");
      titleGroup.className = "card-title-group";

      const title = document.createElement("div");
      title.className = "card-title";
      title.textContent = item.name;
      titleGroup.appendChild(title);

      if (item.missing) {
        const sub = document.createElement("div");
        sub.className = "card-subtitle";
        sub.textContent = "File missing — Locate or reconnect drive";
        titleGroup.appendChild(sub);
      }

      footer.appendChild(titleGroup);

      if (isActive) {
        const dot = document.createElement("div");
        dot.className = "active-dot";
        footer.appendChild(dot);
      }

      card.appendChild(wrap);
      card.appendChild(footer);
      grid.appendChild(card);
    });
    if (shouldReveal) gridAnimatedOnce = true;
  }

  function renderResourcePill() {
    const pill = $("resource-pill");
    if (!pill) return;
    const r = state.resources;
    let resLabel = r && r.resolution_label ? r.resolution_label : "";
    const activeWp = getActiveForSelection();
    if (!state.settings.apply_to_all && selectedMonitor !== "all") {
      const selMon = (state.monitors || []).find((m) => m.id === selectedMonitor);
      if (selMon) {
        resLabel = `${selMon.width}×${selMon.height}`;
        if (state.settings.eco_mode && activeWp && activeWp.kind === "package" && selMon.width > 1920) {
          resLabel += " (Eco 1080p)";
        }
      }
    }
    if (!resLabel) {
      pill.classList.add("hidden");
      return;
    }
    const parts = [resLabel];
    if (typeof r.vram_mb === "number" && r.vram_mb > 0.1) {
      parts.push(`${r.vram_mb.toFixed(1)} MB VRAM`);
    }
    if (typeof r.ram_mb === "number" && r.ram_mb > 0.1) {
      parts.push(`${Math.round(r.ram_mb)} MB RAM`);
    }
    parts.push(r.browser_procs > 0 ? `${r.browser_procs} WebView2` : "0 browser");
    pill.textContent = parts.join(" · ");
    pill.classList.remove("hidden");
  }

  function renderDock() {
    const active = getActiveForSelection();
    renderResourcePill();
    $("dock-title").textContent = active ? active.name : "No wallpaper active";

    const thumbImg = $("dock-thumb-img");
    const heroEmpty = $("hero-empty");
    const heroEl = document.querySelector(".bento-hero");
    const url = thumbUrl(active);
    if (url) {
      if (thumbImg.getAttribute("src") !== url) {
        thumbImg.src = url;
      }
      thumbImg.classList.remove("hidden");
      if (heroEmpty) heroEmpty.classList.add("hidden");
      if (heroEl) heroEl.classList.remove("no-thumb");
      updateAdaptiveGlow(url);
    } else {
      thumbImg.removeAttribute("src");
      thumbImg.classList.add("hidden");
      if (heroEmpty) {
        heroEmpty.classList.remove("hidden");
        const span = heroEmpty.querySelector("span");
        if (span) span.textContent = active ? (active.kind === "video" ? "Live wallpaper active" : "Static wallpaper active") : "Select a wallpaper";
      }
      if (heroEl) heroEl.classList.add("no-thumb");
    }

    // Query strictly .fit-opt so .theme-opt controls are never touched
    document.querySelectorAll(".fit-opt").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.fit === state.settings.fit_mode);
    });

    const playBtn = $("play-pause-btn");
    const muteBtn = $("mute-btn");
    const clearBtn = $("clear-btn");
    const volSlider = $("volume-slider");

    playBtn.disabled = !state.has_live;
    const isShader = !!(active && active.shader);
    const isPkg = !!(active && active.kind === "package");
    const isScene = !!(active && active.kind === "scene");
    const pkgHasAudio = !!(isPkg && state.resources && state.resources.pkg_has_audio);
    const pkgTracks = (state.resources && state.resources.pkg_tracks) || 0;
    const hideAudio = isShader || (isPkg && !pkgHasAudio);
    muteBtn.disabled = !state.has_live || hideAudio;
    muteBtn.classList.toggle("hidden", hideAudio);
    volSlider.disabled = !state.has_live || hideAudio;
    const volWrap = $("hero-vol-wrap");
    const shaderWrap = $("hero-shader-wrap");
    const spClkTop = $("shader-clock-btn");
    if (spClkTop) {
      spClkTop.classList.toggle("hidden", false);
      spClkTop.classList.toggle("active", !!(state.settings.clock && state.settings.clock.enabled));
    }
    const scIntBtn = $("scene-interactive-btn");
    if (scIntBtn) {
      const interOn = state.settings.scene_interactive !== false;
      const supportsMouse = isScene || isPkg || isShader;
      scIntBtn.classList.toggle("hidden", !supportsMouse);
      scIntBtn.classList.toggle("active", supportsMouse && interOn);
      const scIntLbl = $("scene-interactive-label");
      if (scIntLbl) scIntLbl.textContent = interOn ? "Mouse On" : "Mouse Off";
    }
    const scTrackBtn = $("scene-track-btn");
    if (scTrackBtn) scTrackBtn.classList.toggle("hidden", !(isScene || (pkgHasAudio && pkgTracks > 1)));
    const scWrap = $("hero-scene-wrap");
    if (scWrap) scWrap.classList.toggle("hidden", !isScene);
    if (volWrap) volWrap.classList.toggle("hidden", hideAudio);
    if (shaderWrap) {
      shaderWrap.classList.toggle("hidden", !isShader);
      if (isShader) {
        const sp = state.settings.shader_params || {
          speed: 1,
          intensity: 1,
          hue_shift: 0,
          sync_accent: false,
        };
        const spSpeed = $("shader-speed");
        const spInt = $("shader-intensity");
        const spHue = $("shader-hue");
        const spAcc = $("shader-accent-btn");
        if (spSpeed && document.activeElement !== spSpeed) spSpeed.value = Math.round(sp.speed * 100);
        if (spInt && document.activeElement !== spInt) spInt.value = Math.round(sp.intensity * 100);
        if (spHue && document.activeElement !== spHue) spHue.value = Math.round(sp.hue_shift * 100);
        if (spAcc) spAcc.classList.toggle("active", !!sp.sync_accent);
      }
    }
    if (clearBtn) clearBtn.disabled = !state.has_live && !state.active_wallpaper_id;

    const isPlaying = state.pause_reason === "none";
    const ppLabel = $("play-pause-label");
    const ppPause = $("play-pause-icon-pause");
    const ppPlay = $("play-pause-icon-play");
    if (ppLabel) ppLabel.textContent = isPlaying ? "Pause" : "Resume";
    if (ppPause) ppPause.classList.toggle("hidden", !isPlaying);
    if (ppPlay) ppPlay.classList.toggle("hidden", isPlaying);

    const isMuted = !!state.settings.muted;
    const muteLabel = $("mute-label");
    const muteOff = $("mute-icon-off");
    const muteOn = $("mute-icon-on");
    if (muteLabel) muteLabel.textContent = isMuted ? "Muted" : "Audio";
    if (muteOff) muteOff.classList.toggle("hidden", !isMuted);
    if (muteOn) muteOn.classList.toggle("hidden", isMuted);

    if (document.activeElement !== volSlider) {
      volSlider.value = Math.round((state.settings.volume ?? 0.4) * 100);
    }
  }

  function renderTheme() {
    const theme = state.settings.theme === "light" ? "light" : "dark";
    const accent = ["teal", "mono", "indigo", "amber", "rose"].includes(state.settings.accent)
      ? state.settings.accent
      : "teal";
    const root = document.documentElement;
    const prevTheme = root.getAttribute("data-theme");
    if (prevTheme && prevTheme !== theme) {
      root.classList.add("theme-swap");
      root.setAttribute("data-theme", theme);
      void root.offsetWidth;
      requestAnimationFrame(() => root.classList.remove("theme-swap"));
    } else {
      root.setAttribute("data-theme", theme);
    }
    root.setAttribute("data-accent", accent);
    $("theme-icon-sun").classList.toggle("hidden", theme === "light");
    $("theme-icon-moon").classList.toggle("hidden", theme === "dark");
    document.querySelectorAll(".theme-opt").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.themeOpt === theme);
    });
    document.querySelectorAll(".accent-opt").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.accentOpt === accent);
    });
  }

  function renderSettings() {
    $("opt-startup").checked = !!state.settings.launch_on_startup;
    $("opt-fullscreen").checked = !!state.settings.pause_on_fullscreen;
    const pmf = $("opt-per-mon-fs");
    if (pmf) pmf.checked = state.settings.per_monitor_fullscreen !== false;
    $("opt-battery").checked = !!state.settings.pause_on_battery;
    $("opt-eco").checked = !!state.settings.eco_mode;
    $("opt-all-monitors").checked = !!state.settings.apply_to_all;
    $("opt-start-min").checked = !!state.settings.start_minimized;
    const hk = $("opt-hotkeys");
    if (hk) hk.checked = !!state.settings.global_hotkeys;
    const hkRow = $("setting-row-hotkeys");
    if (hkRow) hkRow.classList.toggle("hidden", state.global_hotkeys_supported === false);
    const sc = $("opt-show-cosmic");
    if (sc) sc.checked = state.settings.show_cosmic !== false;
    const swa = $("opt-sync-win-accent");
    if (swa) swa.checked = !!state.settings.sync_windows_accent;
    const swaRow = $("setting-row-sync-win-accent");
    if (swaRow) swaRow.classList.toggle("hidden", state.platform?.os !== "windows");
    const hp = $("opt-html-pages");
    const htmlOn = !!state.settings.enable_html_pages;
    if (hp) hp.checked = htmlOn;
    const si = $("opt-scene-interactive");
    if (si) si.checked = state.settings.scene_interactive !== false;
    const ar = $("opt-audio-reactive");
    if (ar) ar.checked = !!state.settings.shader_audio_reactive;
    const dm = $("opt-duck-media");
    if (dm) dm.checked = state.settings.duck_on_media !== false;
    renderClockSettings();
  }

  const DEFAULT_CLOCK = {
    enabled: false,
    style: "quartz",
    use_24h: true,
    show_seconds: true,
    leading_zero: true,
    blink_colon: true,
    colon_mode: "pulse",
    smooth_sweep: true,
    backing_plate: false,
    size: 1.0,
    pos_x: 0.5,
    pos_y: 0.5,
    opacity: 0.92,
    glow: 0.25,
    thickness: 1.0,
    spacing: 1.0,
    slant: 0.0,
    ghost: 0.0,
    color: "white",
    custom_color: "#38bdf8",
    font_family: "Segoe UI Variable Display",
    font_weight: 300,
  };

  const CLOCK_PRESETS = {
    minimal: {
      style: "quartz",
      color: "white",
      show_seconds: false,
      leading_zero: true,
      colon_mode: "pulse",
      blink_colon: true,
      backing_plate: false,
      size: 0.92,
      pos_x: 0.5,
      pos_y: 0.48,
      opacity: 0.9,
      glow: 0.14,
      thickness: 0.88,
      spacing: 1.08,
      slant: 0.0,
      ghost: 0.0,
    },
    type: {
      style: "font",
      color: "white",
      show_seconds: false,
      leading_zero: false,
      colon_mode: "solid",
      blink_colon: false,
      backing_plate: false,
      size: 1.24,
      pos_x: 0.5,
      pos_y: 0.46,
      opacity: 0.94,
      glow: 0.12,
      thickness: 1.0,
      spacing: 1.02,
      slant: 0.0,
      ghost: 0.0,
      font_weight: 300,
    },
    desk: {
      style: "matrix",
      color: "accent",
      show_seconds: true,
      leading_zero: true,
      colon_mode: "tick",
      blink_colon: true,
      backing_plate: true,
      size: 1.08,
      pos_x: 0.5,
      pos_y: 0.5,
      opacity: 0.96,
      glow: 0.46,
      thickness: 1.04,
      spacing: 1.0,
      slant: 0.0,
      ghost: 0.12,
    },
    braun: {
      style: "analog",
      color: "warm",
      show_seconds: true,
      smooth_sweep: true,
      backing_plate: true,
      size: 1.05,
      pos_x: 0.5,
      pos_y: 0.5,
      opacity: 0.95,
      glow: 0.18,
      thickness: 1.0,
      spacing: 1.0,
      slant: 0.0,
      ghost: 0.22,
    },
  };

  const SEG_MASK = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111];
  const MATRIX_FONT = [
    14,17,19,21,25,17,14, 4,12,4,4,4,4,14, 14,17,1,6,8,16,31, 14,17,1,6,1,17,14,
    2,6,10,18,31,2,2, 31,16,30,1,1,17,14, 6,8,16,30,17,17,14, 31,1,2,4,8,8,8,
    14,17,17,14,17,17,14, 14,17,17,15,1,2,12,
  ];
  const ACCENT_HEX = {
    teal: "#2dd4bf",
    mono: "#d9dee6",
    indigo: "#818cf8",
    amber: "#f59e0b",
    rose: "#fb7185",
  };

  let clockCloseTimer = null;
  let clockPreviewRaf = null;
  let clockDragging = false;

  function getClockState() {
    const raw = state.settings.clock || {};
    const merged = { ...DEFAULT_CLOCK, ...raw };
    if (!raw.colon_mode && raw.blink_colon === false) {
      merged.colon_mode = "solid";
    }
    return merged;
  }

  function isClockOpen() {
    const m = $("clock-modal");
    return !!(m && !m.classList.contains("hidden") && !m.classList.contains("closing"));
  }

  let clockPreviewLastAt = 0;
  let clockPreviewLastSec = -1;

  function startClockPreviewLoop() {
    if (clockPreviewRaf) return;
    clockPreviewLastAt = 0;
    clockPreviewLastSec = -1;
    const step = (ts) => {
      if (!isClockOpen()) {
        clockPreviewRaf = null;
        return;
      }
      const c = getClockState();
      const nowSec = Math.floor(Date.now() / 1000);
      const isSmoothAnalog = c.style === "analog" && c.smooth_sweep && c.show_seconds;
      const isPulseColon = c.style !== "analog" && c.style !== "font" && c.colon_mode === "pulse" && c.blink_colon;
      const minGap = isSmoothAnalog ? 33 : isPulseColon ? 83 : 0;
      const shouldDraw = minGap > 0
        ? (ts - clockPreviewLastAt >= minGap)
        : (nowSec !== clockPreviewLastSec);
      if (shouldDraw) {
        clockPreviewLastAt = ts;
        clockPreviewLastSec = nowSec;
        renderClockPreviewSvg();
      }
      clockPreviewRaf = requestAnimationFrame(step);
    };
    clockPreviewRaf = requestAnimationFrame(step);
  }

  function stopClockPreviewLoop() {
    if (clockPreviewRaf) {
      cancelAnimationFrame(clockPreviewRaf);
      clockPreviewRaf = null;
    }
  }

  function openClockModal() {
    const m = $("clock-modal");
    if (!m) return;
    if (clockCloseTimer) {
      clearTimeout(clockCloseTimer);
      clockCloseTimer = null;
    }
    if (isSettingsOpen()) closeSettingsModal();
    if (isScenesOpen()) closeScenesModal();
    renderClockSettings();
    m.classList.remove("hidden", "closing");
    void m.offsetWidth;
    m.classList.add("open");
    startClockPreviewLoop();
  }

  function closeClockModal() {
    const m = $("clock-modal");
    stopClockPreviewLoop();
    clockDragging = false;
    if (!m || m.classList.contains("hidden")) return;
    if (clockCloseTimer) clearTimeout(clockCloseTimer);
    m.classList.remove("open");
    m.classList.add("closing");
    clockCloseTimer = setTimeout(() => {
      clockCloseTimer = null;
      m.classList.add("hidden");
      m.classList.remove("closing");
    }, 180);
  }

  function normalizeHexColor(raw) {
    const s = String(raw || "").trim().replace(/^#/, "");
    if (/^[0-9a-fA-F]{3}$/.test(s)) {
      return "#" + s.split("").map((ch) => ch + ch).join("").toLowerCase();
    }
    if (/^[0-9a-fA-F]{6}$/.test(s)) return "#" + s.toLowerCase();
    return "#38bdf8";
  }

  function clockInkColor(cOrMode) {
    const mode = typeof cOrMode === "string" ? cOrMode : (cOrMode && cOrMode.color) || "white";
    const acc = ACCENT_HEX[state.settings.accent] || "#2dd4bf";
    if (mode === "custom") {
      return normalizeHexColor(typeof cOrMode === "object" && cOrMode ? cOrMode.custom_color : "");
    }
    if (mode === "accent") return acc;
    if (mode === "warm") return "#efe8da";
    if (mode === "dark") return "#101216";
    return "#f2f5fa";
  }

  function clockIsDarkInk(c, fg) {
    if (c.color === "dark") return true;
    if (c.color !== "custom") return false;
    const h = normalizeHexColor(fg).slice(1);
    const r = parseInt(h.slice(0, 2), 16) / 255;
    const g = parseInt(h.slice(2, 4), 16) / 255;
    const b = parseInt(h.slice(4, 6), 16) / 255;
    return 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.24;
  }

  function svgEl(tag, attrs = {}) {
    const el = document.createElementNS(SVG_NS, tag);
    Object.entries(attrs).forEach(([k, v]) => el.setAttribute(k, String(v)));
    return el;
  }

  function appendSegDigit(parent, cx, cy, digit, wScale, tube, color, ghostAmt) {
    const mask = SEG_MASK[Math.max(0, Math.min(9, digit))];
    const l = tube ? 0.178 : 0.200;
    const w = (tube ? 0.042 : 0.044) * wScale;
    const segs = [
      [0, -0.42, true],
      [0.21, -0.21, false],
      [0.21, 0.21, false],
      [0, 0.42, true],
      [-0.21, 0.21, false],
      [-0.21, -0.21, false],
      [0, 0, true],
    ];
    segs.forEach(([ox, oy, horiz], idx) => {
      const lit = (mask & (1 << idx)) !== 0;
      if (!lit && ghostAmt <= 0.005) return;
      const sx = cx + ox;
      const sy = cy + oy;
      let node;
      if (tube) {
        node = horiz
          ? svgEl("line", { x1: sx - (l - w), y1: sy, x2: sx + (l - w), y2: sy, stroke: color, "stroke-width": w * 2, "stroke-linecap": "round" })
          : svgEl("line", { x1: sx, y1: sy - (l - w), x2: sx, y2: sy + (l - w), stroke: color, "stroke-width": w * 2, "stroke-linecap": "round" });
      } else {
        const k = Math.max(l - w, 0);
        const pts = horiz
          ? `${sx - l},${sy} ${sx - k},${sy - w} ${sx + k},${sy - w} ${sx + l},${sy} ${sx + k},${sy + w} ${sx - k},${sy + w}`
          : `${sx},${sy - l} ${sx + w},${sy - k} ${sx + w},${sy + k} ${sx},${sy + l} ${sx - w},${sy + k} ${sx - w},${sy - k}`;
        node = svgEl("polygon", { points: pts, fill: color });
      }
      if (!lit) node.setAttribute("opacity", String(ghostAmt));
      parent.appendChild(node);
    });
  }

  function appendMatrixDigit(parent, cx, cy, digit, wScale, color, ghostAmt) {
    const pitch = 0.132;
    const r = 0.048 * wScale;
    const d = Math.max(0, Math.min(9, digit));
    for (let row = 0; row < 7; row++) {
      const bits = MATRIX_FONT[d * 7 + row];
      for (let col = 0; col < 5; col++) {
        const lit = ((bits >> (4 - col)) & 1) !== 0;
        if (!lit && ghostAmt <= 0.005) continue;
        const cNode = svgEl("circle", {
          cx: cx + (col - 2) * pitch,
          cy: cy + (row - 3) * pitch,
          r,
          fill: color,
        });
        if (!lit) cNode.setAttribute("opacity", String(ghostAmt));
        parent.appendChild(cNode);
      }
    }
  }

  function renderClockPreviewSvg() {
    const svg = $("clock-preview-svg");
    if (!svg) return;
    const bgImg = $("clock-stage-bg");
    const active = getActiveForSelection();
    const tUrl = thumbUrl(active);
    if (bgImg) {
      if (tUrl) {
        if (bgImg.getAttribute("src") !== tUrl) bgImg.src = tUrl;
        bgImg.classList.remove("hidden");
      } else {
        bgImg.removeAttribute("src");
        bgImg.classList.add("hidden");
      }
    }

    const c = getClockState();
    const now = new Date();
    let hr = now.getHours();
    const mn = now.getMinutes();
    const sc = now.getSeconds();
    const frac = now.getMilliseconds() / 1000;
    const fg = clockInkColor(c);
    const darkInk = clockIsDarkInk(c, fg);
    const plateCol = darkInk ? "#f5f5f7" : "#0a0d12";
    const secAccent = (c.color === "accent" || c.color === "custom")
      ? (darkInk ? "#2e333d" : "#f8fafc")
      : (ACCENT_HEX[state.settings.accent] || "#2dd4bf");

    const W = 960;
    const H = 540;
    const cx = c.pos_x * W;
    const cy = c.pos_y * H;

    svg.replaceChildren();
    const root = svgEl("g", { opacity: c.enabled ? c.opacity : Math.min(c.opacity, 0.36) });

    if (c.style === "analog") {
      const pxScale = 0.23 * c.size * H;
      const spread = 0.86 + Math.min(1, Math.max(0, (c.spacing - 0.7) / 0.8)) * 0.16;
      const g = svgEl("g", { transform: `translate(${cx} ${cy}) scale(${pxScale})` });
      if (c.backing_plate) {
        g.appendChild(svgEl("circle", { cx: 0, cy: 0, r: spread + 0.11, fill: plateCol, opacity: darkInk ? 0.72 : 0.62 }));
        g.appendChild(svgEl("circle", { cx: 0, cy: 0, r: spread + 0.11, fill: "none", stroke: fg, "stroke-width": 0.018, opacity: 0.24 }));
      }
      g.appendChild(svgEl("circle", { cx: 0, cy: 0, r: spread, fill: "none", stroke: fg, "stroke-width": 0.028 * c.thickness, opacity: Math.max(c.ghost * 1.4, 0.22) }));
      for (let i = 0; i < 12; i++) {
        const a = i * (Math.PI / 6);
        const card = i % 3 === 0;
        const r1 = spread - 0.06;
        const r0 = r1 - (card ? 0.14 : 0.085);
        g.appendChild(svgEl("line", {
          x1: Math.sin(a) * r0, y1: -Math.cos(a) * r0,
          x2: Math.sin(a) * r1, y2: -Math.cos(a) * r1,
          stroke: fg, "stroke-width": (card ? 0.044 : 0.026) * c.thickness, "stroke-linecap": "round",
        }));
      }
      const secVal = c.smooth_sweep ? sc + frac : sc;
      const aHr = ((hr % 12) + mn / 60) / 12 * Math.PI * 2;
      const aMn = (mn + secVal / 60) / 60 * Math.PI * 2;
      const aSc = secVal / 60 * Math.PI * 2;
      g.appendChild(svgEl("line", {
        x1: -Math.sin(aHr) * 0.08, y1: Math.cos(aHr) * 0.08,
        x2: Math.sin(aHr) * 0.5, y2: -Math.cos(aHr) * 0.5,
        stroke: fg, "stroke-width": 0.064 * c.thickness, "stroke-linecap": "round",
      }));
      g.appendChild(svgEl("line", {
        x1: -Math.sin(aMn) * 0.1, y1: Math.cos(aMn) * 0.1,
        x2: Math.sin(aMn) * 0.74, y2: -Math.cos(aMn) * 0.74,
        stroke: fg, "stroke-width": 0.042 * c.thickness, "stroke-linecap": "round",
      }));
      g.appendChild(svgEl("circle", { cx: 0, cy: 0, r: 0.048 * c.thickness, fill: fg }));
      if (c.show_seconds) {
        g.appendChild(svgEl("line", {
          x1: -Math.sin(aSc) * 0.18, y1: Math.cos(aSc) * 0.18,
          x2: Math.sin(aSc) * 0.8, y2: -Math.cos(aSc) * 0.8,
          stroke: secAccent, "stroke-width": 0.022 * c.thickness, "stroke-linecap": "round",
        }));
        g.appendChild(svgEl("circle", { cx: 0, cy: 0, r: 0.022 * c.thickness, fill: secAccent }));
      }
      root.appendChild(g);
    } else if (c.style === "font") {
      const pxScale = 0.145 * c.size * H;
      if (!c.use_24h) {
        hr = hr % 12;
        if (hr === 0) hr = 12;
      }
      const hh = (!c.leading_zero && hr < 10) ? String(hr) : String(hr).padStart(2, "0");
      const mm = String(mn).padStart(2, "0");
      const ss = String(sc).padStart(2, "0");
      const sep = c.colon_mode === "off" ? " " : ":";
      const textStr = c.show_seconds ? `${hh}${sep}${mm}${sep}${ss}` : `${hh}${sep}${mm}`;
      const fontSize = Math.round(pxScale * 1.18);
      const trackPx = ((c.spacing - 1.0) * 0.18).toFixed(3);
      const skewDeg = -(Math.atan(c.slant) * 180) / Math.PI;
      const g = svgEl("g", { transform: `translate(${cx} ${cy})` });
      if (c.backing_plate) {
        const estW = (textStr.length * 0.62 + 0.72) * pxScale + Math.abs(c.slant) * pxScale * 0.8;
        const estH = pxScale * 1.60;
        g.appendChild(svgEl("rect", {
          x: -estW * 0.5, y: -estH * 0.5, width: estW, height: estH, rx: pxScale * 0.28,
          fill: plateCol, opacity: darkInk ? 0.78 : 0.74,
        }));
        g.appendChild(svgEl("rect", {
          x: -estW * 0.5, y: -estH * 0.5, width: estW, height: estH, rx: pxScale * 0.26,
          fill: "none", stroke: fg, "stroke-width": Math.max(1.2, pxScale * 0.022), opacity: 0.22,
        }));
      }
      const tNode = svgEl("text", {
        x: 0,
        y: 0,
        fill: fg,
        "text-anchor": "middle",
        "dominant-baseline": "central",
        "font-family": `"${c.font_family || "Segoe UI Variable Display"}", "Segoe UI", sans-serif`,
        "font-size": fontSize,
        "font-weight": c.font_weight || 300,
        "letter-spacing": `${trackPx}em`,
        transform: `skewX(${skewDeg.toFixed(2)})`,
      });
      tNode.textContent = textStr;
      g.appendChild(tNode);
      root.appendChild(g);
    } else {
      const pxScale = 0.145 * c.size * H;
      if (!c.use_24h) {
        hr = hr % 12;
        if (hr === 0) hr = 12;
      }
      const h0 = Math.floor(hr / 10);
      const h1 = hr % 10;
      const hideLead = !c.leading_zero && h0 === 0;
      const isMat = c.style === "matrix";
      const tube = c.style === "tube";
      const dW = isMat ? 0.62 : 0.508;
      const dGap = (isMat ? 0.165 : 0.16) * c.spacing;
      const cGap = (isMat ? 0.175 : 0.18) * c.spacing;
      const cHalf = isMat ? 0.048 : 0.046;
      const nDig = c.show_seconds ? (hideLead ? 5 : 6) : (hideLead ? 3 : 4);
      const nCol = c.show_seconds ? 2 : 1;
      const nDGap = c.show_seconds ? (hideLead ? 2 : 3) : (hideLead ? 1 : 2);
      const totalW = nDig * dW + nDGap * dGap + nCol * (cHalf * 2 + cGap * 2);
      const halfW = totalW * 0.5;
      const skewDeg = -(Math.atan(c.slant) * 180) / Math.PI;
      const outer = svgEl("g", { transform: `translate(${cx} ${cy}) scale(${pxScale})` });
      if (c.backing_plate) {
        const plateHW = halfW + 0.34 + 0.44 * c.slant;
        outer.appendChild(svgEl("rect", {
          x: -plateHW, y: -0.72, width: plateHW * 2, height: 1.44, rx: 0.26,
          fill: plateCol, opacity: darkInk ? 0.78 : 0.74,
        }));
        outer.appendChild(svgEl("rect", {
          x: -plateHW, y: -0.72, width: plateHW * 2, height: 1.44, rx: 0.26,
          fill: "none", stroke: fg, "stroke-width": 0.022, opacity: 0.22,
        }));
      }
      const g = svgEl("g", { transform: `skewX(${skewDeg.toFixed(2)})` });
      outer.appendChild(g);

      const drawDig = (dx, val) => {
        if (isMat) appendMatrixDigit(g, dx, 0, val, c.thickness, fg, c.ghost);
        else appendSegDigit(g, dx, 0, val, c.thickness, tube, fg, c.ghost);
      };

      const colonVis = c.colon_mode === "off"
        ? 0
        : c.colon_mode === "solid"
        ? 1
        : c.colon_mode === "tick"
        ? (frac < 0.5 ? 1 : 0.14)
        : 0.2 + 0.8 * Math.max(0, Math.min(1, 1 - Math.abs(frac - 0.5) * 2));

      const drawColon = (cxPos) => {
        if (colonVis <= 0.001) return;
        const cg = svgEl("g", { opacity: colonVis });
        [-0.19, 0.19].forEach((oy) => {
          if (c.style === "quartz") {
            const hw = 0.046 * c.thickness;
            cg.appendChild(svgEl("rect", { x: cxPos - hw, y: oy - hw, width: hw * 2, height: hw * 2, rx: 0.012 * c.thickness, fill: fg }));
          } else {
            cg.appendChild(svgEl("circle", { cx: cxPos, cy: oy, r: 0.048 * c.thickness, fill: fg }));
          }
        });
        g.appendChild(cg);
      };

      let x = -halfW;
      if (!hideLead) {
        drawDig(x + dW * 0.5, h0);
        x += dW + dGap;
      }
      drawDig(x + dW * 0.5, h1);
      x += dW;
      drawColon(x + cGap + cHalf);
      x += cGap * 2 + cHalf * 2;
      drawDig(x + dW * 0.5, Math.floor(mn / 10));
      x += dW + dGap;
      drawDig(x + dW * 0.5, mn % 10);
      if (c.show_seconds) {
        x += dW;
        drawColon(x + cGap + cHalf);
        x += cGap * 2 + cHalf * 2;
        drawDig(x + dW * 0.5, Math.floor(sc / 10));
        x += dW + dGap;
        drawDig(x + dW * 0.5, sc % 10);
      }
      root.appendChild(outer);
    }

    svg.appendChild(root);
    const hint = $("clock-stage-hint");
    if (hint) {
      hint.textContent = c.enabled
        ? `Drag to move · ${Math.round(c.pos_x * 100)}%, ${Math.round(c.pos_y * 100)}%`
        : "Clock is off — toggle top-right to display on your desktop";
    }
  }

  function renderClockSettings() {
    const c = getClockState();
    const isAnalog = c.style === "analog";
    const en = $("opt-clock-enabled");
    const enQuick = $("opt-clock-enabled-quick");
    const sec = $("opt-clock-seconds");
    const lead = $("opt-clock-lead-zero");
    const plate = $("opt-clock-plate");
    const sweep = $("opt-clock-sweep");
    if (en) en.checked = !!c.enabled;
    if (enQuick) enQuick.checked = !!c.enabled;
    if (sec) sec.checked = !!c.show_seconds;
    if (lead) lead.checked = !!c.leading_zero;
    if (plate) plate.checked = !!c.backing_plate;
    if (sweep) sweep.checked = !!c.smooth_sweep;

    const sum = $("clock-summary-desc");
    if (sum) {
      const styleLabel = { quartz: "Quartz", tube: "Tube", matrix: "Matrix 5×7", analog: "Analog", font: c.font_family || "Font" }[c.style] || "Quartz";
      sum.textContent = `${styleLabel} · ${c.use_24h ? "24h" : "12h"} · ${c.enabled ? "On" : "Off"}`;
    }

    const isFont = c.style === "font";
    const fontGrp = $("clock-font-group");
    if (fontGrp) fontGrp.classList.toggle("hidden", !isFont);
    const fontSel = $("opt-clock-font");
    if (fontSel) {
      const list = Array.isArray(state.system_fonts) && state.system_fonts.length > 0
        ? state.system_fonts
        : ["Segoe UI Variable Display", "Segoe UI", "Consolas", "Bahnschrift", "Georgia", "Arial"];
      const key = list.join("|");
      if (fontSel.dataset.fontKey !== key) {
        fontSel.dataset.fontKey = key;
        fontSel.replaceChildren();
        list.forEach((fam) => {
          const opt = document.createElement("option");
          opt.value = fam;
          opt.textContent = fam;
          fontSel.appendChild(opt);
        });
      }
      if (c.font_family && !list.includes(c.font_family)) {
        const extra = document.createElement("option");
        extra.value = c.font_family;
        extra.textContent = c.font_family;
        fontSel.prepend(extra);
      }
      fontSel.value = c.font_family || list[0];
    }
    document.querySelectorAll(".clock-weight-opt").forEach((btn) => {
      btn.classList.toggle("active", Number(btn.dataset.clockWeight) === Number(c.font_weight || 300));
    });

    document.querySelectorAll(".clock-style-card").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.clockStyle === (c.style || "quartz"));
    });
    document.querySelectorAll(".clock-fmt-opt").forEach((btn) => {
      const want24 = btn.dataset.clockFmt === "24h";
      btn.classList.toggle("active", want24 === !!c.use_24h);
    });
    document.querySelectorAll(".clock-color-opt").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.clockColor === (c.color || "white"));
    });
    const customWrap = $("clock-custom-color-wrap");
    const customHex = normalizeHexColor(c.custom_color);
    if (customWrap) customWrap.classList.toggle("hidden", c.color !== "custom");
    const customInput = $("opt-clock-custom-color");
    if (customInput && document.activeElement !== customInput) customInput.value = customHex;
    const customVal = $("val-clock-custom-color");
    if (customVal) customVal.textContent = customHex.toUpperCase();
    document.querySelectorAll(".clock-colon-opt").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.colonMode === (c.colon_mode || "pulse"));
    });
    document.querySelectorAll(".clock-anchor-btn").forEach((btn) => {
      const bx = Number(btn.dataset.cx);
      const by = Number(btn.dataset.cy);
      const match = Math.abs(bx - c.pos_x) < 0.025 && Math.abs(by - c.pos_y) < 0.025;
      btn.classList.toggle("active", match);
    });

    if ($("clock-colon-row")) $("clock-colon-row").classList.toggle("disabled", isAnalog);
    if ($("clock-lead-zero-wrap")) $("clock-lead-zero-wrap").classList.toggle("disabled", isAnalog);
    if ($("clock-slant-wrap")) $("clock-slant-wrap").classList.toggle("disabled", isAnalog);
    if ($("clock-sweep-wrap")) $("clock-sweep-wrap").classList.toggle("disabled", !isAnalog);
    if ($("lbl-clock-thickness")) $("lbl-clock-thickness").textContent = isAnalog ? "Hand weight" : isFont ? "Edge weight" : "Stroke";
    if ($("lbl-clock-spacing")) $("lbl-clock-spacing").textContent = isAnalog ? "Dial radius" : "Spacing";
    if ($("lbl-clock-ghost")) $("lbl-clock-ghost").textContent = isAnalog ? "Dial ring opacity" : "Unlit segments (LCD ghost)";
    const ghostRow = $("opt-clock-ghost") ? $("opt-clock-ghost").closest(".clock-slider-row") : null;
    if (ghostRow) ghostRow.classList.toggle("disabled", isFont);

    const syncSlider = (id, valId, val, fmt = (v) => `${v}%`) => {
      const el = $(id);
      const lbl = $(valId);
      if (el && document.activeElement !== el) el.value = String(val);
      if (lbl) lbl.textContent = fmt(val);
    };
    const slantDeg = (v) => `${Math.round((Math.atan(v / 100) * 180) / Math.PI)}°`;
    syncSlider("opt-clock-size", "val-clock-size", Math.round(c.size * 100));
    syncSlider("opt-clock-x", "val-clock-x", Math.round(c.pos_x * 100));
    syncSlider("opt-clock-y", "val-clock-y", Math.round(c.pos_y * 100));
    syncSlider("opt-clock-opacity", "val-clock-opacity", Math.round(c.opacity * 100));
    syncSlider("opt-clock-glow", "val-clock-glow", Math.round(c.glow * 100));
    syncSlider("opt-clock-thickness", "val-clock-thickness", Math.round(c.thickness * 100));
    syncSlider("opt-clock-spacing", "val-clock-spacing", Math.round(c.spacing * 100));
    syncSlider("opt-clock-slant", "val-clock-slant", Math.round(c.slant * 100), slantDeg);
    syncSlider("opt-clock-ghost", "val-clock-ghost", Math.round(c.ghost * 100));

    const spClk = $("shader-clock-btn");
    if (spClk) spClk.classList.toggle("active", !!c.enabled);
    if (isClockOpen()) renderClockPreviewSvg();
  }

  let scenesCloseTimer = null;

  function isScenesOpen() {
    const m = $("scenes-modal");
    return !!(m && !m.classList.contains("hidden") && !m.classList.contains("closing"));
  }

  function openScenesModal() {
    const m = $("scenes-modal");
    if (!m) return;
    if (scenesCloseTimer) {
      clearTimeout(scenesCloseTimer);
      scenesCloseTimer = null;
    }
    renderScenesModal();
    m.classList.remove("hidden", "closing");
    void m.offsetWidth;
    m.classList.add("open");
  }

  function closeScenesModal() {
    const m = $("scenes-modal");
    if (!m || m.classList.contains("hidden")) return;
    if (scenesCloseTimer) clearTimeout(scenesCloseTimer);
    m.classList.remove("open");
    m.classList.add("closing");
    scenesCloseTimer = setTimeout(() => {
      scenesCloseTimer = null;
      m.classList.add("hidden");
      m.classList.remove("closing");
    }, 190);
  }

  function fillHourSelect(sel, value) {
    if (!sel) return;
    if (sel.options.length === 0) {
      for (let h = 0; h < 24; h++) {
        const opt = document.createElement("option");
        opt.value = String(h);
        const h12 = h % 12 === 0 ? 12 : h % 12;
        opt.textContent = `${h12}:00 ${h < 12 ? "AM" : "PM"}`;
        sel.appendChild(opt);
      }
    }
    sel.value = String(value);
  }

  function fillWallpaperSelect(sel, value) {
    if (!sel) return;
    const prevKey = Array.from(sel.options).map((o) => o.value).join("|");
    const items = (state.wallpapers || []).filter((w) => !w.missing);
    const nextKey = ["", ...items.map((w) => w.id)].join("|");
    if (prevKey !== nextKey) {
      sel.replaceChildren();
      const none = document.createElement("option");
      none.value = "";
      none.textContent = "Unset";
      sel.appendChild(none);
      items.forEach((w) => {
        const opt = document.createElement("option");
        opt.value = w.id;
        opt.textContent = w.name;
        sel.appendChild(opt);
      });
    }
    sel.value = value || "";
  }

  function renderScenesModal() {
    const list = $("scenes-list");
    const scenesBtn = $("scenes-btn");
    const scenes = Array.isArray(state.scenes) ? state.scenes : [];
    const pl = state.playlist || {
      enabled: false,
      interval_minutes: 30,
      shuffle: false,
      on_wake: false,
      item_ids: [],
      day_night_enabled: false,
      day_start_hour: 7,
      night_start_hour: 19,
      day_wallpaper_id: null,
      night_wallpaper_id: null,
    };
    if (scenesBtn) {
      scenesBtn.classList.toggle("active", !!(pl.enabled || pl.day_night_enabled || state.active_scene_id));
    }
    if (list) {
      list.replaceChildren();
      if (scenes.length === 0) {
        const empty = document.createElement("div");
        empty.className = "scene-empty";
        empty.textContent = "Save your current wallpapers, theme, accent & Eco mode as a 1-click scene (also available from the tray menu).";
        list.appendChild(empty);
      } else {
        scenes.forEach((sc) => {
          const row = document.createElement("div");
          row.className = `scene-item${state.active_scene_id === sc.id ? " active" : ""}`;
          const applyBtn = document.createElement("button");
          applyBtn.type = "button";
          applyBtn.className = "scene-apply-btn";
          const nameWrap = document.createElement("div");
          const nm = document.createElement("div");
          nm.className = "scene-name";
          nm.textContent = sc.name;
          const meta = document.createElement("div");
          meta.className = "scene-meta";
          meta.textContent = `${sc.theme === "light" ? "Light" : "Dark"} · ${sc.eco_mode ? "Eco 30 FPS" : "Full FPS"} · ${sc.apply_to_all ? "Synced" : "Per-display"}`;
          nameWrap.appendChild(nm);
          nameWrap.appendChild(meta);
          applyBtn.appendChild(nameWrap);
          applyBtn.onclick = () => {
            post("apply_scene", { id: sc.id });
            showToast(`Scene "${sc.name}" applied`);
          };
          const delBtn = document.createElement("button");
          delBtn.type = "button";
          delBtn.className = "scene-del-btn";
          delBtn.title = "Delete scene";
          delBtn.setAttribute("aria-label", `Delete ${sc.name}`);
          delBtn.appendChild(createSvgIcon("close", 12));
          delBtn.onclick = () => post("delete_scene", { id: sc.id });
          row.appendChild(applyBtn);
          row.appendChild(delBtn);
          list.appendChild(row);
        });
      }
    }

    const plEn = $("pl-enabled");
    const plInt = $("pl-interval");
    const plShuf = $("pl-shuffle");
    const plWake = $("pl-wake");
    const plFolderDesc = $("pl-folder-desc");
    const plFolderClear = $("pl-folder-clear-btn");
    const plDesc = $("pl-pool-desc");
    const plChips = $("pl-pool-chips");
    if (plEn) plEn.checked = !!pl.enabled;
    if (plInt) plInt.value = String(pl.interval_minutes || 30);
    if (plShuf) plShuf.checked = !!pl.shuffle;
    if (plWake) plWake.checked = !!pl.on_wake;
    const folderPath = pl.folder_path || "";
    if (plFolderDesc) {
      plFolderDesc.textContent = folderPath
        ? folderPath
        : "Optional: cycle images, videos, or .pkg files straight from any folder";
    }
    if (plFolderClear) plFolderClear.classList.toggle("hidden", !folderPath);
    const pool = Array.isArray(pl.item_ids) ? pl.item_ids : [];
    if (plDesc) {
      plDesc.textContent = folderPath
        ? "Using Rotation folder above (clear folder to use chips)"
        : pool.length === 0
        ? "All visible wallpapers (tap chips to customize)"
        : `${pool.length} selected for rotation (tap to toggle)`;
    }
    if (plChips) {
      plChips.replaceChildren();
      const avail = (state.wallpapers || []).filter((w) => !w.missing);
      avail.forEach((w) => {
        const chip = document.createElement("button");
        chip.type = "button";
        chip.className = `pl-chip${pool.includes(w.id) ? " active" : ""}`;
        chip.textContent = w.name;
        chip.onclick = () => {
          const nextPool = pool.includes(w.id)
            ? pool.filter((x) => x !== w.id)
            : [...pool, w.id];
          const nextPl = { ...pl, item_ids: nextPool };
          state.playlist = nextPl;
          renderScenesModal();
          post("update_playlist", { playlist: nextPl });
        };
        plChips.appendChild(chip);
      });
    }

    const dnEn = $("dn-enabled");
    if (dnEn) dnEn.checked = !!pl.day_night_enabled;
    fillHourSelect($("dn-day-hour"), pl.day_start_hour ?? 7);
    fillHourSelect($("dn-night-hour"), pl.night_start_hour ?? 19);
    fillWallpaperSelect($("dn-day-wp"), pl.day_wallpaper_id);
    fillWallpaperSelect($("dn-night-wp"), pl.night_wallpaper_id);
  }

  function formatReleaseNotesPlain(raw) {
    return String(raw || "")
      .replace(/```[\s\S]*?```/g, "")
      .split(/\r?\n/)
      .filter((line) => !/^\s*\|[\s:-]+\|/.test(line))
      .map((line) =>
        line
          .replace(/^#{1,6}\s*/, "")
          .replace(/\*\*(.*?)\*\*/g, "$1")
          .replace(/`([^`]*)`/g, "$1")
          .replace(/^\s*\|(.+)\|\s*$/, (_, row) => row.split("|").map((c) => c.trim()).join(" · "))
          .trimEnd()
      )
      .join("\n")
      .replace(/\n{3,}/g, "\n\n")
      .trim();
  }

  function renderUpdates() {
    const upd = state.updater || {};
    const st = upd.state || { status: "idle" };
    const cfg = upd.config || { auto_check: "daily" };
    const curVer = state.app_version ? `v${state.app_version}` : "";

    $("update-meta-line").textContent = `${curVer} · ${upd.install_mode_label || "Desktop Build"}`;
    $("opt-update-freq").value = cfg.auto_check || "daily";

    const checkBtn = $("update-check-btn");
    const statusText = $("update-status-text");
    const notesEl = $("update-notes");
    const progWrap = $("update-progress-wrap");
    const progFill = $("update-progress-fill");
    const progLabel = $("update-progress-label");
    const actionsEl = $("update-actions");
    const dlBtn = $("update-download-btn");
    const instBtn = $("update-install-btn");
    const cancelBtn = $("update-cancel-btn");
    const skipBtn = $("update-skip-btn");
    const strip = $("update-strip");
    const stripText = $("update-strip-text");
    const stripAction = $("update-strip-action");
    const settingsBtn = $("settings-btn");

    notesEl.classList.add("hidden");
    progWrap.classList.add("hidden");
    actionsEl.classList.add("hidden");
    dlBtn.classList.add("hidden");
    instBtn.classList.add("hidden");
    cancelBtn.classList.add("hidden");
    skipBtn.classList.add("hidden");
    strip.classList.add("hidden");
    if (settingsBtn) settingsBtn.classList.remove("has-update");

    const busy =
      st.status === "checking" || st.status === "downloading" || st.status === "verifying";
    checkBtn.disabled = busy;
    $("opt-update-freq").disabled = busy;

    const fmtMb = (b) => `${(b / (1024 * 1024)).toFixed(2)} MB`;

    switch (st.status) {
      case "not_configured":
        statusText.textContent = st.reason || "Updates are not configured for this build.";
        break;
      case "checking":
        statusText.textContent = "Checking signed release manifest…";
        break;
      case "up_to_date":
        statusText.textContent = `You are running the latest version (${curVer}).`;
        break;
      case "available":
        statusText.textContent = `Update available: v${st.version} (${fmtMb(st.asset_size || 0)})`;
        if (st.release_notes) {
          notesEl.textContent = formatReleaseNotesPlain(st.release_notes);
          notesEl.classList.remove("hidden");
        }
        actionsEl.classList.remove("hidden");
        dlBtn.classList.remove("hidden");
        skipBtn.classList.remove("hidden");
        stripText.textContent = `Bloom Studio v${st.version} is available (${fmtMb(st.asset_size || 0)}).`;
        if (stripAction) {
          stripAction.textContent = "Download";
          stripAction.onclick = () => post("download_update");
          stripAction.classList.remove("hidden");
        }
        if (settingsBtn) settingsBtn.classList.add("has-update");
        strip.classList.remove("hidden");
        break;
      case "downloading": {
        const total = st.total_bytes || 0;
        const rec = st.received_bytes || 0;
        const pct = total > 0 ? Math.min(100, Math.round((rec / total) * 100)) : 0;
        statusText.textContent = `Downloading verified v${st.version}…`;
        progFill.style.width = `${pct}%`;
        progLabel.textContent = total > 0 ? `${pct}% (${fmtMb(rec)} / ${fmtMb(total)})` : fmtMb(rec);
        progWrap.classList.remove("hidden");
        actionsEl.classList.remove("hidden");
        cancelBtn.classList.remove("hidden");
        break;
      }
      case "verifying":
        statusText.textContent = `Verifying SHA-256 integrity for v${st.version}…`;
        progFill.style.width = "100%";
        progWrap.classList.remove("hidden");
        break;
      case "ready_to_install":
        statusText.textContent = st.action_hint || `v${st.version} verified and ready to install.`;
        actionsEl.classList.remove("hidden");
        instBtn.textContent = st.can_auto_install ? "Install & Restart" : "Open Verified Download";
        instBtn.classList.remove("hidden");
        stripText.textContent = `Bloom Studio v${st.version} verified & ready.`;
        if (stripAction) {
          stripAction.textContent = st.can_auto_install ? "Install & Restart" : "Open Download";
          stripAction.onclick = () => post("install_update");
          stripAction.classList.remove("hidden");
        }
        if (settingsBtn) settingsBtn.classList.add("has-update");
        strip.classList.remove("hidden");
        break;
      case "cancelled":
        statusText.textContent = "Update download cancelled. Temporary files removed.";
        break;
      case "error":
        statusText.textContent = `Update failed: ${st.message || "Unknown error"}`;
        break;
      default:
        statusText.textContent = `Current version ${curVer} · Checks GitHub Releases with SHA-256 verification.`;
        break;
    }
  }

  function renderCosmicTier() {
    const showCosmic = state.settings.show_cosmic !== false;
    const bar = $("cosmic-tier-bar");
    const emptyBox = $("empty-cosmic-box");
    if (bar) bar.classList.toggle("hidden", !showCosmic);
    if (emptyBox) emptyBox.classList.toggle("hidden", !showCosmic);

    const info = state.cosmic || { installed_tier: null, cached_tiers: [], state: { status: "idle" } };
    const cached = Array.isArray(info.cached_tiers) ? info.cached_tiers : [];
    const st = info.state || { status: "idle" };
    const busy = st.status === "downloading";

    document.querySelectorAll(".tier-btn[data-tier]").forEach((btn) => {
      const t = btn.dataset.tier;
      const isInstalled = info.installed_tier === t;
      const isCached = cached.includes(t);
      btn.classList.toggle("active", isInstalled && !busy);
      btn.disabled = busy;
      btn.title = isInstalled
        ? `Cosmic ${t.toUpperCase()} is active`
        : isCached
        ? `Switch to Cosmic ${t.toUpperCase()} (cached offline — instant)`
        : `Download Cosmic ${t.toUpperCase()} pack`;
    });

    const cancelBtn = $("cosmic-cancel-btn");
    const progRow = $("cosmic-progress-row");
    const progFill = $("cosmic-progress-fill");
    const progText = $("cosmic-progress-text");

    if (busy) {
      const total = st.total_bytes || 0;
      const rec = st.received_bytes || 0;
      const pct = total > 0 ? Math.min(100, Math.round((rec / total) * 100)) : 0;
      const fmtMb = (b) => `${(b / (1024 * 1024)).toFixed(1)} MB`;
      cancelBtn.classList.remove("hidden");
      progRow.classList.remove("hidden");
      progFill.style.width = `${pct}%`;
      progText.textContent =
        total > 0
          ? `Downloading Cosmic ${(st.tier || "").toUpperCase()} · ${pct}% (${fmtMb(rec)} / ${fmtMb(total)})`
          : `Downloading Cosmic ${(st.tier || "").toUpperCase()} · ${fmtMb(rec)}`;
    } else if (st.status === "error") {
      cancelBtn.classList.add("hidden");
      progRow.classList.remove("hidden");
      progFill.style.width = "0%";
      progText.textContent = `Cosmic download failed: ${st.message || "Network error"}`;
    } else {
      cancelBtn.classList.add("hidden");
      progRow.classList.add("hidden");
    }
  }

  // First-Run Animated Onboarding Controller
  let obStep = 0;
  let obShownOnce = false;
  let obPreset = "balanced";
  let obCosmicChoice = "2k";

  let obTab = "appearance";
  let obEngMode = "static";

  const OB_ENGINE_SPECS = {
    static: {
      renderer: "Windows IDesktopWallpaper API",
      mem: "0% GPU loop · 0 browser processes",
      supports: "PNG, JPG, WebP, BMP + Universal Clock overlay",
      limits: "Still images only — zero background animation",
    },
    live: {
      renderer: "D3D11 + DirectComposition + Media Foundation",
      mem: "1 shared decoder across synced monitors · 0 browser",
      supports: "MP4, WebM, MKV, MOV, WMV, AVI, Cosmic 1K–4K",
      limits: "Non-interactive video playback; auto-pauses in games",
    },
    shader: {
      renderer: "Native Direct3D 11 HLSL (ps_5_0)",
      mem: "Tiny GPU draw · 0 browser processes",
      supports: "Built-in & custom .hlsl, audio-reactive, inline Clock",
      limits: "Procedural shaders only (no external JS/Workshop UI)",
    },
    package: {
      renderer: "Native Rust PKGV00xx + D3D11 + Media Foundation",
      mem: "Measured 42–183 MB VRAM (720p–4K) · 0 browser",
      supports: "Sideloaded scene.pkg, puppets, sway, shaders, .ogg audio",
      limits: "No arbitrary SceneScript JS VM or full particle editor",
    },
    scene: {
      renderer: "Optional WebView2 (OFF by default)",
      mem: "~150–300 MB+ RAM while active (Chromium process)",
      supports: "Interactive HTML/WebGL pages, cursor, audio",
      limits: "Windows only · Enable in Setup or Settings when needed",
    },
  };

  function recommendedCosmicTier() {
    let maxW = 0;
    (state.monitors || []).forEach((m) => {
      if (m && typeof m.width === "number" && m.width > maxW) maxW = m.width;
    });
    if (maxW >= 3200) return "4k";
    if (maxW >= 2200) return "2k";
    return "1k";
  }

  function showObView(step) {
    const el = $("onboarding");
    if (!el) return;
    obStep = step;
    el.querySelectorAll(".ob-view").forEach((v) => {
      v.classList.toggle("active", Number(v.dataset.viewStep) === step);
    });
    el.querySelectorAll(".ob-dot").forEach((d, idx) => {
      d.classList.toggle("active", idx === step);
    });
  }

  function updateObUi() {
    const el = $("onboarding");
    if (!el) return;

    el.querySelectorAll(".ob-step-pill").forEach((pill) => {
      const active = pill.dataset.obTab === obTab;
      pill.classList.toggle("active", active);
      const arrPath = pill.querySelector(".ob-arr path");
      if (arrPath) {
        arrPath.setAttribute("d", active ? "M5 12h14M13 6l6 6-6 6" : "M7 17 17 7M9 7h8v8");
      }
    });
    el.querySelectorAll(".ob-panel").forEach((p) => {
      p.classList.toggle("active", p.dataset.obPanel === obTab);
    });

    const theme = state.settings.theme === "light" ? "light" : "dark";
    const accent = state.settings.accent || "teal";
    const accentName = { teal: "Teal", mono: "Monochrome", indigo: "Indigo", amber: "Amber", rose: "Rose" }[accent] || "Teal";
    el.querySelectorAll(".ob-theme-card").forEach((c) => {
      c.classList.toggle("active", c.dataset.obTheme === theme);
    });
    el.querySelectorAll(".ob-accent-dot").forEach((p) => {
      p.classList.toggle("active", p.dataset.obAccent === accent);
    });
    const lp = $("ob-live-preview");
    const lpLabel = $("ob-lp-label");
    if (lp) lp.classList.toggle("light", theme === "light");
    if (lpLabel) lpLabel.textContent = `${theme === "light" ? "Light" : "Dark"} · ${accentName}`;

    el.querySelectorAll(".ob-preset-card").forEach((c) => {
      c.classList.toggle("active", c.dataset.obPreset === obPreset);
    });

    const rec = recommendedCosmicTier();
    const cached = (state.cosmic && Array.isArray(state.cosmic.cached_tiers)) ? state.cosmic.cached_tiers : [];
    el.querySelectorAll(".ob-cosmic-card").forEach((c) => {
      c.classList.toggle("active", c.dataset.obCosmic === obCosmicChoice);
    });
    el.querySelectorAll(".ob-tier-tag").forEach((tag) => {
      const t = tag.dataset.tagFor;
      if (cached.includes(t)) tag.textContent = "Cached offline";
      else if (t === rec) tag.textContent = "Recommended";
      else tag.textContent = "";
    });
    const cosmicStatus = $("ob-cosmic-status");
    if (cosmicStatus) {
      if (obCosmicChoice === "off") {
        cosmicStatus.textContent = "Built-in Cosmic collection stays hidden. You can turn it on in Settings anytime.";
      } else if (cached.includes(obCosmicChoice)) {
        cosmicStatus.textContent = `${obCosmicChoice.toUpperCase()} pack is already cached locally — switches instantly offline.`;
      } else {
        cosmicStatus.textContent = `Downloads once after setup and caches ${obCosmicChoice.toUpperCase()} for offline playback.`;
      }
    }

    el.querySelectorAll(".ob-eng-tab").forEach((t) => {
      t.classList.toggle("active", t.dataset.obEng === obEngMode);
    });
    const spec = OB_ENGINE_SPECS[obEngMode] || OB_ENGINE_SPECS.static;
    if ($("ob-eng-renderer")) $("ob-eng-renderer").textContent = spec.renderer;
    if ($("ob-eng-mem")) $("ob-eng-mem").textContent = spec.mem;
    if ($("ob-eng-supports")) $("ob-eng-supports").textContent = spec.supports;
    if ($("ob-eng-limits")) $("ob-eng-limits").textContent = spec.limits;
  }

  function openOnboarding() {
    const el = $("onboarding");
    if (!el) return;
    if (obHideTimer) {
      clearTimeout(obHideTimer);
      obHideTimer = null;
    }
    obTab = "appearance";
    const cached = (state.cosmic && Array.isArray(state.cosmic.cached_tiers)) ? state.cosmic.cached_tiers : [];
    obCosmicChoice = cached.length > 0 ? (state.cosmic.installed_tier || recommendedCosmicTier()) : recommendedCosmicTier();
    const stCheck = $("ob-startup");
    if (stCheck) stCheck.checked = !!state.settings.launch_on_startup;
    const hpCheck = $("ob-html-pages");
    if (hpCheck) hpCheck.checked = !!state.settings.enable_html_pages;
    obStep = 0;
    el.querySelectorAll(".ob-view").forEach((v) => v.classList.remove("active"));
    el.classList.remove("hidden", "closing");
    document.body.classList.add("ob-active");
    updateObUi();
    // Flush layout and activate View 0 synchronously so Start Setup is clickable immediately even if rAF is throttled.
    el.classList.add("open");
    void el.offsetWidth;
    showObView(0);
  }

  function hideOnboarding() {
    const el = $("onboarding");
    if (!el) return;
    if (obHideTimer) clearTimeout(obHideTimer);
    el.classList.remove("open");
    el.classList.add("closing");
    obHideTimer = setTimeout(() => {
      obHideTimer = null;
      el.classList.add("hidden");
      el.classList.remove("closing");
      document.body.classList.remove("ob-active");
      renderAll();
    }, 190);
  }

  function closeOnboardingAndSave(openPickerAfter = false) {
    hideOnboarding();
    const startupChecked = $("ob-startup") ? !!$("ob-startup").checked : !!state.settings.launch_on_startup;
    const htmlPagesChecked = $("ob-html-pages") ? !!$("ob-html-pages").checked : !!state.settings.enable_html_pages;
    const presetPatch =
      obPreset === "gaming"
        ? { pause_on_fullscreen: true, pause_on_battery: true, eco_mode: true, muted: true }
        : obPreset === "always"
        ? { pause_on_fullscreen: true, pause_on_battery: false, eco_mode: false }
        : { pause_on_fullscreen: true, pause_on_battery: true, eco_mode: false, muted: true, apply_to_all: true };

    const showCosmicNow = obCosmicChoice !== "off";
    state.settings = {
      ...state.settings,
      ...presetPatch,
      launch_on_startup: startupChecked,
      enable_html_pages: htmlPagesChecked,
      show_cosmic: showCosmicNow,
      onboarding_completed: true,
    };
    post("update_settings", {
      ...presetPatch,
      launch_on_startup: startupChecked,
      enable_html_pages: htmlPagesChecked,
      show_cosmic: showCosmicNow,
      onboarding_completed: true,
    });

    if (obCosmicChoice !== "off") {
      const info = state.cosmic || {};
      if (info.installed_tier !== obCosmicChoice) {
        post("download_cosmic_pack", { tier: obCosmicChoice });
      }
    }
    if (openPickerAfter) {
      setTimeout(() => post("pick_files"), 220);
    }
  }

  function renderAll() {
    renderTheme();
    renderPlatform();
    renderStatus();
    renderFeedbackBanners();
    renderMonitors();
    renderGrid();
    renderDock();
    renderSettings();
    renderScenesModal();
    renderUpdates();
    renderCosmicTier();
    if (!obShownOnce && state.settings && state.settings.onboarding_completed === false) {
      obShownOnce = true;
      openOnboarding();
    } else if ($("onboarding") && !$("onboarding").classList.contains("hidden")) {
      updateObUi();
    }
  }

  window.__BLOOM_STATS__ = (r) => {
    state.resources = r;
    renderResourcePill();
  };

  window.__BLOOM_SYNC__ = (next) => {
    const prev = state;
    state = next;
    // Fast-path during Cosmic download progress ticks to avoid unnecessary DOM diffs.
    if (
      prev.cosmic &&
      next.cosmic &&
      next.cosmic.state &&
      next.cosmic.state.status === "downloading" &&
      prev.cosmic.state &&
      prev.cosmic.state.status === "downloading" &&
      prev.active_wallpaper_id === next.active_wallpaper_id &&
      prev.wallpapers.length === next.wallpapers.length &&
      prev.last_error === next.last_error
    ) {
      renderCosmicTier();
      return;
    }
    renderAll();
  };

  window.__BLOOM_DRAG__ = (active) => {
    $("drop-overlay").classList.toggle("hidden", !active);
  };

  // Wire controls
  document.querySelectorAll(".filter-btn").forEach((btn) => {
    btn.onclick = () => {
      filter = btn.dataset.filter;
      document.querySelectorAll(".filter-btn").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      renderGrid();
    };
  });

  document.querySelectorAll(".tier-btn[data-tier]").forEach((btn) => {
    btn.onclick = () => {
      const tier = btn.dataset.tier;
      const info = state.cosmic || {};
      if (info.installed_tier === tier) return;
      if (Array.isArray(info.cached_tiers) && info.cached_tiers.includes(tier)) {
        state.cosmic = { ...info, installed_tier: tier };
        renderCosmicTier();
        showToast(`Switched to Cosmic ${tier.toUpperCase()} (offline)`);
      } else {
        showToast(`Downloading Cosmic ${tier.toUpperCase()}…`);
      }
      post("download_cosmic_pack", { tier });
    };
  });
  const cosmicCancel = $("cosmic-cancel-btn");
  if (cosmicCancel) {
    cosmicCancel.onclick = () => post("cancel_cosmic_download");
  }

  $("search-input").oninput = (e) => {
    query = e.target.value.trim().toLowerCase();
    renderGrid();
  };

  $("add-btn").onclick = () => post("pick_files");
  if ($("add-scene-btn")) {
    $("add-scene-btn").onclick = () => post("pick_scene_folder");
  }
  if ($("scene-interactive-btn")) {
    $("scene-interactive-btn").onclick = () => {
      const next = !(state.settings.scene_interactive !== false);
      state.settings.scene_interactive = next;
      renderDock();
      renderSettings();
      post("update_settings", { scene_interactive: next });
      showToast(next ? "Mouse interaction enabled" : "Mouse interaction disabled");
    };
  }
  if ($("scene-track-btn")) {
    $("scene-track-btn").onclick = () => {
      if (state.settings.muted) {
        state.settings.muted = false;
        renderDock();
        post("update_settings", { muted: false });
      }
      post("scene_control", { action: "cycle_track", value: null });
      showToast("Switched scene track");
    };
  }
  if ($("scene-speed")) {
    $("scene-speed").oninput = (e) => {
      const val = Number(e.target.value) / 100;
      post("scene_control", { action: "speed", value: val });
    };
  }
  $("empty-add-btn").onclick = () => post("pick_files");
  $("eco-pill-btn").onclick = () => {
    const next = !state.settings.eco_mode;
    state.settings.eco_mode = next;
    renderPlatform();
    renderSettings();
    post("update_settings", { eco_mode: next });
  };

  $("sync-all-btn").onclick = () => {
    const nextAll = !state.settings.apply_to_all;
    state.settings.apply_to_all = nextAll;
    if (nextAll) {
      selectedMonitor = "all";
    } else if (state.monitors.length > 0 && selectedMonitor === "all") {
      selectedMonitor = state.monitors[0].id;
    }
    renderMonitors();
    syncGridActiveState();
    renderDock();
    renderSettings();
    post("update_settings", { apply_to_all: nextAll });
  };

  document.querySelectorAll("[data-view]").forEach((btn) => {
    btn.onclick = () => {
      activeView = btn.dataset.view;
      document.querySelectorAll("[data-view]").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
      const shell = document.querySelector(".studio-shell");
      if (shell) {
        shell.classList.toggle("screens-mode", activeView === "screens");
      }
      renderMonitorStrip();
    };
  });
  $("error-dismiss-btn").onclick = () => {
    state.last_error = null;
    renderFeedbackBanners();
    renderStatus();
    post("dismiss_error");
  };
  $("error-rescan-btn").onclick = () => post("rescan_missing");
  $("missing-rescan-btn").onclick = () => post("rescan_missing");

  $("monitor-select").onchange = (e) => {
    selectedMonitor = e.target.value;
    syncMonitorStripState();
    syncGridActiveState();
    renderDock();
  };

  document.querySelectorAll(".fit-opt").forEach((btn) => {
    btn.onclick = () => {
      const nextFit = btn.dataset.fit;
      if (state.settings.fit_mode === nextFit) return;
      state.settings.fit_mode = nextFit;
      renderDock();
      post("update_settings", { fit_mode: nextFit });
    };
  });

  $("play-pause-btn").onclick = () => {
    state.pause_reason = state.pause_reason === "none" ? "manual" : "none";
    renderStatus();
    renderDock();
    syncMonitorStripState();
    post("toggle_pause");
  };
  $("mute-btn").onclick = () => {
    const nextMuted = !state.settings.muted;
    state.settings.muted = nextMuted;
    renderDock();
    post("update_settings", { muted: nextMuted });
  };
  let pendingVolMuteDirty = false;
  $("volume-slider").oninput = (e) => {
    pendingVol = Number(e.target.value) / 100;
    state.settings.volume = pendingVol;
    const autoMute = pendingVol <= 0.001;
    if (!!state.settings.muted !== autoMute) {
      state.settings.muted = autoMute;
      pendingVolMuteDirty = true;
      const muteLabel = $("mute-label");
      const muteOff = $("mute-icon-off");
      const muteOn = $("mute-icon-on");
      if (muteLabel) muteLabel.textContent = autoMute ? "Muted" : "Audio";
      if (muteOff) muteOff.classList.toggle("hidden", !autoMute);
      if (muteOn) muteOn.classList.toggle("hidden", autoMute);
    }
    if (!volRafPending) {
      volRafPending = true;
      requestAnimationFrame(() => {
        volRafPending = false;
        if (pendingVolMuteDirty) {
          pendingVolMuteDirty = false;
          post("update_settings", { muted: !!state.settings.muted, volume: pendingVol });
        } else {
          post("update_settings", { volume: pendingVol });
        }
      });
    }
  };
  const trimBtn = $("opt-trim-btn");
  if (trimBtn) {
    trimBtn.onclick = () => {
      post("optimize_memory");
      trimBtn.textContent = "Trimmed";
      showToast("Idle memory trimmed");
      setTimeout(() => { trimBtn.textContent = "Trim RAM"; }, 1600);
    };
  }
  $("clear-btn").onclick = () => {
    state.has_live = false;
    state.active_wallpaper_id = null;
    state.per_monitor = {};
    syncGridActiveState();
    syncMonitorStripState();
    renderDock();
    renderStatus();
    post("stop_live");
    showToast("Wallpaper stopped");
  };

  $("theme-btn").onclick = () => {
    const next = state.settings.theme === "light" ? "dark" : "light";
    state.settings.theme = next;
    renderTheme();
    post("update_settings", { theme: next });
  };

  document.querySelectorAll(".theme-opt").forEach((btn) => {
    btn.onclick = () => {
      const next = btn.dataset.themeOpt;
      if (state.settings.theme === next) return;
      state.settings.theme = next;
      renderTheme();
      post("update_settings", { theme: next });
    };
  });
  document.querySelectorAll(".accent-opt").forEach((btn) => {
    btn.onclick = () => {
      const next = btn.dataset.accentOpt;
      if (state.settings.accent === next) return;
      state.settings.accent = next;
      renderTheme();
      post("update_settings", { accent: next });
    };
  });
  const optShowCosmic = $("opt-show-cosmic");
  if (optShowCosmic) {
    optShowCosmic.onchange = (e) => {
      state.settings.show_cosmic = e.target.checked;
      renderCosmicTier();
      renderGrid();
      post("update_settings", { show_cosmic: e.target.checked });
    };
  }
  const optSyncWinAccent = $("opt-sync-win-accent");
  if (optSyncWinAccent) {
    optSyncWinAccent.onchange = (e) => {
      state.settings.sync_windows_accent = e.target.checked;
      post("update_settings", { sync_windows_accent: e.target.checked });
      showToast(
        e.target.checked
          ? "Windows accent color matched to wallpaper"
          : "Restored previous Windows accent color"
      );
    };
  }
  const replayObBtn = $("replay-onboarding-btn");
  if (replayObBtn) {
    replayObBtn.onclick = () => {
      closeSettingsModal();
      openOnboarding();
    };
  }

  // Onboarding controls (0ms optimistic theme/accent preview)
  const obEl = $("onboarding");
  if (obEl) {
    obEl.querySelectorAll(".ob-step-pill").forEach((pill) => {
      pill.onclick = () => { obTab = pill.dataset.obTab; updateObUi(); };
    });
    obEl.querySelectorAll(".ob-theme-card").forEach((c) => {
      c.onclick = () => {
        const next = c.dataset.obTheme;
        state.settings.theme = next;
        renderTheme();
        updateObUi();
        post("update_settings", { theme: next });
      };
    });
    obEl.querySelectorAll(".ob-accent-dot").forEach((p) => {
      p.onclick = () => {
        const next = p.dataset.obAccent;
        state.settings.accent = next;
        renderTheme();
        updateObUi();
        post("update_settings", { accent: next });
      };
    });
    obEl.querySelectorAll(".ob-preset-card").forEach((c) => {
      c.onclick = () => { obPreset = c.dataset.obPreset; updateObUi(); };
    });
    obEl.querySelectorAll(".ob-cosmic-card").forEach((c) => {
      c.onclick = () => { obCosmicChoice = c.dataset.obCosmic; updateObUi(); };
    });
    obEl.querySelectorAll(".ob-eng-tab").forEach((t) => {
      t.onclick = () => { obEngMode = t.dataset.obEng; updateObUi(); };
    });
    const startBtn = $("ob-start");
    if (startBtn) startBtn.onclick = () => showObView(1);
    $("ob-skip").onclick = () => {
      state.settings.onboarding_completed = true;
      hideOnboarding();
      post("update_settings", { onboarding_completed: true });
    };
    $("ob-finish").onclick = () => closeOnboardingAndSave(false);
    $("ob-add-media").onclick = () => closeOnboardingAndSave(true);
  }

  $("settings-btn").onclick = openSettingsModal;
  $("settings-close").onclick = closeSettingsModal;
  document.querySelector(".modal-backdrop").onclick = closeSettingsModal;

  const scenesBtn = $("scenes-btn");
  if (scenesBtn) scenesBtn.onclick = openScenesModal;
  const scenesClose = $("scenes-close");
  if (scenesClose) scenesClose.onclick = closeScenesModal;
  const scenesBackdrop = $("scenes-backdrop");
  if (scenesBackdrop) scenesBackdrop.onclick = closeScenesModal;

  const saveSceneAction = () => {
    const inp = $("scene-name-input");
    const name = inp ? inp.value.trim() : "";
    post("save_scene", { name });
    if (inp) inp.value = "";
    showToast(name ? `Saved scene "${name}"` : "Scene saved");
  };
  const sceneSaveBtn = $("scene-save-btn");
  if (sceneSaveBtn) sceneSaveBtn.onclick = saveSceneAction;
  const sceneNameInput = $("scene-name-input");
  if (sceneNameInput) {
    sceneNameInput.onkeydown = (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        saveSceneAction();
      }
    };
  }

  const pushPlaylist = (patch) => {
    const nextPl = {
      enabled: false,
      interval_minutes: 30,
      shuffle: false,
      on_wake: false,
      item_ids: [],
      day_night_enabled: false,
      day_start_hour: 7,
      night_start_hour: 19,
      day_wallpaper_id: null,
      night_wallpaper_id: null,
      ...(state.playlist || {}),
      ...patch,
    };
    state.playlist = nextPl;
    renderScenesModal();
    post("update_playlist", { playlist: nextPl });
  };
  if ($("pl-enabled")) $("pl-enabled").onchange = (e) => pushPlaylist({ enabled: e.target.checked });
  if ($("pl-interval")) $("pl-interval").onchange = (e) => pushPlaylist({ interval_minutes: Number(e.target.value) || 30 });
  if ($("pl-shuffle")) $("pl-shuffle").onchange = (e) => pushPlaylist({ shuffle: e.target.checked });
  if ($("pl-wake")) $("pl-wake").onchange = (e) => pushPlaylist({ on_wake: e.target.checked });
  if ($("pl-folder-pick-btn")) $("pl-folder-pick-btn").onclick = () => post("pick_playlist_folder");
  if ($("pl-folder-clear-btn")) $("pl-folder-clear-btn").onclick = () => post("clear_playlist_folder");
  if ($("pl-next-btn")) $("pl-next-btn").onclick = () => {
    post("next_wallpaper");
    showToast("Switched to next wallpaper");
  };
  if ($("dn-enabled")) $("dn-enabled").onchange = (e) => pushPlaylist({ day_night_enabled: e.target.checked });
  if ($("dn-day-hour")) $("dn-day-hour").onchange = (e) => pushPlaylist({ day_start_hour: Number(e.target.value) });
  if ($("dn-night-hour")) $("dn-night-hour").onchange = (e) => pushPlaylist({ night_start_hour: Number(e.target.value) });
  if ($("dn-day-wp")) $("dn-day-wp").onchange = (e) => pushPlaylist({ day_wallpaper_id: e.target.value || null });
  if ($("dn-night-wp")) $("dn-night-wp").onchange = (e) => pushPlaylist({ night_wallpaper_id: e.target.value || null });

  let shaderRafPending = false;
  const pushShaderParams = (patch) => {
    const next = {
      speed: 1,
      intensity: 1,
      hue_shift: 0,
      sync_accent: false,
      ...(state.settings.shader_params || {}),
      ...patch,
    };
    state.settings.shader_params = next;
    const accBtn = $("shader-accent-btn");
    if (accBtn) accBtn.classList.toggle("active", !!next.sync_accent);
    if (!shaderRafPending) {
      shaderRafPending = true;
      requestAnimationFrame(() => {
        shaderRafPending = false;
        post("update_shader_params", { params: state.settings.shader_params });
      });
    }
  };
  if ($("shader-speed")) $("shader-speed").oninput = (e) => pushShaderParams({ speed: Number(e.target.value) / 100 });
  if ($("shader-intensity")) $("shader-intensity").oninput = (e) => pushShaderParams({ intensity: Number(e.target.value) / 100 });
  if ($("shader-hue")) $("shader-hue").oninput = (e) => pushShaderParams({ hue_shift: Number(e.target.value) / 100 });
  if ($("shader-accent-btn")) {
    $("shader-accent-btn").onclick = () => {
      const cur = state.settings.shader_params || {};
      pushShaderParams({ sync_accent: !cur.sync_accent });
    };
  }
  if ($("shader-clock-btn")) {
    $("shader-clock-btn").onclick = openClockModal;
  }
  if ($("open-clock-studio-btn")) {
    $("open-clock-studio-btn").onclick = openClockModal;
  }
  if ($("clock-close")) $("clock-close").onclick = closeClockModal;
  if ($("clock-backdrop")) $("clock-backdrop").onclick = closeClockModal;

  let clockRafPending = false;
  const pushClock = (patch, immediate = false) => {
    const next = { ...getClockState(), ...patch };
    if (patch.colon_mode !== undefined) {
      next.blink_colon = patch.colon_mode === "pulse" || patch.colon_mode === "tick";
    }
    state.settings.clock = next;
    renderClockSettings();
    if (immediate) {
      post("update_settings", { clock: next });
      return;
    }
    if (!clockRafPending) {
      clockRafPending = true;
      requestAnimationFrame(() => {
        clockRafPending = false;
        post("update_settings", { clock: state.settings.clock });
      });
    }
  };

  if ($("opt-clock-enabled")) $("opt-clock-enabled").onchange = (e) => pushClock({ enabled: e.target.checked }, true);
  if ($("opt-clock-enabled-quick")) $("opt-clock-enabled-quick").onchange = (e) => pushClock({ enabled: e.target.checked }, true);
  if ($("opt-clock-seconds")) $("opt-clock-seconds").onchange = (e) => pushClock({ show_seconds: e.target.checked }, true);
  if ($("opt-clock-lead-zero")) $("opt-clock-lead-zero").onchange = (e) => pushClock({ leading_zero: e.target.checked }, true);
  if ($("opt-clock-plate")) $("opt-clock-plate").onchange = (e) => pushClock({ backing_plate: e.target.checked }, true);
  if ($("opt-clock-sweep")) $("opt-clock-sweep").onchange = (e) => pushClock({ smooth_sweep: e.target.checked }, true);

  document.querySelectorAll(".clock-style-card").forEach((btn) => {
    btn.onclick = () => pushClock({ style: btn.dataset.clockStyle }, true);
  });
  if ($("opt-clock-font")) {
    $("opt-clock-font").onchange = (e) =>
      pushClock({ style: "font", font_family: e.target.value }, true);
  }
  document.querySelectorAll(".clock-weight-opt").forEach((btn) => {
    btn.onclick = () =>
      pushClock({ style: "font", font_weight: Number(btn.dataset.clockWeight) || 300 }, true);
  });
  document.querySelectorAll(".clock-fmt-opt").forEach((btn) => {
    btn.onclick = () => pushClock({ use_24h: btn.dataset.clockFmt === "24h" }, true);
  });
  document.querySelectorAll(".clock-color-opt").forEach((btn) => {
    btn.onclick = () => pushClock({ color: btn.dataset.clockColor }, true);
  });
  const customClockInput = $("opt-clock-custom-color");
  if (customClockInput) {
    customClockInput.oninput = (e) => {
      pushClock({ color: "custom", custom_color: normalizeHexColor(e.target.value) }, false);
    };
    customClockInput.onchange = (e) => {
      pushClock({ color: "custom", custom_color: normalizeHexColor(e.target.value) }, true);
    };
  }
  document.querySelectorAll(".clock-colon-opt").forEach((btn) => {
    btn.onclick = () => pushClock({ colon_mode: btn.dataset.colonMode }, true);
  });
  document.querySelectorAll(".clock-anchor-btn").forEach((btn) => {
    btn.onclick = () =>
      pushClock({ pos_x: Number(btn.dataset.cx), pos_y: Number(btn.dataset.cy) }, true);
  });
  document.querySelectorAll(".clock-preset-btn").forEach((btn) => {
    btn.onclick = () => {
      const p = CLOCK_PRESETS[btn.dataset.clockPreset];
      if (!p) return;
      pushClock({ ...p, enabled: true }, true);
      showToast(`Applied ${btn.textContent} clock preset`);
    };
  });

  // Interactive drag-to-position preview canvas with center snap guides.
  const clockStage = $("clock-stage");
  if (clockStage) {
    const applyStagePos = (clientX, clientY) => {
      const rect = clockStage.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      let px = Math.max(0.05, Math.min(0.95, (clientX - rect.left) / rect.width));
      let py = Math.max(0.05, Math.min(0.95, (clientY - rect.top) / rect.height));
      const snapX = Math.abs(px - 0.5) < 0.022;
      const snapY = Math.abs(py - 0.5) < 0.022;
      if (snapX) px = 0.5;
      if (snapY) py = 0.5;
      if ($("clock-snap-x")) $("clock-snap-x").classList.toggle("hidden", !snapX);
      if ($("clock-snap-y")) $("clock-snap-y").classList.toggle("hidden", !snapY);
      pushClock({ pos_x: px, pos_y: py });
    };
    const endDrag = () => {
      if (!clockDragging) return;
      clockDragging = false;
      if ($("clock-snap-x")) $("clock-snap-x").classList.add("hidden");
      if ($("clock-snap-y")) $("clock-snap-y").classList.add("hidden");
      post("update_settings", { clock: getClockState() });
    };
    clockStage.onpointerdown = (e) => {
      clockDragging = true;
      if (clockStage.setPointerCapture) clockStage.setPointerCapture(e.pointerId);
      applyStagePos(e.clientX, e.clientY);
    };
    clockStage.onpointermove = (e) => {
      if (!clockDragging) return;
      applyStagePos(e.clientX, e.clientY);
    };
    clockStage.onpointerup = endDrag;
    clockStage.onpointercancel = endDrag;
  }

  const bindClockSlider = (id, valId, key, scale = 100, fmt = (v) => `${v}%`) => {
    const el = $(id);
    if (!el) return;
    el.oninput = (e) => {
      const v = Number(e.target.value);
      if ($(valId)) $(valId).textContent = fmt(v);
      pushClock({ [key]: v / scale });
    };
  };
  const fmtSlant = (v) => `${Math.round((Math.atan(v / 100) * 180) / Math.PI)}°`;
  bindClockSlider("opt-clock-size", "val-clock-size", "size", 100);
  bindClockSlider("opt-clock-x", "val-clock-x", "pos_x", 100);
  bindClockSlider("opt-clock-y", "val-clock-y", "pos_y", 100);
  bindClockSlider("opt-clock-opacity", "val-clock-opacity", "opacity", 100);
  bindClockSlider("opt-clock-glow", "val-clock-glow", "glow", 100);
  bindClockSlider("opt-clock-thickness", "val-clock-thickness", "thickness", 100);
  bindClockSlider("opt-clock-spacing", "val-clock-spacing", "spacing", 100);
  bindClockSlider("opt-clock-slant", "val-clock-slant", "slant", 100, fmtSlant);
  bindClockSlider("opt-clock-ghost", "val-clock-ghost", "ghost", 100);

  if ($("clock-reset-btn")) {
    $("clock-reset-btn").onclick = () => {
      const keepEnabled = !!getClockState().enabled;
      pushClock({ ...DEFAULT_CLOCK, enabled: keepEnabled }, true);
      showToast("Clock settings reset");
    };
  }

  $("opt-startup").onchange = (e) => {
    const enabled = e.target.checked;
    state.settings.launch_on_startup = enabled;
    post("update_settings", { launch_on_startup: enabled });
    showToast(enabled ? "Launch on startup enabled" : "Launch on startup disabled");
  };
  $("opt-fullscreen").onchange = (e) => {
    state.settings.pause_on_fullscreen = e.target.checked;
    post("update_settings", { pause_on_fullscreen: e.target.checked });
  };
  if ($("opt-per-mon-fs")) {
    $("opt-per-mon-fs").onchange = (e) => {
      state.settings.per_monitor_fullscreen = e.target.checked;
      post("update_settings", { per_monitor_fullscreen: e.target.checked });
    };
  }
  if ($("opt-hotkeys")) {
    $("opt-hotkeys").onchange = (e) => {
      state.settings.global_hotkeys = e.target.checked;
      post("update_settings", { global_hotkeys: e.target.checked });
      showToast(e.target.checked ? "Global shortcuts enabled" : "Global shortcuts disabled");
    };
  }
  $("opt-battery").onchange = (e) => {
    state.settings.pause_on_battery = e.target.checked;
    post("update_settings", { pause_on_battery: e.target.checked });
  };
  if ($("opt-html-pages")) {
    $("opt-html-pages").onchange = (e) => {
      const on = e.target.checked;
      state.settings.enable_html_pages = on;
      renderGrid();
      renderSettings();
      post("update_settings", { enable_html_pages: on });
      showToast(on ? "Optional HTML Pages enabled" : "HTML Pages disabled — native mode");
    };
  }
  if ($("opt-scene-interactive")) {
    $("opt-scene-interactive").onchange = (e) => {
      state.settings.scene_interactive = e.target.checked;
      renderDock();
      post("update_settings", { scene_interactive: e.target.checked });
    };
  }
  if ($("opt-audio-reactive")) {
    $("opt-audio-reactive").onchange = (e) => {
      state.settings.shader_audio_reactive = e.target.checked;
      post("update_settings", { shader_audio_reactive: e.target.checked });
      showToast(e.target.checked ? "Audio reactivity enabled" : "Audio reactivity disabled");
    };
  }
  if ($("opt-duck-media")) {
    $("opt-duck-media").onchange = (e) => {
      state.settings.duck_on_media = e.target.checked;
      post("update_settings", { duck_on_media: e.target.checked });
      showToast(e.target.checked ? "Media ducking enabled" : "Media ducking disabled");
    };
  }
  $("opt-eco").onchange = (e) => {
    state.settings.eco_mode = e.target.checked;
    renderPlatform();
    post("update_settings", { eco_mode: e.target.checked });
  };
  $("opt-all-monitors").onchange = (e) => {
    state.settings.apply_to_all = e.target.checked;
    renderMonitors();
    syncGridActiveState();
    renderDock();
    post("update_settings", { apply_to_all: e.target.checked });
  };
  $("opt-start-min").onchange = (e) => {
    state.settings.start_minimized = e.target.checked;
    post("update_settings", { start_minimized: e.target.checked });
  };

  $("opt-update-freq").onchange = (e) =>
    post("set_update_frequency", { frequency: e.target.value });
  $("update-check-btn").onclick = () => post("check_updates");
  $("update-download-btn").onclick = () => post("download_update");
  $("update-install-btn").onclick = () => post("install_update");
  $("update-cancel-btn").onclick = () => post("cancel_update");
  $("update-skip-btn").onclick = () => post("skip_update_version");
  $("update-strip-view").onclick = openSettingsModal;
  $("update-strip-skip").onclick = () => post("skip_update_version");

  // Prevent stuck drag overlay when focus leaves or drag cancels externally
  window.addEventListener("blur", () => window.__BLOOM_DRAG__(false));
  document.addEventListener("dragleave", (e) => {
    if (e.relatedTarget === null) {
      window.__BLOOM_DRAG__(false);
    }
  });

  // Keyboard interactions (respecting active text inputs and interactive controls)
  document.addEventListener("keydown", (e) => {
    const key = (e.key || "").toLowerCase();
    const obNode = $("onboarding");
    if (obNode && !obNode.classList.contains("hidden")) {
      if (e.key === "Escape") {
        hideOnboarding();
        post("update_settings", { onboarding_completed: true });
      } else if (e.key === "Enter" && !isInteractiveTarget(e.target)) {
        if (obStep === 0) showObView(1);
        else closeOnboardingAndSave(false);
      } else if (e.key === "ArrowLeft" && obStep === 1) {
        showObView(0);
      }
      return;
    }

    if ((e.ctrlKey || e.metaKey) && key === "f") {
      e.preventDefault();
      if (isSettingsOpen()) {
        closeSettingsModal();
      }
      const search = $("search-input");
      search.focus();
      search.select();
      return;
    }

    if (e.key === "Escape") {
      if (!$("drop-overlay").classList.contains("hidden")) {
        window.__BLOOM_DRAG__(false);
        return;
      }
      if (isClockOpen()) {
        closeClockModal();
        return;
      }
      if (isSettingsOpen()) {
        closeSettingsModal();
        return;
      }
      if (isScenesOpen()) {
        closeScenesModal();
        return;
      }
      const search = $("search-input");
      if (document.activeElement === search) {
        if (search.value) {
          search.value = "";
          query = "";
          renderGrid();
        } else {
          search.blur();
        }
      }
      return;
    }

    if ((e.code === "Space" || e.key === " ") && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (isSettingsOpen() || isInteractiveTarget(e.target)) {
        return;
      }
      if (state.has_live) {
        e.preventDefault();
        state.pause_reason = state.pause_reason === "none" ? "manual" : "none";
        renderStatus();
        renderDock();
        syncMonitorStripState();
        post("toggle_pause");
      }
    } else if (key === "m" && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (isSettingsOpen() || isInteractiveTarget(e.target)) {
        return;
      }
      if (state.has_live) {
        e.preventDefault();
        const nextMuted = !state.settings.muted;
        state.settings.muted = nextMuted;
        renderDock();
        post("update_settings", { muted: nextMuted });
      }
    } else if (key === "g" && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (isSettingsOpen() || isInteractiveTarget(e.target)) {
        return;
      }
      if (state.platform.supports_eco_fps) {
        e.preventDefault();
        const nextEco = !state.settings.eco_mode;
        state.settings.eco_mode = nextEco;
        renderPlatform();
        renderSettings();
        post("update_settings", { eco_mode: nextEco });
      }
    }
  });

  post("ready");
})();
