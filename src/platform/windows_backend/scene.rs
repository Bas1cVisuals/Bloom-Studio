use crate::config::{AppConfig, FitMode};
use crate::platform::windows_backend::{attach_to_desktop, DesktopHost};
use crate::platform::{MonitorInfo, TickOutcome};
use crate::scene_server::{detect_sideload_source, SceneServer, SideloadSource};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::windows::WindowExtWindows;
use tao::window::{Window, WindowBuilder, WindowId};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetParent, GetWindowLongPtrW, SetWindowLongPtrW, WindowFromPoint,
    GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use wry::{WebContext, WebView, WebViewBuilder};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;

const SCENE_INIT_SCRIPT: &str = r#"(function(){
  if (window.__bloomInit) return;
  window.__bloomInit = true;
  var state = { paused: false, muted: true, volume: 0.4, fit: "fill", speed: 1.0 };
  var mediaEls = new Set();
  var audioNodes = [];
  var rafQueue = [];
  var nativeRAF = window.requestAnimationFrame.bind(window);
  var nativeCAF = window.cancelAnimationFrame.bind(window);
  var fakeId = 1;
  var cancelled = new Set();
  var nativeVolDesc = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "volume");
  var nativeMutedDesc = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "muted");
  var hasAudioGraph = false;

  // Guard pointer capture so synthetic desktop pointer events never throw NotFoundError.
  if (window.Element && Element.prototype.setPointerCapture) {
    var origSetCap = Element.prototype.setPointerCapture;
    Element.prototype.setPointerCapture = function(id) {
      try { return origSetCap.call(this, id); } catch (_) {}
    };
  }
  if (window.Element && Element.prototype.releasePointerCapture) {
    var origRelCap = Element.prototype.releasePointerCapture;
    Element.prototype.releasePointerCapture = function(id) {
      try { return origRelCap.call(this, id); } catch (_) {}
    };
  }

  function setRawVol(el, v) {
    var clamped = Math.max(0, Math.min(1, v));
    try {
      if (nativeVolDesc && nativeVolDesc.set) nativeVolDesc.set.call(el, clamped);
      else el.volume = clamped;
    } catch (_) {}
  }

  function setRawMuted(el, m) {
    try {
      if (nativeMutedDesc && nativeMutedDesc.set) nativeMutedDesc.set.call(el, !!m);
      else el.muted = !!m;
    } catch (_) {}
  }

  function applyMedia(el) {
    try {
      // Avoid double attenuation when audio routes through ctx.__bloomMaster gain node.
      var vol = state.muted ? 0 : (hasAudioGraph ? 1.0 : state.volume);
      setRawMuted(el, state.muted);
      setRawVol(el, vol);
      if (state.paused) {
        if (!el.paused) { el.dataset.__bloomWasPlaying = "1"; el.pause(); }
      } else if (el.dataset.__bloomWasPlaying === "1") {
        delete el.dataset.__bloomWasPlaying;
        var p = el.play();
        if (p && p.catch) p.catch(function(){});
      }
    } catch (_) {}
  }

  function applyAudioGraphs() {
    for (var i = 0; i < audioNodes.length; i++) {
      var rec = audioNodes[i];
      try {
        rec.gain.gain.value = state.muted ? 0 : state.volume;
        if (state.paused && rec.ctx.state === "running" && rec.ctx.suspend) rec.ctx.suspend().catch(function(){});
        else if (!state.paused && rec.ctx.state === "suspended" && rec.ctx.resume) rec.ctx.resume().catch(function(){});
      } catch (_) {}
    }
  }

  function findTrackSelect() {
    var el = document.querySelector('#sel-music, select[id*="music" i], select[title*="music" i], select[id*="audio" i]');
    if (el && el.options && el.options.length > 1) return el;
    var all = document.querySelectorAll("select");
    for (var i = 0; i < all.length; i++) {
      var s = all[i];
      for (var j = 0; j < s.options.length; j++) {
        if (String(s.options[j].value).toLowerCase() === "off") return s;
      }
    }
    return null;
  }

  function autoStartTrackIfSilent() {
    if (state.muted || state.paused) return;
    var anyPlaying = false;
    mediaEls.forEach(function(el) { if (!el.paused && !el.ended) anyPlaying = true; });
    if (anyPlaying) return;
    var sel = findTrackSelect();
    if (!sel) return;
    if (String(sel.value).toLowerCase() === "off") {
      for (var i = 0; i < sel.options.length; i++) {
        if (String(sel.options[i].value).toLowerCase() !== "off") {
          sel.selectedIndex = i;
          sel.dispatchEvent(new Event("change", { bubbles: true }));
          break;
        }
      }
    }
  }

  function applyFit() {
    try {
      var el = document.querySelector("canvas, video");
      if (!el) return;
      if (state.fit === "fit") el.style.objectFit = "contain";
      else if (state.fit === "stretch") el.style.objectFit = "fill";
      else el.style.objectFit = "cover";
      if (el.classList) el.classList.toggle("contain", state.fit === "fit");
    } catch (_) {}
  }

  function applyAll() {
    mediaEls.forEach(applyMedia);
    document.querySelectorAll("audio, video").forEach(function(el) {
      mediaEls.add(el);
      applyMedia(el);
    });
    applyAudioGraphs();
    applyFit();
  }

  var origPlay = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function() {
    mediaEls.add(this);
    applyMedia(this);
    if (state.paused) {
      this.dataset.__bloomWasPlaying = "1";
      return Promise.resolve();
    }
    return origPlay.apply(this, arguments);
  };

  // Prevent scene scripts from overriding Bloom Studio's master volume/mute slider.
  if (nativeVolDesc && nativeVolDesc.configurable) {
    Object.defineProperty(HTMLMediaElement.prototype, "volume", {
      get: function() { return nativeVolDesc.get.call(this); },
      set: function(_v) {
        mediaEls.add(this);
        var target = state.muted ? 0 : (hasAudioGraph ? 1.0 : state.volume);
        setRawVol(this, target);
      },
      configurable: true
    });
  }

  var OrigAudio = window.Audio;
  if (OrigAudio) {
    window.Audio = function(src) {
      var a = src === undefined ? new OrigAudio() : new OrigAudio(src);
      mediaEls.add(a);
      applyMedia(a);
      return a;
    };
    window.Audio.prototype = OrigAudio.prototype;
  }

  var origConnect = window.AudioNode && window.AudioNode.prototype.connect;
  if (origConnect) {
    window.AudioNode.prototype.connect = function(dest) {
      try {
        var ctx = this && this.context;
        if (ctx && ctx.__bloomMaster && dest === ctx.destination && this !== ctx.__bloomMaster) {
          var args = Array.prototype.slice.call(arguments);
          args[0] = ctx.__bloomMaster;
          return origConnect.apply(this, args);
        }
      } catch (_) {}
      return origConnect.apply(this, arguments);
    };
  }

  var OrigCtx = window.AudioContext || window.webkitAudioContext;
  if (OrigCtx) {
    var WrappedCtx = function() {
      var ctx = new OrigCtx();
      try {
        var master = ctx.createGain();
        master.gain.value = state.muted ? 0 : state.volume;
        var realDest = ctx.destination;
        master.connect(realDest);
        audioNodes.push({ ctx: ctx, gain: master });
        hasAudioGraph = true;
        Object.defineProperty(ctx, "__bloomMaster", { value: master });
      } catch (_) {}
      return ctx;
    };
    WrappedCtx.prototype = OrigCtx.prototype;
    window.AudioContext = WrappedCtx;
    if (window.webkitAudioContext) window.webkitAudioContext = WrappedCtx;
  }

  window.requestAnimationFrame = function(cb) {
    if (!state.paused) return nativeRAF(cb);
    var id = 1000000 + (fakeId++);
    rafQueue.push({ id: id, cb: cb });
    return id;
  };
  window.cancelAnimationFrame = function(id) {
    if (id >= 1000000) { cancelled.add(id); return; }
    return nativeCAF(id);
  };

  function flushRaf() {
    var pending = rafQueue;
    rafQueue = [];
    for (var i = 0; i < pending.length; i++) {
      var item = pending[i];
      if (!cancelled.has(item.id)) nativeRAF(item.cb);
      else cancelled.delete(item.id);
    }
  }

  function injectCss() {
    try {
      var st = document.createElement("style");
      st.textContent = "html, body { overflow: hidden !important; margin: 0; padding: 0; } #hud { display: none !important; }";
      (document.head || document.documentElement).appendChild(st);
    } catch (_) {}
  }
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", function() { injectCss(); applyAll(); }, { once: true });
  } else {
    injectCss();
    applyAll();
  }

  function dispatchPointer(type, nx, ny, buttons) {
    try {
      var x = nx * window.innerWidth;
      var y = ny * window.innerHeight;
      var target = document.elementFromPoint(x, y) || document.querySelector("canvas") || document.body;
      if (!target) return;
      var init = {
        bubbles: true,
        cancelable: true,
        clientX: x,
        clientY: y,
        screenX: x,
        screenY: y,
        pointerId: 1,
        pointerType: "mouse",
        isPrimary: true,
        button: 0,
        buttons: buttons
      };
      if (type === "dblclick") {
        target.dispatchEvent(new MouseEvent("dblclick", init));
      } else {
        target.dispatchEvent(new PointerEvent(type, init));
        var mType = type === "pointerdown" ? "mousedown" : type === "pointermove" ? "mousemove" : type === "pointerup" ? "mouseup" : null;
        if (mType) target.dispatchEvent(new MouseEvent(mType, init));
        if (type === "pointerup") target.dispatchEvent(new MouseEvent("click", init));
      }
    } catch (_) {}
  }

  window.__bloom = {
    version: "3.0.0",
    audio: [0, 0, 0, 0],
    setPaused: function(p) {
      var next = !!p;
      if (state.paused === next) return;
      state.paused = next;
      applyAll();
      if (!state.paused) flushRaf();
    },
    setMuted: function(m) {
      state.muted = !!m;
      applyAll();
      if (!state.muted) autoStartTrackIfSilent();
    },
    setVolume: function(v) {
      var n = Number(v);
      state.volume = isFinite(n) ? Math.max(0, Math.min(1, n)) : 0.4;
      applyAll();
      if (!state.muted && state.volume > 0.001) autoStartTrackIfSilent();
    },
    setFitMode: function(f) {
      state.fit = (f === "fit" || f === "stretch") ? f : "fill";
      applyFit();
    },
    setSceneSpeed: function(v) {
      var n = Number(v);
      if (!isFinite(n)) return;
      state.speed = Math.max(0, Math.min(2.5, n));
      var rng = document.querySelector('#rng-speed, input[type="range"][id*="speed" i]');
      if (rng) {
        rng.value = String(state.speed);
        rng.dispatchEvent(new Event("input", { bubbles: true }));
        rng.dispatchEvent(new Event("change", { bubbles: true }));
      }
    },
    cycleTrack: function() {
      var sel = findTrackSelect();
      if (!sel || !sel.options || sel.options.length === 0) return;
      var nextIdx = (sel.selectedIndex + 1) % sel.options.length;
      sel.selectedIndex = nextIdx;
      sel.dispatchEvent(new Event("change", { bubbles: true }));
      applyAll();
    },
    dispatchPointer: dispatchPointer,
    setAudio: function(b, m, t, r) {
      this.audio = [b, m, t, r];
      if (typeof window.onBloomAudio === "function") window.onBloomAudio(b, m, t, r);
    }
  };
})();"#;

