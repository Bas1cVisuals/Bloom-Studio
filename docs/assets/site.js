(() => {
  const MOODS = ["obsidian", "abyss", "midnight", "prism", "dusk", "rose"];
  const COSMIC_ITEMS = [
    { id: "01_crimson_supernova", name: "Crimson Supernova", src: "assets/cosmic/01_crimson_supernova_preview.jpg" },
    { id: "02_emerald_veil", name: "Emerald Veil", src: "assets/cosmic/02_emerald_veil_preview.jpg" },
    { id: "03_gargantua_horizon", name: "Gargantua Horizon", src: "assets/cosmic/03_gargantua_horizon_preview.jpg" },
    { id: "04_andromeda_spiral", name: "Andromeda Spiral", src: "assets/cosmic/04_andromeda_spiral_preview.jpg" },
    { id: "05_ice_cathedral", name: "Ice Cathedral", src: "assets/cosmic/05_ice_cathedral_preview.jpg" },
    { id: "06_einstein_ring", name: "Einstein Ring", src: "assets/cosmic/06_einstein_ring_preview.jpg" },
    { id: "07_amber_singularity", name: "Amber Singularity", src: "assets/cosmic/07_amber_singularity_preview.jpg" },
    { id: "08_cosmic_nebula", name: "Cosmic Nebula", src: "assets/cosmic/08_cosmic_nebula_preview.jpg" },
  ];

  // Live Studio Mood & Theme Switcher (persisted per browser)
  const root = document.documentElement;
  const MOOD_KEY = "bloom_site_mood";
  const THEME_KEY = "bloom_site_theme";
  const savedMood = (() => { try { return localStorage.getItem(MOOD_KEY); } catch { return null; } })();
  const savedTheme = (() => { try { return localStorage.getItem(THEME_KEY); } catch { return null; } })();
  if (savedMood && MOODS.includes(savedMood)) {
    root.setAttribute("data-mood", savedMood);
    document.querySelectorAll(".mood-dot[data-mood]").forEach((b) => b.classList.toggle("active", b.dataset.mood === savedMood));
  }
  if (savedTheme === "light" || savedTheme === "dark") {
    root.setAttribute("data-theme", savedTheme);
  }
  document.querySelectorAll(".mood-dot[data-mood]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const m = btn.dataset.mood;
      if (!MOODS.includes(m)) return;
      root.setAttribute("data-mood", m);
      try { localStorage.setItem(MOOD_KEY, m); } catch {}
      document.querySelectorAll(".mood-dot[data-mood]").forEach((b) => b.classList.toggle("active", b === btn));
    });
  });

  const themeBtn = document.getElementById("siteThemeToggle");
  const syncThemeLabel = () => {
    if (!themeBtn) return;
    themeBtn.textContent = root.getAttribute("data-theme") === "light" ? "Dark" : "Light";
  };
  if (themeBtn) {
    themeBtn.addEventListener("click", () => {
      const next = root.getAttribute("data-theme") === "light" ? "dark" : "light";
      root.setAttribute("data-theme", next);
      try { localStorage.setItem(THEME_KEY, next); } catch {}
      syncThemeLabel();
    });
    syncThemeLabel();
  }

  // Interactive Live Studio Showcase Switcher
  const simHeroImg = document.getElementById("simHeroImg");
  const simHeroTitle = document.getElementById("simHeroTitle");
  const simDisp1Img = document.getElementById("simDisp1Img");
  const simDisp1Wp = document.getElementById("simDisp1Wp");
  const simDisp2Img = document.getElementById("simDisp2Img");
  const simDisp2Wp = document.getElementById("simDisp2Wp");
  const simEcoBtn = document.getElementById("simEcoBtn");
  const simSyncBtn = document.getElementById("simSyncBtn");
  const simStatus = document.getElementById("simStatusText");

  let simSynced = true;
  let simEco = false;

  document.querySelectorAll(".sim-thumb-btn[data-sim-idx]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const idx = Number(btn.dataset.simIdx) || 0;
      const item = COSMIC_ITEMS[idx] || COSMIC_ITEMS[0];
      document.querySelectorAll(".sim-thumb-btn").forEach((b) => b.classList.toggle("active", b === btn));
      if (simHeroImg) simHeroImg.src = item.src;
      if (simHeroTitle) simHeroTitle.textContent = item.name;
      if (simDisp1Img) simDisp1Img.src = item.src;
      if (simDisp1Wp) simDisp1Wp.textContent = item.name;
      if (simSynced) {
        if (simDisp2Img) simDisp2Img.src = item.src;
        if (simDisp2Wp) simDisp2Wp.textContent = item.name;
      }
    });
  });

  if (simEcoBtn) {
    simEcoBtn.addEventListener("click", () => {
      simEco = !simEco;
      simEcoBtn.classList.toggle("active", simEco);
      simEcoBtn.textContent = simEco ? "Eco · 30 FPS" : "Eco";
      if (simStatus) simStatus.textContent = simEco ? "Eco · 30 FPS" : "Live · Playing";
    });
  }
  if (simSyncBtn) {
    simSyncBtn.addEventListener("click", () => {
      simSynced = !simSynced;
      simSyncBtn.classList.toggle("active", simSynced);
      simSyncBtn.textContent = simSynced ? "Sync All: On" : "Per Display";
      if (simSynced && simDisp1Img && simDisp2Img) {
        simDisp2Img.src = simDisp1Img.src;
        simDisp2Wp.textContent = simDisp1Wp.textContent;
      } else if (simDisp2Img && simDisp2Wp) {
        simDisp2Img.src = COSMIC_ITEMS[0].src;
        simDisp2Wp.textContent = COSMIC_ITEMS[0].name;
      }
    });
  }

  // Watermarked Lightbox
  const lb = document.getElementById("cosmicLb");
  const lbImg = document.getElementById("lbImg");
  const lbTitle = document.getElementById("lbTitle");
  const lbClose = document.getElementById("lbClose");
  const closeLb = () => lb?.classList.remove("open");

  document.querySelectorAll(".cosmic-card[data-cosmic-src]").forEach((card) => {
    card.addEventListener("click", () => {
      if (!lb || !lbImg || !lbTitle) return;
      lbImg.src = card.dataset.cosmicSrc;
      lbTitle.textContent = card.dataset.cosmicName || "Preview";
      lb.classList.add("open");
    });
    card.addEventListener("contextmenu", (e) => e.preventDefault());
  });
  lbClose?.addEventListener("click", closeLb);
  lb?.addEventListener("click", (e) => { if (e.target === lb) closeLb(); });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeLb(); });

  // Privacy-friendly YouTube Launch Trailer Facade
  const videoFacade = document.getElementById("videoFacade");
  if (videoFacade) {
    const loadVideo = () => {
      if (videoFacade.dataset.loaded) return;
      videoFacade.dataset.loaded = "1";
      videoFacade.style.cursor = "default";
      videoFacade.innerHTML = `<iframe src="https://www.youtube-nocookie.com/embed/nFUUwWm1064?autoplay=1&rel=0" title="Bloom Live Wallpaper Studio Launch Trailer" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture; web-share" allowfullscreen></iframe>`;
    };
    videoFacade.addEventListener("click", loadVideo);
    videoFacade.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); loadVideo(); }
    });
  }

  // Minimal Opening Bumper (shown once per session, click or Esc to skip)
  const intro = document.getElementById("introSplash");
  if (intro) {
    const INTRO_KEY = "bloom_intro_seen";
    const prefersReduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const alreadySeen = (() => { try { return sessionStorage.getItem(INTRO_KEY) === "1"; } catch { return false; } })();
    const hideIntro = () => {
      if (intro.classList.contains("done")) return;
      try { sessionStorage.setItem(INTRO_KEY, "1"); } catch {}
      intro.classList.add("done");
      setTimeout(() => intro.remove(), 660);
    };
    if (prefersReduced || alreadySeen) {
      intro.remove();
    } else {
      const t = setTimeout(hideIntro, 950);
      intro.addEventListener("click", () => { clearTimeout(t); hideIntro(); });
      document.addEventListener("keydown", (e) => {
        if (e.key === "Escape") { clearTimeout(t); hideIntro(); }
      }, { once: true });
    }
  }

  // Scroll-to-Top Floating Button + Progress Ring
  const scrollBtn = document.getElementById("scrollTopBtn");
  const ringFill = document.getElementById("scrollRingFill");
  if (scrollBtn) {
    const CIRC = 2 * Math.PI * 19; // r=19 => ~119.38
    let ticking = false;
    const updateScroll = () => {
      ticking = false;
      const y = window.scrollY || document.documentElement.scrollTop || 0;
      const max = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
      const frac = Math.min(1, Math.max(0, y / max));
      scrollBtn.classList.toggle("visible", y > 320);
      if (ringFill) {
        ringFill.style.strokeDasharray = `${CIRC.toFixed(2)}`;
        ringFill.style.strokeDashoffset = `${(CIRC * (1 - frac)).toFixed(2)}`;
      }
    };
    window.addEventListener("scroll", () => {
      if (!ticking) { ticking = true; requestAnimationFrame(updateScroll); }
    }, { passive: true });
    scrollBtn.addEventListener("click", () => {
      window.scrollTo({ top: 0, behavior: "smooth" });
    });
    updateScroll();
  }

  // Scroll Reveal Observer
  const reveals = document.querySelectorAll(".reveal");
  if ("IntersectionObserver" in window && reveals.length > 0) {
    const io = new IntersectionObserver((entries) => {
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          entry.target.classList.add("in");
          io.unobserve(entry.target);
        }
      });
    }, { threshold: 0.08 });
    reveals.forEach((el) => io.observe(el));
  } else {
    reveals.forEach((el) => el.classList.add("in"));
  }

  // Automatic OS / Architecture Detection + Cached Live GitHub Releases Sync
  const fmtMb = (b) => `${(b / 1048576).toFixed(1)} MB`;
  const PLATFORMS = {
    "win-x64": { label: "Windows (x64)", instLabel: "Windows Installer (x64)", portLabel: "Portable EXE", instRe: /BloomStudio-Setup-x86_64\.exe$/i, portRe: /Bloom-Studio-windows-x86_64\.exe$/i },
    "win-arm64": { label: "Windows (ARM64)", instLabel: "Windows Installer (ARM64)", portLabel: "Portable EXE", instRe: /BloomStudio-Setup-arm64\.exe$/i, portRe: /Bloom-Studio-windows-arm64\.exe$/i },
    "linux-x64": { label: "Linux (x86_64)", instLabel: "Linux .deb (amd64)", portLabel: "Linux .tar.gz", instRe: /_amd64\.deb$/i, portRe: /linux-x86_64\.tar\.gz$/i },
    "linux-arm64": { label: "Linux (ARM64)", instLabel: "Linux .deb (arm64)", portLabel: "Linux .tar.gz", instRe: /_arm64\.deb$/i, portRe: /linux-arm64\.tar\.gz$/i },
    "mac-arm64": { label: "macOS (Apple Silicon)", instLabel: "macOS .dmg (ARM64)", portLabel: "macOS .tar.gz", instRe: /macOS-arm64\.dmg$/i, portRe: /macos-arm64\.tar\.gz$/i },
  };

  async function detectPlatform() {
    const ua = (navigator.userAgent || "").toLowerCase();
    let arch = "";
    let plat = "";
    try {
      if (navigator.userAgentData?.getHighEntropyValues) {
        const hi = await navigator.userAgentData.getHighEntropyValues(["architecture", "platform"]);
        arch = (hi.architecture || "").toLowerCase();
        plat = (hi.platform || "").toLowerCase();
      }
    } catch {}
    const isArm = /arm|aarch64/.test(arch) || /aarch64|arm64/.test(ua);
    if (plat.includes("mac") || ua.includes("mac os")) return "mac-arm64";
    if (plat.includes("linux") || (ua.includes("linux") && !ua.includes("android"))) {
      return isArm ? "linux-arm64" : "linux-x64";
    }
    return isArm ? "win-arm64" : "win-x64";
  }

  async function fetchJsonCached(key, url, ttlMs) {
    try {
      const raw = sessionStorage.getItem(key);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (parsed && Date.now() - parsed.t < ttlMs) return parsed.d;
      }
    } catch {}
    const res = await fetch(url, { headers: { Accept: "application/vnd.github+json" } });
    if (!res.ok) return null;
    const data = await res.json();
    try { sessionStorage.setItem(key, JSON.stringify({ t: Date.now(), d: data })); } catch {}
    return data;
  }

  function applyRelease(platKey, rel) {
    const meta = PLATFORMS[platKey] || PLATFORMS["win-x64"];
    const hint = document.getElementById("detectedHint");
    if (hint) hint.textContent = `Detected: ${meta.label}`;
    document.querySelectorAll(`tr[data-plat="${platKey}"]`).forEach((row) => row.classList.add("is-detected"));

    const setupBtn = document.getElementById("setupBtn");
    const portBtn = document.getElementById("portableBtn");
    if (setupBtn) setupBtn.textContent = `Download ${meta.instLabel}`;
    if (portBtn) portBtn.textContent = meta.portLabel;

    const assets = rel && Array.isArray(rel.assets) ? rel.assets : [];
    if (rel?.tag_name) {
      ["navVer", "dlVer", "statVer", "badgeVer"].forEach((id) => {
        const el = document.getElementById(id);
        if (el) el.textContent = rel.tag_name;
      });
    }

    Object.entries(PLATFORMS).forEach(([k, p]) => {
      const inst = assets.find((a) => p.instRe.test(a.name || ""));
      const port = assets.find((a) => p.portRe.test(a.name || ""));
      const instEl = document.getElementById(`dl-${k}-inst`);
      const portEl = document.getElementById(`dl-${k}-port`);
      if (inst && instEl && inst.browser_download_url) {
        instEl.href = inst.browser_download_url;
        instEl.textContent = `${inst.name} (${fmtMb(inst.size || 0)})`;
      }
      if (port && portEl && port.browser_download_url) {
        portEl.href = port.browser_download_url;
        portEl.textContent = `${port.name} (${fmtMb(port.size || 0)})`;
      }
    });

    const pInst = assets.find((a) => meta.instRe.test(a.name || ""));
    const pPort = assets.find((a) => meta.portRe.test(a.name || ""));
    const verTag = rel?.tag_name ? `${rel.tag_name} ` : "";
    if (setupBtn) {
      if (pInst?.browser_download_url) {
        setupBtn.href = pInst.browser_download_url;
        setupBtn.textContent = `Download ${verTag}${meta.instLabel} (${fmtMb(pInst.size || 0)})`;
      } else {
        const fb = document.getElementById(`dl-${platKey}-inst`);
        if (fb) setupBtn.href = fb.href;
      }
    }
    if (portBtn) {
      if (pPort?.browser_download_url) {
        portBtn.href = pPort.browser_download_url;
        portBtn.textContent = `${meta.portLabel} (${fmtMb(pPort.size || 0)})`;
      } else {
        const fb = document.getElementById(`dl-${platKey}-port`);
        if (fb) portBtn.href = fb.href;
      }
    }
  }

  if (document.getElementById("setupBtn")) {
    detectPlatform().then((platKey) => {
      applyRelease(platKey, null);

      fetchJsonCached(
        "bloom_latest_rel",
        "https://api.github.com/repos/Bas1cVisuals/Bloom-Studio/releases/latest",
        10 * 60 * 1000
      )
        .then((rel) => { if (rel) applyRelease(platKey, rel); })
        .catch(() => {});

      fetchJsonCached("bloom_repo_meta", "https://api.github.com/repos/Bas1cVisuals/Bloom-Studio", 15 * 60 * 1000)
        .then((repo) => {
          const st = document.getElementById("statStars");
          if (st && typeof repo?.stargazers_count === "number") st.textContent = repo.stargazers_count.toLocaleString();
        })
        .catch(() => {});

      fetchJsonCached("bloom_all_rels", "https://api.github.com/repos/Bas1cVisuals/Bloom-Studio/releases?per_page=30", 15 * 60 * 1000)
        .then((rels) => {
          const dl = document.getElementById("statDownloads");
          if (dl && Array.isArray(rels)) {
            const total = rels.reduce((sum, r) => sum + (r.assets || []).reduce((s, a) => s + (a.download_count || 0), 0), 0);
            dl.textContent = total.toLocaleString();
          }
        })
        .catch(() => {});

      fetchJsonCached(
        "bloom_cosmic_rel",
        "https://api.github.com/repos/Bas1cVisuals/Bloom-Studio/releases/tags/cosmic-pack-v1",
        30 * 60 * 1000
      )
        .then((cosmic) => {
          if (!cosmic || !Array.isArray(cosmic.assets)) return;
          const parts = ["1k", "2k", "4k"]
            .map((t) => {
              const a = cosmic.assets.find((x) => (x.name || "").toLowerCase() === `cosmic-${t}.bpk`);
              return a ? `${t.toUpperCase()} (${fmtMb(a.size || 0)})` : null;
            })
            .filter(Boolean);
          if (parts.length > 0) {
            const msg = `Live in-app Cosmic Packs: ${parts.join(" · ")}. Encrypted and cached separately offline.`;
            const el = document.getElementById("cosmicPacksMeta");
            const sub = document.getElementById("cosmicSubMeta");
            if (el) el.textContent = msg;
            if (sub) sub.textContent = `${parts.join(" · ")}. Watermarked previews below; full video stays decrypted in RAM only.`;
          }
        })
        .catch(() => {});
    });
  }

  // Shared UPI Donation Controller (index.html + donate.html)
  const UPI_ID = "riteshbera@kotakbank";
  const UPI_NAME = "Ritesh Bera";
  let upiAmt = 100;
  const upiPayBtn = document.getElementById("upiPayBtn") || document.getElementById("payBtn");
  const upiBigAmt = document.getElementById("bigAmt");
  const upiCustom = document.getElementById("upiCustom") || document.getElementById("customAmt");
  const upiCopyBtn = document.getElementById("upiCopyBtn") || document.getElementById("copyBtn");
  const upiQrToggle = document.getElementById("upiQrToggle") || document.getElementById("qrToggle");
  const upiQrBox = document.getElementById("upiQrBox") || document.getElementById("qrWrap");
  const upiQrImg = document.getElementById("upiQrImg") || document.getElementById("qrImg");

  function updateUpiUi() {
    const amt = Math.max(1, Math.round(Number(upiAmt) || 100));
    const uri = `upi://pay?pa=${encodeURIComponent(UPI_ID)}&pn=${encodeURIComponent(UPI_NAME)}&am=${amt}&cu=INR&tn=${encodeURIComponent("Bloom Studio")}`;
    if (upiBigAmt) upiBigAmt.textContent = `₹${amt}`;
    if (upiPayBtn) {
      upiPayBtn.href = uri;
      upiPayBtn.textContent = `Open UPI App & Pay ₹${amt}`;
    }
    const qrVisible = upiQrBox && (upiQrBox.classList.contains("open") || (!upiQrBox.hasAttribute("hidden") && upiQrBox.id === "qrWrap"));
    if (qrVisible && upiQrImg) {
      upiQrImg.src = `https://api.qrserver.com/v1/create-qr-code/?size=220x220&data=${encodeURIComponent(uri)}`;
    }
  }

  document.querySelectorAll(".upi-amt, .amt").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll(".upi-amt, .amt").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      upiAmt = Number(btn.getAttribute("data-amt")) || 100;
      if (upiCustom) upiCustom.value = "";
      updateUpiUi();
    });
  });
  upiCustom?.addEventListener("input", () => {
    const val = Number(upiCustom.value);
    if (val >= 1) {
      document.querySelectorAll(".upi-amt, .amt").forEach((b) => b.classList.remove("active"));
      upiAmt = Math.round(val);
      updateUpiUi();
    }
  });
  upiCopyBtn?.addEventListener("click", () => {
    navigator.clipboard?.writeText(UPI_ID).then(() => {
      upiCopyBtn.textContent = "Copied!";
      setTimeout(() => { upiCopyBtn.textContent = "Copy"; }, 1800);
    }).catch(() => {});
  });
  upiQrToggle?.addEventListener("click", () => {
    if (!upiQrBox) return;
    if (upiQrBox.id === "qrWrap") {
      const hidden = upiQrBox.hasAttribute("hidden");
      if (hidden) { upiQrBox.removeAttribute("hidden"); upiQrBox.classList.add("open"); updateUpiUi(); }
      else { upiQrBox.setAttribute("hidden", ""); upiQrBox.classList.remove("open"); }
      upiQrToggle.textContent = hidden ? "Hide QR Code" : "Show QR Code";
    } else {
      const open = upiQrBox.classList.toggle("open");
      upiQrToggle.textContent = open ? "Hide QR Code" : "Show QR Code";
      if (open) updateUpiUi();
    }
  });

  // Dismissible Floating Support Popup
  const supPop = document.getElementById("supportPopup");
  const supKey = "bloom_sup_pop_dismissed_v1";
  const dismissPop = () => {
    supPop?.setAttribute("hidden", "");
    try { localStorage.setItem(supKey, "1"); } catch {}
  };
  if (supPop && !localStorage.getItem(supKey)) {
    setTimeout(() => supPop.removeAttribute("hidden"), 7000);
  }
  document.getElementById("supPopClose")?.addEventListener("click", dismissPop);
  document.getElementById("supPopNo")?.addEventListener("click", dismissPop);
  document.getElementById("supPopCopy")?.addEventListener("click", (e) => {
    const b = e.currentTarget;
    navigator.clipboard?.writeText(UPI_ID).then(() => {
      b.textContent = "Copied!";
      setTimeout(() => { b.textContent = "Copy"; }, 1800);
    }).catch(() => {});
  });

  // AdSense / House Sponsor Slots
  const cfg = window.BLOOM_ADS || { enabled: false };
  document.querySelectorAll(".ad-slot[data-slot]").forEach((el) => {
    const meta = (cfg.slots && cfg.slots[el.getAttribute("data-slot")]) || {};
    if (cfg.enabled && cfg.publisherId && !cfg.publisherId.includes("0000000000000000")) {
      if (!document.getElementById("adsense-sdk")) {
        const s = document.createElement("script");
        s.id = "adsense-sdk";
        s.async = true;
        s.crossOrigin = "anonymous";
        s.src = `https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=${encodeURIComponent(cfg.publisherId)}`;
        document.head.appendChild(s);
      }
      el.innerHTML = "";
      const ins = document.createElement("ins");
      ins.className = "adsbygoogle";
      ins.style.display = "block";
      ins.style.width = "100%";
      ins.setAttribute("data-ad-client", cfg.publisherId);
      ins.setAttribute("data-ad-slot", meta.id || "");
      ins.setAttribute("data-ad-format", "auto");
      ins.setAttribute("data-full-width-responsive", "true");
      el.appendChild(ins);
      try { (window.adsbygoogle = window.adsbygoogle || []).push({}); } catch {}
    } else {
      const url = (cfg.support && cfg.support.patreon) || "https://www.patreon.com/RiteshBera";
      el.innerHTML = "";
      const lbl = document.createElement("div"); lbl.className = "ad-lbl"; lbl.textContent = meta.label || "Support";
      const row = document.createElement("div"); row.className = "ad-row";
      const span = document.createElement("span"); span.textContent = meta.houseTitle || "Keep Bloom Studio free and open source.";
      const a = document.createElement("a"); a.href = url; a.target = "_blank"; a.rel = "noopener noreferrer sponsored"; a.className = "btn btn-sm btn-sponsor"; a.textContent = meta.houseCta || "Support on Patreon";
      row.append(span, a);
      el.append(lbl, row);
    }
  });
})();