fn is_desktop_class_name(name: &str) -> bool {
    matches!(
        name,
        "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
    )
}

fn is_cursor_over_desktop(pt: POINT, scene_hwnd: HWND) -> bool {
    unsafe {
        let mut cur = WindowFromPoint(pt);
        if cur.0.is_null() {
            return false;
        }
        for _ in 0..5 {
            if cur == scene_hwnd {
                return true;
            }
            let mut buf = [0u16; 64];
            let len = GetClassNameW(cur, &mut buf) as usize;
            if len > 0 {
                let cls = String::from_utf16_lossy(&buf[..len]);
                if is_desktop_class_name(&cls) {
                    return true;
                }
            }
            let Ok(parent) = GetParent(cur) else {
                break;
            };
            if parent.0.is_null() || parent == cur {
                break;
            }
            cur = parent;
        }
        false
    }
}

pub struct SceneWallpaperPlayer {
    monitor_bounds: (i32, i32, i32, i32),
    source_path: PathBuf,
    hwnd: HWND,
    paused: bool,
    interactive: bool,
    audio_reactive: bool,
    last_audio_push: Instant,
    last_cursor: Option<(i32, i32)>,
    last_move_at: Instant,
    was_down: bool,
    last_up_at: Option<(Instant, i32, i32)>,
    // Drop order matters: WebView must drop before its host Window, and Window before Server.
    webview: WebView,
    _window: Window,
    _web_context: WebContext,
    _server: SceneServer,
}

pub struct SceneOptions {
    pub fit_mode: FitMode,
    pub muted: bool,
    pub volume: f32,
    pub interactive: bool,
    pub audio_reactive: bool,
}

impl SceneWallpaperPlayer {
    pub fn new<T: 'static>(
        target: &EventLoopWindowTarget<T>,
        host: DesktopHost,
        monitor: &MonitorInfo,
        source_path: &Path,
        opts: SceneOptions,
    ) -> Result<Self> {
        let SceneOptions {
            fit_mode,
            muted,
            volume,
            interactive,
            audio_reactive,
        } = opts;
        let (root, entry) = match detect_sideload_source(source_path)? {
            SideloadSource::WebScene { root, entry, .. } => (root, entry),
            SideloadSource::WorkshopVideo { .. } => {
                bail!("Video Workshop folder should be opened as a Video wallpaper.");
            }
            SideloadSource::WallpaperEnginePkg(info) => {
                bail!("{}", crate::scene_server::format_pkg_notice(&info));
            }
        };

        let server = SceneServer::start(&root, &entry)?;
        let allowed_prefix = server.origin_prefix().to_string();

        let window = WindowBuilder::new()
            .with_title("Bloom Scene Host")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_position(LogicalPosition::new(monitor.left as f64, monitor.top as f64))
            .with_inner_size(LogicalSize::new(
                monitor.width.max(1) as f64,
                monitor.height.max(1) as f64,
            ))
            .build(target)
            .context("create scene host window")?;

        let hwnd = HWND(window.hwnd() as _);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (ex | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize,
            );
        }
        attach_to_desktop(hwnd, host, monitor).context("attach scene host window to desktop")?;

        let mut web_context = WebContext::new(Some(AppConfig::data_dir().join("webview-scene")));
        let fit_str = match fit_mode {
            FitMode::Fill => "fill",
            FitMode::Fit => "fit",
            FitMode::Stretch => "stretch",
        };
        let vol_clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.4
        };
        let boot_script = format!(
            "{SCENE_INIT_SCRIPT}\nif (window.__bloom) {{ window.__bloom.setMuted({}); window.__bloom.setVolume({vol_clamped:.3}); window.__bloom.setFitMode('{fit_str}'); }}",
            if muted { "true" } else { "false" }
        );

        let webview = WebViewBuilder::with_web_context(&mut web_context)
            .with_background_color((5, 5, 7, 255))
            .with_devtools(cfg!(debug_assertions))
            .with_additional_browser_args("--autoplay-policy=no-user-gesture-required")
            .with_initialization_script(&boot_script)
            .with_new_window_req_handler(|_| false)
            .with_navigation_handler(move |url| {
                url == "about:blank" || url.starts_with(&allowed_prefix)
            })
            .with_url(server.entry_url())
            .build(&window)
            .context("create scene WebView2 instance")?;

        Ok(Self {
            monitor_bounds: (monitor.left, monitor.top, monitor.width, monitor.height),
            source_path: source_path.to_path_buf(),
            hwnd,
            paused: false,
            interactive,
            audio_reactive,
            last_audio_push: Instant::now(),
            last_cursor: None,
            last_move_at: Instant::now(),
            was_down: false,
            last_up_at: None,
            webview,
            _window: window,
            _web_context: web_context,
            _server: server,
        })
    }

    pub fn window_id(&self) -> WindowId {
        self._window.id()
    }

    pub fn monitor_bounds(&self) -> (i32, i32, i32, i32) {
        self.monitor_bounds
    }

    pub fn source_path(&self) -> PathBuf {
        self.source_path.clone()
    }

    pub fn set_fit_mode(&self, fit_mode: FitMode) {
        let f = match fit_mode {
            FitMode::Fill => "fill",
            FitMode::Fit => "fit",
            FitMode::Stretch => "stretch",
        };
        let _ = self
            .webview
            .evaluate_script(&format!("window.__bloom && window.__bloom.setFitMode('{f}');"));
    }

    pub fn set_audio(&self, muted: bool, volume: f32) {
        let v = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.4
        };
        let _ = self.webview.evaluate_script(&format!(
            "window.__bloom && (window.__bloom.setMuted({}), window.__bloom.setVolume({v:.3}));",
            if muted { "true" } else { "false" }
        ));
    }

    pub fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
        if !interactive && self.was_down {
            self.was_down = false;
            let _ = self.webview.evaluate_script(
                "window.__bloom && window.__bloom.dispatchPointer('pointerup', 0.5, 0.5, 0);",
            );
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        let _ = self.webview.evaluate_script(&format!(
            "window.__bloom && window.__bloom.setPaused({});",
            if paused { "true" } else { "false" }
        ));
    }

    pub fn set_audio_reactive(&mut self, enabled: bool) {
        self.audio_reactive = enabled;
        if !enabled {
            let _ = self
                .webview
                .evaluate_script("window.__bloom && window.__bloom.setAudio(0,0,0,0);");
        }
    }

    pub fn run_control(&self, action: &str, value: Option<f32>) {
        match action {
            "cycle_track" => {
                let _ = self
                    .webview
                    .evaluate_script("window.__bloom && window.__bloom.cycleTrack();");
            }
            "speed" => {
                if let Some(v) = value {
                    let s = if v.is_finite() {
                        v.clamp(0.0, 2.5)
                    } else {
                        1.0
                    };
                    let _ = self.webview.evaluate_script(&format!(
                        "window.__bloom && window.__bloom.setSceneSpeed({s:.3});"
                    ));
                }
            }
            _ => {}
        }
    }

    /// Lightweight zero-hook desktop cursor forwarder (only fires when hovering bare desktop).
    pub fn tick_frame(&mut self) -> TickOutcome {
        if self.paused {
            return TickOutcome::Idle;
        }
        let now = Instant::now();
        if self.audio_reactive && now.duration_since(self.last_audio_push) >= Duration::from_millis(32) {
            self.last_audio_push = now;
            let [b, m, t, r] = crate::platform::windows_backend::sample_audio_bands();
            let _ = self.webview.evaluate_script(&format!(
                "window.__bloom && window.__bloom.setAudio({b:.3},{m:.3},{t:.3},{r:.3});"
            ));
        }
        if !self.interactive {
            return TickOutcome::Idle;
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return TickOutcome::Idle;
        }
        let (left, top, width, height) = self.monitor_bounds;
        if width <= 0 || height <= 0 {
            return TickOutcome::Idle;
        }
        let inside = pt.x >= left && pt.x < left + width && pt.y >= top && pt.y < top + height;
        let down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 };

        if !inside {
            if self.was_down && !down {
                self.was_down = false;
                let _ = self.webview.evaluate_script(
                    "window.__bloom && window.__bloom.dispatchPointer('pointerup', 0.5, 0.5, 0);",
                );
            }
            return TickOutcome::Idle;
        }

        if !is_cursor_over_desktop(pt, self.hwnd) {
            if self.was_down && !down {
                self.was_down = false;
            }
            return TickOutcome::Idle;
        }

        let nx = ((pt.x - left) as f64 / width as f64).clamp(0.0, 1.0);
        let ny = ((pt.y - top) as f64 / height as f64).clamp(0.0, 1.0);

        if down && !self.was_down {
            self.was_down = true;
            let _ = self.webview.evaluate_script(&format!(
                "window.__bloom && window.__bloom.dispatchPointer('pointerdown', {nx:.5}, {ny:.5}, 1);"
            ));
            self.last_cursor = Some((pt.x, pt.y));
            return TickOutcome::Presented;
        }

        if !down && self.was_down {
            self.was_down = false;
            let _ = self.webview.evaluate_script(&format!(
                "window.__bloom && window.__bloom.dispatchPointer('pointerup', {nx:.5}, {ny:.5}, 0);"
            ));
            let is_dbl = self.last_up_at.is_some_and(|(t, lx, ly)| {
                now.duration_since(t) <= Duration::from_millis(400)
                    && (pt.x - lx).abs() <= 10
                    && (pt.y - ly).abs() <= 10
            });
            if is_dbl {
                self.last_up_at = None;
                let _ = self.webview.evaluate_script(&format!(
                    "window.__bloom && window.__bloom.dispatchPointer('dblclick', {nx:.5}, {ny:.5}, 0);"
                ));
            } else {
                self.last_up_at = Some((now, pt.x, pt.y));
            }
            return TickOutcome::Presented;
        }

        let moved = self
            .last_cursor
            .is_none_or(|(lx, ly)| (pt.x - lx).abs() >= 2 || (pt.y - ly).abs() >= 2);
        if moved && now.duration_since(self.last_move_at) >= Duration::from_millis(32) {
            self.last_move_at = now;
            self.last_cursor = Some((pt.x, pt.y));
            let btns = if down { 1 } else { 0 };
            let _ = self.webview.evaluate_script(&format!(
                "window.__bloom && window.__bloom.dispatchPointer('pointermove', {nx:.5}, {ny:.5}, {btns});"
            ));
        }

        TickOutcome::Idle
    }
}
