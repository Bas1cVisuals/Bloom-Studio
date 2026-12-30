<p align="center">
  <img src=".github/assets/banner.svg" alt="Bloom Live Wallpaper Studio Banner" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/Bas1cVisuals/Bloom-Studio/ci.yml?branch=main&style=for-the-badge&label=CI&color=22c55e&labelColor=18181b" alt="CI Status" />
  </a>
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest">
    <img src="https://img.shields.io/github/v/release/Bas1cVisuals/Bloom-Studio?style=for-the-badge&label=Release&color=e4e4e7&labelColor=18181b" alt="Latest Release" />
  </a>
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/releases">
    <img src="https://img.shields.io/github/downloads/Bas1cVisuals/Bloom-Studio/total?style=for-the-badge&label=Downloads&color=d4d4d8&labelColor=18181b" alt="Total Downloads" />
  </a>
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/stargazers">
    <img src="https://img.shields.io/github/stars/Bas1cVisuals/Bloom-Studio?style=for-the-badge&label=Stars&color=f4f4f5&labelColor=18181b" alt="GitHub Stars" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/Bas1cVisuals/Bloom-Studio?style=for-the-badge&label=License&color=f4f4f5&labelColor=18181b" alt="License" />
  </a>
  <a href="https://www.patreon.com/RiteshBera">
    <img src="https://img.shields.io/badge/Patreon-Support-FF424D?style=for-the-badge&logo=patreon&logoColor=white&labelColor=18181b" alt="Support on Patreon" />
  </a>
</p>

<p align="center">
  <strong>A native desktop wallpaper engine that gets out of your way.</strong><br/>
  <strong>~2.56 MB Rust engine</strong> for Windows, Linux, and macOS — with a hardware-accelerated multi-monitor pipeline, sideloaded native <code>.pkg</code> scene rendering, 12 D3D11 HLSL shaders, an interactive <code>.ripple.json</code> living-pond engine, Universal Clock Studio, and an <strong>on-demand WebView2 UI</strong> that unloads when you close it to the tray.
</p>

<p align="center">
  <a href="https://bloomstudio.bas1cvisuals.online/"><strong>Website</strong></a> ·
  <a href="#whats-new-in-bloom-studio-v311"><strong>v3.1.1</strong></a> ·
  <a href="#download--install"><strong>Download</strong></a> ·
  <a href="#features"><strong>Features</strong></a> ·
  <a href="#how-it-works"><strong>Architecture</strong></a> ·
  <a href="#roadmap"><strong>Roadmap</strong></a> ·
  <a href="https://www.patreon.com/RiteshBera"><strong>Support</strong></a> ·
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/discussions"><strong>Discussions</strong></a>
</p>

---

## What's New in Bloom Studio v3.1.1

> **Release `v3.1.1`** (`~2.56 MB` Windows x64 — hotfixes, performance upgrades, new shader/ripple engine & full cross-platform audit). Zero `.pkg` archives or third-party artwork are bundled — bring your own sideloaded files and keep the engine tiny and legal.

### Highlights & Hotfixes
- **High-Hz Frame Pacing & Smoothness:** Switched Windows pacing to `CreateWaitableTimerExW` (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`) capped per monitor refresh rate (up to `120 Hz`, no burst catch-up ticks, `0%` CPU when parked) with `D3D11_USAGE_DYNAMIC` (`Map(WRITE_DISCARD)`) constant buffers.
- **Native `.pkg` Engine Upgrades (Sideload-Only):** Added generic `MDLS0004` GPU bone skinning & cloth/hair spring solver (`pkg_bones.rs`, static rest-mesh fallback on malformed rigs, zero heap allocs/frame), exact 19-string physics sweep (`pkg_physics.rs`), modularized renderer/preview (`pkg_player.rs`, `pkg_preview.rs`), particle foundation (`pkg_particles.rs`), and expanded in-memory audio (`pkg_audio.rs`). Measured dual-display CPU dropped ~40% (`23–30%` → `~14%` of one core) and RAM dropped `56.4` → `42.8 MB` in live benchmarks.
- **Interactive Water-Ripple & Living-Pond Engine (`.ripple.json`):** New pure-Rust D3D11 2-pass renderer (`ripple_player.rs`) that turns any local artwork into a living pond — up to 12 expanding concentric ripples, caustics, smooth Catmull-Rom swimming sprite loops (S-curve tail wave, 5-tap blurred underwater shadows, crest glints, tap-to-scatter), spring-driven floating lily pads/lotus blooms/aquatic plants (`pad`, `lotus`, `bud`, `plant`), bare-desktop mouse tap/glide, and WASAPI audio-reactive bass ripples. Pinned `ripple_*` cards stay protected under **Shaders** with no `×` delete button.
- **Clock Studio Custom Hex Color & Speedups:** Added a zero-stroke native `<input type="color">` picker + uppercase hex readout with perceptual auto-contrast (`u_clock_rgb`), rAF-throttled live updates, cached RTV, and tight bounding-box early-out.
- **Mouse On/Off Gating:** Always-visible **Mouse interaction** setting + top-bar **`Mouse On` / `Mouse Off`** toggle across Packages, Shaders, and HTML Pages. Skips `GetCursorPos` completely when Off and gates hover to bare desktop only (`150 ms` cached `WindowFromPoint`).
- **macOS `.dmg` & Cross-Platform CI Fix:** Fixed a typo (`BoomStudio` → `BloomStudio`) in `.github/workflows/release.yml` that silently dropped the macOS `.dmg` from earlier releases, enforced `if-no-files-found: error` across all release artifact uploads, added `LSMinimumSystemVersion` (`12.0`), cleaned up non-Windows warnings/clippy lints, and enabled `macos-arm64` in CI on every push and PR.

---

## Previously in `v3.1.0` & `v3.0.0` (Zero-Stroke Overhaul)

> Builds on `v3.0.0`'s Zero-Stroke rebuild and `v3.1.0`'s native `.pkg` D3D11 renderer, Universal Clock Studio (split side-by-side preview + scrollable controls), live RAM/VRAM telemetry, and interactive **How It Works** setup guide. *(Optional `HTML Pages` WebView2 mode stays OFF by default.)*

I'm going to be blunt about why there's a big `v3.0` overhaul in the first place: **`v2.2.x` worked, but living with it every day surfaced a bunch of genuinely annoying flaws.** Instead of stacking patches on top of a clunky UI, I tore the interface and parts of the state layer down and rebuilt them properly.

### What Actually Bugged Me in `v2.2.x` (and What's Fixed in `v3.0`)

- **Switching wallpapers felt sluggish and flickery.** Every click was running a synchronous `sync_all()` disk write straight on the UI thread, tearing down and rebuilding the entire wallpaper grid and monitor strip, re-fetching vault thumbnails with `no-store`, and even firing `trim_memory()` *while the Studio window was still open* (causing micro-stutter from paging).
  - **Fixed in `v3.0`:** Config saves now run on a coalescing background atomic writer thread (`flush_async_saves()` on exit/close/restart), thumbnails cache privately for an hour (`max-age=3600`), grid/monitor updates diff `.active` states in place with zero teardown, clicks and shortcuts (`Space` / `M` / `G`) feel instant with 0 ms optimistic updates, and `trim_memory()` waits until you actually close the window to tray (or press **Trim RAM** yourself).
- **The UI felt boxed-in and noisy.** Too many wireframe borders, harsh native gray Windows scrollbars with arrow buttons, mismatched corner radii, and backdrop blurs that didn't earn their GPU cost.
  - **Fixed in `v3.0`:** Rebuilt from scratch as a **Zero-Stroke tonal UI** — no strokes, no CSS blurs at all. Depth comes purely from layered Obsidian (`#08080a` / `#111115` / `#18181e`) and Ceramic (`#f3f3f6` / `#ffffff` / `#e9e9ef`) surfaces with concentric corners (`24 → 20 → 14 → 10 → pill`), custom thin floating scrollbars, bespoke inline SVG icons, cleaner slider/dropdown controls, sleek `Cosmic` sparkle pills, and a subtle floating toast notification bar.
- **Theme switching looked muddy & accents felt slapped on.** Flipping between Dark and Light washed through gray, and the Monochrome swatch looked awkward.
  - **Fixed in `v3.0`:** Added 5 harmonized accents (**Teal**, **Mono**, **Indigo**, **Amber**, **Rose**) in a recessed pill swatch tray that tints toggles, dots, tier pills, and active rings together — plus an instant `theme-swap` class so Dark ↔ Light switches crisply with zero muddy fade.
- **First launch took control away from you.** Opening a fresh install auto-applied a Cosmic wallpaper you never asked for, and `should_start_minimized()` could hide the app straight into the tray before you ever finished setup.
  - **Fixed in `v3.0`:** Removed both auto-apply paths (startup vault load and post-download). On a fresh install, Studio opens cleanly, waits for you to pick something, and won't start minimized until onboarding is actually completed.
- **Onboarding had real bugs, not just rough looks.** During transitions views stacked/clipped vertically, the active pill in Dark mode rendered dark-on-dark, strict CSP rules (`style-src 'self'`) hid the accent dots because of inline `style=` attributes, and an invisible panel on view 1 could actually swallow clicks right on **Start Setup**.
  - **Fixed in `v3.0`:** Locked the onboarding stage (`position: absolute; inset: 0`), removed every single inline `style=` attribute from `index.html`, fixed the Dark-mode pill specificity bug, and enforced `visibility: hidden` + `pointer-events: none` on inactive views/modals with zero `rAF` delay so every control responds on frame 0.
- **Little reliability cuts that add up.** Startup entries now verify the target `.exe` still exists, partial Cosmic downloads clean themselves up on failure, config loading strips stray UTF-8 BOMs, empty libraries cleanly hide the hero/filter bar instead of clipping, and **Settings → Optimize memory → Trim RAM** gives you manual control.

### What Didn't Change

Still a **`~2.56 MB` pure Rust binary** (no Electron, no bundled browser), still uses the OS WebView2 only while the Studio window is open (or if you opt into `HTML Pages`), still destroys it on close, and still keeps all 8 Cosmic packs encrypted in-memory with zero raw `.mp4` files written to disk.

### Current `v3.1.0` Real App Screenshots

<sub>Captured directly from the actual `v3.1.0` Bloom Studio UI (`src/ui/index.html` + `app.js` + `styles.css`, `1080×720`) using Bloom's real D3D11 HLSL shader thumbnails and watermarked © Bas1c Visuals Cosmic previews. Zero third-party copyrighted artwork.</sub>

#### First-Run Interactive Setup (`v3.1.0`)

| | |
| :---: | :---: |
| <img src=".github/assets/v3-1/01-setup-intro.jpg" alt="Bloom Studio v3.1.0 — Setup Intro" width="100%" /><br/><sub>**Welcome Intro** — Honest `v3.1.0 · ~2.4 MB native Rust` overview; never auto-applies a wallpaper on launch.</sub> | <img src=".github/assets/v3-1/02-setup-appearance.jpg" alt="Bloom Studio v3.1.0 — Setup Appearance" width="100%" /><br/><sub>**Appearance** — Dark (Obsidian) / Light (Ceramic), 5 harmonized accents, and live mini preview.</sub> |
| <img src=".github/assets/v3-1/03-setup-autopilot.jpg" alt="Bloom Studio v3.1.0 — Setup Autopilot" width="100%" /><br/><sub>**Autopilot & Opt-In Web Mode** — Balanced / Ultra-Low / Always Live presets plus optional **HTML Pages (WebView2)** toggle (OFF by default).</sub> | <img src=".github/assets/v3-1/04-setup-how-it-works.jpg" alt="Bloom Studio v3.1.0 — How It Works Tab" width="100%" /><br/><sub>**How It Works** — Click any mode (`Static`, `Live`, `Shaders`, `Packages`, `HTML Pages`) to inspect its real renderer, measured memory, and limits.</sub> |

#### Studio Dashboard, Live Telemetry & Split Clock Studio

| | |
| :---: | :---: |
| <img src=".github/assets/v3-1/05-studio-dark.jpg" alt="Bloom Studio v3.1.0 — Dark Dashboard & Live Telemetry" width="100%" /><br/><sub>**Dark + Teal Dashboard** — Live telemetry pill (`2560×1600 · 38 MB RAM · 0 browser`), `Static · Live · Shaders · Packages` tabs, per-display cards, and universal **Clock** button.</sub> | <img src=".github/assets/v3-1/06-studio-light-shaders.jpg" alt="Bloom Studio v3.1.0 — Light Mode & 12 HLSL Shaders" width="100%" /><br/><sub>**Light + Indigo · Shaders** — All 12 real D3D11 HLSL shaders (*Satin Glass* active) with live Speed / Glow / Hue / Accent controls.</sub> |
| <img src=".github/assets/v3-1/07-clock-studio-split.jpg" alt="Bloom Studio v3.1.0 — Split Clock Studio" width="100%" /><br/><sub>**Split Clock Studio** — Pinned full `16:9` drag-to-position preview on the left; independently scrollable 5-face selector (`Quartz`, `Tube`, `Matrix`, `Analog`, `System Font`) & sliders on the right.</sub> | <img src=".github/assets/v3-1/08-settings-dark.jpg" alt="Bloom Studio v3.1.0 — Settings Sheet" width="100%" /><br/><sub>**Settings Sheet** — Grouped controls, **Clock Studio** shortcut, **Replay Setup**, **Per-monitor fullscreen pause**, **HTML Pages** opt-in, and signed updates.</sub> |

| |
| :---: |
| <img src=".github/assets/v3-1/09-scenes-rotation.jpg" alt="Bloom Studio v3.1.0 — Scenes & Playlist Rotation" width="100%" /><br/><sub>**Scenes & Rotation** — One-click saved scenes (*Focus Desk*, *OLED Night*), timed/shuffle/wake playlists, and local Day/Night schedule.</sub> |

> **Feedback:** Found a bug or want another shader/clock face? Drop a note in [Discussions](https://github.com/Bas1cVisuals/Bloom-Studio/discussions)!

---

## Preview (`v3.1.1` — Latest Release)

<p align="center">
  <img src=".github/assets/preview.jpg" alt="Bloom Live Wallpaper Studio — Bento Dashboard Preview" width="100%" />
</p>
<p align="center">
  <sub>Bento Studio Dashboard — Adaptive Glow, Now Playing hero, stacked Displays with drag-to-assign, and borderless Collection shelf.</sub>
</p>

---

## Signature Cosmic Collection — In-App `1K / 2K / 4K` Packs (`© Bas1c Visuals`)

> **Pick your resolution once. Cached per tier for instant offline switching. No raw `.mp4` files saved to disk.**

Bloom ships with 8 original live wallpapers packaged in encrypted `BLMPAK01` vaults (SHA-256 CTR). Choose `1K`, `2K`, or `4K` inside the Collection bar:

- **Per-tier offline cache:** Each tier saves separately (`cosmic-1k.bpk` **26.4 MB**, `cosmic-2k.bpk` **70.4 MB**, `cosmic-4k.bpk` **130.6 MB** — **227.3 MB** max if you cache all three). Switching back to a downloaded tier is instant and offline.
- **In-memory playback (Windows):** Decrypted straight to RAM via `SHCreateMemStream` → `MFCreateMFByteStreamOnStream`. No `.mp4` is written to disk.
- **Honest scope note:** Client-side encryption prevents casual file extraction and accidental deletion (`COSMIC · IN-HOUSE` items cannot be removed or relocated), not screen recording or reverse engineering.
- **Preview only on GitHub:** The images below are **low-res (`960×540`) watermarked previews** — full renders are not committed to this repo.

#### Previews (`© Bas1c Visuals`)

| | |
| :---: | :---: |
| <img src=".github/assets/cosmic-previews/01_crimson_supernova_preview.jpg" alt="Crimson Supernova — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Crimson Supernova** · *Generated by Bas1c Visuals*</sub> | <img src=".github/assets/cosmic-previews/02_emerald_veil_preview.jpg" alt="Emerald Veil — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Emerald Veil** · *Generated by Bas1c Visuals*</sub> |
| <img src=".github/assets/cosmic-previews/03_gargantua_horizon_preview.jpg" alt="Gargantua Horizon — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Gargantua Horizon** · *Generated by Bas1c Visuals*</sub> | <img src=".github/assets/cosmic-previews/04_andromeda_spiral_preview.jpg" alt="Andromeda Spiral — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Andromeda Spiral** · *Generated by Bas1c Visuals*</sub> |
| <img src=".github/assets/cosmic-previews/05_ice_cathedral_preview.jpg" alt="Ice Cathedral — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Ice Cathedral** · *Generated by Bas1c Visuals*</sub> | <img src=".github/assets/cosmic-previews/06_einstein_ring_preview.jpg" alt="Einstein Ring — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Einstein Ring** · *Generated by Bas1c Visuals*</sub> |
| <img src=".github/assets/cosmic-previews/07_amber_singularity_preview.jpg" alt="Amber Singularity — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Amber Singularity** · *Generated by Bas1c Visuals*</sub> | <img src=".github/assets/cosmic-previews/08_cosmic_nebula_preview.jpg" alt="Cosmic Nebula — Generated by Bas1c Visuals" width="100%" /><br/><sub>**Cosmic Nebula** · *Generated by Bas1c Visuals*</sub> |

> *All Signature Cosmic Collection previews are © **Bas1c Visuals** (reference only — low-res & watermarked; unauthorized copying, redistribution, or resale is prohibited).*

---

## Download & Install

No coding or build tools required — grab the latest installer for your device from [**Releases**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest):

| Platform | Architecture | Recommended Installer | Portable Binary |
| :--- | :--- | :--- | :--- |
| **Windows 10 / 11** | `x86_64` *(Most PCs)* | [**`BloomStudio-Setup-x86_64.exe`**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-Setup-x86_64.exe) | [`Bloom-Studio-windows-x86_64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/Bloom-Studio-windows-x86_64.exe) |
| **Windows 11 on ARM** | `ARM64` *(Snapdragon X)* | [**`BloomStudio-Setup-arm64.exe`**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-Setup-arm64.exe) | [`Bloom-Studio-windows-arm64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/Bloom-Studio-windows-arm64.exe) |
| **Ubuntu / Debian** | `x86_64` | [**Latest `.deb` (`amd64`)**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest) | [`boom-studio-linux-x86_64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/boom-studio-linux-x86_64.tar.gz) |
| **Linux ARM64 / Raspberry Pi** | `ARM64` | [**Latest `.deb` (`arm64`)**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest) | [`boom-studio-linux-arm64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/boom-studio-linux-arm64.tar.gz) |
| **macOS** | `ARM64` *(Apple Silicon)* | [**`BoomStudio-macOS-arm64.dmg`**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BoomStudio-macOS-arm64.dmg) | [`boom-studio-macos-arm64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/boom-studio-macos-arm64.tar.gz) |

> **Windows SmartScreen:** New unsigned indie releases may show *"Windows protected your PC"* — click **More info → Run anyway**.
>
> **Verify downloads:** Every release publishes `SHA256SUMS.txt`. Check on Windows with:
> ```powershell
> Get-FileHash .\BloomStudio-Setup-x86_64.exe -Algorithm SHA256
> ```

---

## Why Choose Bloom Studio?

Most desktop wallpaper engines bundle an entire browser (`150–400 MB`), keep heavy UI processes running 24/7, or eat GPU headroom while you work and game. **Bloom Studio** is engineered to stay invisible when closed and effortless when open.

| What Matters | Typical Heavy Wallpaper Apps | Bloom Live Wallpaper Studio |
| :--- | :--- | :--- |
| **Windows Executable** | 100 – 400+ MB (bundled browser) | **~2.56 MB** (`x86_64`) / **~2.3 MB** (`ARM64`) native Rust |
| **UI Process While in Tray** | Often stays resident 24/7 | **Destroyed on close** + `trim_memory()` |
| **Multi-Monitor Video Sync** | Often 1 decoder per monitor | **1 shared decoder** across synced displays |
| **Static Wallpapers** | Sometimes keeps render loop active | **0% GPU**, no idle render timers |
| **Multi-Monitor Assignment** | Nested dropdown menus | **Display cards + drag-to-display** |
| **In-House Cosmic Packs** | Plain local media files | **`1K / 2K / 4K` per-tier cached RAM-only vault** |
| **Video Preview Codecs** | Breaks silently on exotic codecs | **3-tier pipeline** (MF + NV12 + optional `ffmpeg`) |
| **Window Open / Upgrade UX** | Blank flash / stale cached UI | **Flash-free reveal** + `?v=<version>` cache-busting |
| **Release Integrity** | Plain downloads | **`SHA256SUMS.txt`** + Ed25519 updater plumbing |

---

## Features

### Bento Studio Dashboard & Adaptive Glow
- **Minimal Top Bar (No Sidebar)** — Sculpted Ceramic Bloom icon, pulsing live status dot, 1-click **Eco** toggle, Black/White theme switch, Settings, and **`+ Add Media`**.
- **Now Playing Hero Tile** — Full-bleed rounded preview with frosted glass **`Pause` / `Mute` / `Stop`**, **`Fill / Fit / Stretch`**, volume slider, and **`Synced · 1 Shared Decoder`** indicator.
- **Drag-to-Display Multi-Monitor Control** — Click or **drag any wallpaper card straight onto Display 1 or Display 2** to assign it instantly, or toggle **Sync All**.
- **Adaptive Ambient Glow** — Zero-bloat `8×8` `<canvas>` sampler smoothly tints the studio backlight behind the frosted Bento cards to match your active wallpaper over pure **Black (`#09090b`)** or **White (`#fafafa`)**.
- **Refined Settings** — Clean grouped cards (`Appearance`, `Performance & Power`, `Displays & Startup`, `Updates`) with custom pill toggle switches.

### Native Performance & Gamer Discipline
- **Single-Decode Shared Multi-Monitor Engine** — Synced displays share **1 `ID3D11Device`**, **1 `IMFDXGIDeviceManager`**, and **1 `IMFMediaEngine` decoder** for frame-locked playback and lower VRAM/GPU/RAM usage.
- **Smart Auto-Pause** — Pauses live playback automatically when a **fullscreen app or game** is active, on **battery / Energy Saver**, on **session lock (`Win+L`)**, or during **sleep/suspend**.
- **Silent Mute & Eco Mode** — Forces effective volume to `0.0` when muted; optional **30 FPS Eco cap** halves composition wakeups on laptops.
- **Automatic Memory Trimming** — Runs `trim_memory()` after thumbnail extraction, wallpaper switches, removals, **Stop**, and closing to the tray.
- **Fault Recovery** — Handles Explorer restarts (`TaskbarCreated`), display hot-plugs, sleep/wake transitions, missing drives (with 1-click **Relocate**), and corrupt configs (automatic backup).

### Wide-Codec Media Previews (Zero Bloat)
Generates crisp `480×270` cached JPEG previews atomically using a 3-tier chain:
1. **Windows Media Foundation** with `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` & `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` (H.264, HEVC/H.265, VP8/VP9, AV1, WMV, MOV, WebM).
2. **Pure-Rust `NV12` → `RGBA`** software conversion fallback.
3. **Optional system `ffmpeg` fallback** (if installed on `PATH` — never bundled) for MKV, ProRes, 10-bit codecs, FLV, and animated WebP/GIF.

### Quick Start Instructions
1. **Install & Launch** — Grab the installer or portable binary above (or visit the [auto-detecting website](https://bloomstudio.bas1cvisuals.online/) to get the right build for your OS & CPU automatically).
2. **Add Your Media** — Click **`+ Add Media`** or drag-and-drop any `MP4`, `WebM`, `MKV`, `MOV`, `PNG`, `JPG`, or `WebP` file straight into Bloom Studio.
3. **Download Cosmic Packs (`1K / 2K / 4K`)** — In the Collection bar, click **`1K`**, **`2K`**, or **`4K`** next to `Cosmic`. Each tier downloads once via system TLS (Schannel on Windows), verifies its encrypted header/TOC, and caches locally (`cosmic-1k/2k/4k.bpk`) for instant offline switching.
4. **Assign Across Monitors** — Leave **`Sync All`** on for frame-locked 1-decoder playback, or turn it off and **drag any wallpaper card directly onto Display 1 or Display 2**.
5. **Close to Tray (Autopilot On)** — Fullscreen auto-pause, battery auto-pause, and start-minimized are **enabled by default**. Closing the Studio window destroys WebView2 and trims memory.

### Keyboard Shortcuts
| Shortcut | Action |
| :--- | :--- |
| **`Space`** | Pause / Resume live wallpaper |
| **`M`** | Mute / Unmute audio |
| **`G`** | Toggle Eco (30 FPS) mode |
| **`Ctrl+F`** / **`⌘F`** | Focus search |
| **`Esc`** | Close Settings / clear search |

---

## Engine Mechanics & Transparent Implementation

Every category in Bloom Studio maps to a dedicated, honest backend — **zero bundled Chromium** in any default mode:

| Mode / Feature | Underlying Implementation | Resource Profile (Measured / Honest) | Limitations |
| :--- | :--- | :--- | :--- |
| **Static** | Windows `IDesktopWallpaper` (`gsettings` / `swww` / `swaybg` / `feh` on Linux, `osascript` on macOS) | **0% GPU**, no idle render timer, `0` browser processes | Still images (`PNG`, `JPG`, `WebP`, `BMP`) only |
| **Live Video** | D3D11 + DirectComposition + Media Foundation (`1` shared decoder across synced monitors) | One active 4K frame is ~33 MB; `Sync All` avoids duplicate decoders | Linux delegates to `mpvpaper`/`mpv`; macOS live video planned |
| **Shaders** | 12 built-in + custom `.hlsl` (`ps_5_0`) directly on D3D11; optional zero-alloc WASAPI loopback audio | Tiny GPU draw, `0` browser processes, zero forced mouse glow | Windows D3D11 only |
| **Ripple Engine (`.ripple.json`)** | Pure-Rust D3D11 2-pass water shader (`ripple_player.rs`): 12 expanding rings, caustics, Catmull-Rom swimming sprites + 5-tap shadows, spring-driven lily pads/lotus (`pad`, `lotus`, `bud`, `plant`), tap-to-scatter & WASAPI bass | Tiny GPU draw, `0` browser processes, local sidecar media | Windows D3D11 only; zero copyrighted art bundled |
| **Packages (`.pkg`)** | Streaming `PKGV00xx` reader (`src/pkg_engine.rs`) + pure-Rust LZ4 / `TEXV` decoder + `MDLS0004` GPU bone skinning/cloth sway (`pkg_bones.rs`) + 19-string physics (`pkg_physics.rs`) + WE-GLSL → HLSL transpiler (`src/pkg_shader.rs`) + particle foundation (`pkg_particles.rs`) + in-memory `.ogg/.mp3/.wav` via Media Foundation | Tested on a 68-layer 4K `scene.pkg`: **`~43 MB` (720p)**, **`~66 MB` (1080p)**, **`~116 MB` (2.5K)**, **`~192 MB` (4K)** VRAM, `0` browser procs, zero temp extraction | Sideload-only (no `.pkg` bundled); no arbitrary SceneScript JS VM yet |
| **HTML Pages** *(Off by default)* | Opt-in isolated WebView2 host + token-guarded `127.0.0.1:0` loopback server (`Range 206`) | **~150–300 MB+ RAM** while active (destroyed when switched away) | Windows WebView2 only; disabled by default in Settings & Setup |
| **Universal Clock Studio** | Inline SDF pass inside Shaders; premultiplied-alpha DirectComposition overlay (`clock_overlay.rs`) with cached RTV, Custom hex color (`u_clock_rgb`), and bounding-box early-out (**80–95% of pixels skipped**) on Static, Live, Packages & HTML Pages | Destroyed (`0` VRAM / `0` CPU) when off; `1 Hz` digits, `~12 Hz` pulse, `30 Hz` analog sweep | Windows D3D11; split `16:9` preview updates only on visible change |
| **Cosmic Vault** | `BLMPAK01` SHA-256 CTR encrypted packs (`cosmic-1k/2k/4k.bpk`) decrypted in memory via `SHCreateMemStream` | `26.4 MB` (1K) · `70.4 MB` (2K) · `130.6 MB` (4K) cached offline | Prevents casual extraction, not screen recording |
| **Live Telemetry Pill** | `K32GetProcessMemoryInfo` + `PkgWallpaperPlayer::vram_mb()` via lightweight `push_stats()` every 2 s | Runs **only while Studio UI is open** (`0` polling when closed to tray) | Process working set reflects OS paging & active MF queues |

### Release Asset Sizes (`v3.1.1` / Baseline)
- **Windows:** `Bloom-Studio-windows-x86_64.exe` (**~2.56 MB**) · `Bloom-Studio-windows-arm64.exe` (**~2.3 MB**) · Inno Setup installers (`~3.1 MB`)
- **Linux:** `boom-studio_3.1.1_amd64.deb` (**~1.2 MB**) · `boom-studio_3.1.1_arm64.deb` (**~1.2 MB**) · `tar.gz` (**~1.4 MB**)
- **macOS:** `BloomStudio-macOS-arm64.dmg` (fixed in `v3.1.1`!) · `boom-studio-macos-arm64.tar.gz` (**~0.9 MB**)
- **Integrity:** Verified via `SHA256SUMS.txt` on every release.

## How It Works

Bloom splits work into **two clean layers** so you get native speed *and* a modern desktop interface:

```mermaid
flowchart LR
    subgraph Engine ["Always-On Native Rust Engine (~2.56 MB x64)"]
        MF["Media Foundation + D3D11 + DirectComposition"]
        Pkg["Native PKGV00xx + WE-GLSL Transpiler + GPU Sway"]
        Clk["Universal Clock Overlay (Zero Cost When Off)"]
        Vault["Encrypted Cosmic Vault (Per-Tier Cache → RAM Stream)"]
        Tray["System Tray, Hot-Plug & Auto-Pause Watcher"]
    end

    subgraph UI ["On-Demand Studio UI (Closed = Destroyed)"]
        WV["OS WebView2 (via wry) — Split Clock, Telemetry & Setup"]
    end

    Vault --> MF
    Pkg --> MF
    WV <-->|"Strict origin-checked IPC + 2s stats push"| Engine
```

- **Engine (100% Rust):** Always handles live video decoding (Direct3D 11 + DirectComposition + Media Foundation, supporting classic `WorkerW` and **Windows 11 24H2+ `Progman`** layering), static wallpapers, auto-pause watchers, thumbnails, and the system tray.
- **Studio UI (On-Demand OS WebView2 via `wry`):** Uses the WebView2 runtime built into Windows (no Electron, no bundled browser). **Created only when opened; destroyed immediately on close** with `?v=<version>` cache-busting and cached preview thumbnails so upgrades always display the latest UI and switching stays instant.

---

## Platform Support

| Feature | Windows (`x64` / `ARM64`) | Linux (`x64` / `ARM64`) | macOS (`ARM64`) |
| :--- | :---: | :---: | :---: |
| **Static Wallpapers** (`PNG`, `JPG`, `WebP`, `BMP`) | Native `IDesktopWallpaper` | `gsettings`, `plasma`, `swww`, `swaybg`, `feh` | Native `osascript` |
| **Live Video** (`MP4`, `WebM`, `MKV`, `MOV`, `WMV`, `AVI`) | D3D11 + DirectComposition + MF | `mpvpaper` (Wayland) / `mpv` (X11) | Planned |
| **Shared Multi-Monitor Sync & Drag-to-Display** | Yes | Display-wide | Display-wide |
| **Auto-Pause on Battery** | `GetSystemPowerStatus` | `/sys/class/power_supply` | `pmset -g batt` |
| **Auto-Pause on Fullscreen / Lock** | Native Win32 + WTS | — | — |
| **System Tray & Autostart** | `Shell_NotifyIconW` + Registry | XDG `.desktop` autostart | — |

---

## How Boom Became Bloom

**Bloom Live Wallpaper Studio** didn't start with a marketing deck — it started with frustration over heavy desktop wallpaper apps keeping a full browser in RAM while you worked or gamed.

1. **The Early Spark (`Aura Paper`):** Proved native Rust + Direct3D 11 + DirectComposition + Media Foundation live wallpapers could run with an on-demand UI that unloads on close.
2. **The Performance Push (`Boom Studio` — `v1.0` to `v1.1`):** Separated into a clean standalone project with 3-tier wide-codec previews, flash-free launch / instant close, auto `trim_memory()`, real installers, and the **Single-Decode Shared Multi-Monitor Engine**.
3. **Finding the Soul (`Bloom Studio` — `v2.0` to `v2.1`):** Evolved from *Boom* to **Bloom** — evoking light, depth, and calm motion — paired with the **Sculpted Ceramic Bloom icon**, **Adaptive Glow** over Black & White, and the **Bento Studio Dashboard** with **drag-to-display** multi-monitor control.
4. **Encrypted Cosmic Vault & Automation (`v2.2.0` – `v2.2.2`):** Added the **Signature Cosmic Collection** with in-app **`1K / 2K / 4K`** downloads, SHA-256 CTR encryption (`BLMPAK01`), per-tier offline caching, RAM-only playback (`SHCreateMemStream`), live GitHub Releases auto-updater (`SHA256SUMS.txt`), and the interactive website.
5. **Zero-Stroke Overhaul (`v3.0.0` — In Progress Locally):** Rebuilt the entire UI on a **borderless tonal surface system** with concentric corners, **bespoke inline SVG icons**, 5 harmonized accents (`Teal`, `Mono`, `Indigo`, `Amber`, `Rose`), a **coalescing async config writer**, **0 ms optimistic switching**, **zero-teardown DOM diffing**, cached thumbnails, a **rebuilt locked-stage onboarding flow**, and **no auto-applied wallpaper on launch**.

---

## Roadmap

### Shipped (`v3.1.1` Latest Release)
- [x] Native Rust engine (**`~2.56 MB`** Windows x64) with Direct3D 11 + DirectComposition + Media Foundation + `CreateWaitableTimerExW` high-Hz pacing
- [x] **Interactive `.ripple.json` Living-Pond Engine** — 12 expanding ripples, caustics, swimming Catmull-Rom sprites with 5-tap shadows & S-curve tail waves, spring-driven lily pads/lotus blooms, bare-desktop mouse tap/scatter & WASAPI bass ripples (zero media bundled)
- [x] **Native `.pkg` D3D11 Renderer (Sideload-Only)** — streaming `PKGV00xx`, pure-Rust LZ4 / `TEXV` decoding, display-native VRAM scaling, `MDLS0004` GPU bone skinning/cloth sway, 19-string physics, WE-GLSL → HLSL transpilation, particle foundation, and in-memory `.ogg/.mp3/.wav` audio
- [x] **12 Native D3D11 HLSL Shaders** + custom `.hlsl` sideloading + opt-in WASAPI audio reactivity + pinned `ripple_*` protection (zero forced mouse glow)
- [x] **Universal Clock Studio** — split side-by-side pinned `16:9` preview + scrollable controls; 4 SDF faces (`Quartz`, `Tube`, `Matrix 5×7`, `Analog`) + System Font atlas + **Custom hex color picker** on **every** wallpaper style
- [x] **Live Resource Telemetry Pill** — measured process RAM, package VRAM, native resolution, and browser process count (only while Studio is open)
- [x] **Interactive `How It Works` Setup** + optional `HTML Pages` WebView2 toggle (OFF by default)
- [x] Single-decode shared multi-monitor sync (`Sync All`) + drag-to-display assignment
- [x] **Zero-Stroke Tonal UI** — borderless surfaces, concentric corners, custom SVG icons, async config writer, debounced slider updates, and 5 accent presets
- [x] **Scenes, Playlists & Power Discipline** — saved scenes, timed/shuffle/wake rotation, Day/Night schedule, per-monitor fullscreen pause, and opt-in global shortcuts (`Ctrl+Alt+Shift + P/N/M/E`)
- [x] Encrypted **Signature Cosmic Collection** (`1K / 2K / 4K` per-tier offline cache, RAM-only playback)
- [x] Cross-platform CI & Releases (`windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64`, `macos-arm64`) with `SHA256SUMS.txt`

### Known Limitations (No Sugarcoating)
- **Unsigned binaries:** Expect a Windows SmartScreen prompt until code signing is funded.
- **macOS live video:** Static wallpapers work natively; live video playback is not yet implemented on macOS.
- **Linux live video:** Delegates playback to `mpvpaper` (Wayland) or `mpv` (X11), which must be installed separately.
- **4K live video RAM:** One uncompressed 4K frame is ~33 MB, so Media Foundation's active decode queue still uses real VRAM/RAM during playback — closing the UI and using **Sync All** keeps overhead as low as the OS allows.

### Planned Next
- [ ] **Real-time procedural / shader-rendered live wallpapers** *(infinite resolution, zero video files, 100% offline)*
- [ ] **Event-driven per-monitor fullscreen pause** (`SetWinEventHook`) for instant Game Mode response
- [ ] **Scenes / Profiles** (1-click switching between *Focus*, *Gaming*, *Night* from UI & tray)
- [ ] **Playlists & time-of-day switching** (auto-follow Windows Light/Dark mode)
- [ ] **Optional native HLSL ambient & audio-reactive shaders** inside D3D11 (zero extra runtime)
- [ ] **Code signing & production Ed25519 auto-update key** (eliminate SmartScreen prompt)
- [ ] **Live app screenshot & benchmark table** (vs Wallpaper Engine / Lively)

---

## Build from Source

### Windows (`x64` & `ARM64`)
Requires [Rust](https://rustup.rs/) and **Visual Studio Build Tools** (*Desktop development with C++*):

```powershell
git clone https://github.com/Bas1cVisuals/Bloom-Studio.git
cd Bloom-Studio

# Build x64 release
.\build.ps1 -Arch x64

# Cross-compile ARM64
rustup target add aarch64-pc-windows-msvc
.\build.ps1 -Arch arm64
```

### Linux (`x86_64` & `ARM64`)
```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev
# Optional for live video & thumbnails:
# sudo apt-get install -y mpv wlr-randr swaybg ffmpegthumbnailer

cargo build --release
```

### macOS (`ARM64`)
```bash
cargo build --release
```

---

## Sideloading Scenes, Custom `.hlsl` Shaders & `.pkg` Archives (Windows)

Bloom Studio stays strictly a **local sideloader** — zero copyrighted Workshop packs are bundled.

### 1. Custom Native `.hlsl` Shaders (Ultra-Low RAM, D3D11)
Drop or pick any `.hlsl` file (up to 256 KB) via **Add Media**. You get real GPU-rendered thumbnails, Clock Studio, and live **Speed / Glow / Hue / Accent** controls automatically when writing a minimal `renderShader(float2 uv)` snippet:

```hlsl
// Available uniforms: u_res, u_time, u_intensity, u_accent, u_hue, u_sync_accent
// Interactive: u_mouse = (nx, ny, smooth_nx, smooth_ny), u_audio = (bass, mid, treble, rms)
float4 renderShader(float2 uv) {
    float beat = u_audio.x * 0.35;
    float halo = exp(-length(uv - u_mouse.zw) * 6.0);
    return float4(uv.x * (0.2 + beat), uv.y * 0.4, halo, 1.0);
}
```
Full `float4 ps_main(VSOut inp) : SV_Target` shaders (with or without your own `cbuffer Params : register(b0)`) are also supported. Enable **Settings → Audio-reactive shaders & scenes** to start the zero-allocation WASAPI loopback thread (0 threads / 0% CPU when off or paused).

### 2. Interactive HTML5 / WebGL2 / 3D Scene Folders
Click **Add Scene** (or drag a folder onto Studio). Bloom starts an **isolated, token-protected loopback server** (`127.0.0.1:0`, Range `206` support, path-traversal guard, zero Node.js) and spawns an **on-demand WebView2 desktop host** (no IPC bridge into Studio; completely destroyed when switching away). Auto-detects:
- `bloom-scene.json` (`{ "name": "...", "entry": "index.html", "preview": "preview.jpg" }`)
- Wallpaper Engine `project.json` (`type: "web"` → interactive scene, `type: "video"` → native video)
- Direct `index.html` or `web/index.html` folders

Scenes optionally read `window.__bloom.audio` (`[bass, mid, treble, rms]`) or define `window.onBloomAudio(b, m, t, r)`. Global Mute/Volume/Pause controls automatically suspend `<audio>`, `<video>`, `AudioContext`, and `requestAnimationFrame`.

### 3. Interactive `.ripple.json` Living-Pond Sidecar (Zero Bundled Media)

> **Free Showcase Pack — [Download Koi Pond (`koi-pond-pack-v1` · `1.29 MB`)](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1)**
> <br/><img src="https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/koi-pond-pack-v1/koi-pond-preview.jpg" alt="Koi Pond — Free Living-Pond Ripple Pack preview" width="520" />
> <br/><sub>Open `.ripple.json` pack (separate from the `2.57 MB` core app, free forever — zero third-party `.pkg` files). **0 browser processes · ~7–11 MB texture VRAM** · 3 swimming koi, 12 spring-driven lily pads & lotus blooms, bare-desktop tap/scatter & WASAPI bass ripples. Unzip and drag `Koi Pond.ripple.json` into Bloom Studio `v3.1.1+`.</sub>

Pair any local pond/water image + optional transparent top-down sprites with a `.ripple.json` sidecar file and load it in Bloom Studio (Windows D3D11):

```json
{
  "image": "pond_bg.jpg",
  "water_intensity": 1.0,
  "caustics": 0.45,
  "audio_ripples": true,
  "sprites": [
    { "image": "koi.png", "scale": 0.36, "speed": 0.035, "swim_rate": 3.0, "phase": 0.0,
      "path": [[0.52, 0.26], [0.62, 0.44], [0.52, 0.65], [0.38, 0.48]] }
  ],
  "pads": [
    { "pos": [0.18, 0.20], "radius": 0.13, "phase": 0.3, "kind": "lotus" },
    { "pos": [0.31, 0.26], "radius": 0.14, "phase": 1.9, "kind": "pad" }
  ],
  "emitters": [[0.50, 0.52]]
}
```
> Supports `kind: "pad" | "lotus" | "bud" | "plant"` with damped spring sway, bow-wave reaction from swimming sprites, click-to-dip + rim splash, and bass-reactive ripples.

> **Honest `.pkg` scope:** Dropping a Wallpaper Engine `.pkg` safely streams its `PKGV00xx` archive with zero temp disk extraction. Embedded `.mp4`/`.webm`/`.mkv` videos import directly; `scene.json` packages run **natively on Direct3D 11** with LZ4/`TEXV` decoding, `MDLS0004` GPU bone skinning/cloth sway, 19-string physics, transpiled WE-GLSL shaders, particle foundation, and in-memory `.ogg/.mp3/.wav` audio via Media Foundation. **No `.pkg` archives are bundled.** Arbitrary SceneScript JS VMs are **not** executed natively (and optional WebView2 **HTML Pages** stays OFF by default).

---

## Contributing & Security

- **Like Bloom Studio?** Consider giving it a **Star** — it helps others discover a lightweight native alternative.
- **Want to contribute?** Read [CONTRIBUTING.md](CONTRIBUTING.md) to get set up in minutes.
- **Found a bug or codec issue?** Open a structured [Bug Report](https://github.com/Bas1cVisuals/Bloom-Studio/issues/new?template=bug_report.yml).
- **Have an idea?** Share a [Feature Request](https://github.com/Bas1cVisuals/Bloom-Studio/issues/new?template=feature_request.yml) or join [Discussions](https://github.com/Bas1cVisuals/Bloom-Studio/discussions).
- **Security issue?** Please follow [SECURITY.md](SECURITY.md) for private reporting.

---

## Quick FAQ

- **Does Bloom Studio use Electron?** No. It is a **`~2.56 MB`** native Rust binary on Windows x64 (`~2.3 MB` ARM64, `~1.2 MB` `.deb` on Linux, `~0.9 MB` `.tar.gz` on macOS ARM64). It uses the OS's built-in WebView2 only while the Studio window (or opt-in **HTML Pages**) is open, and destroys it on close.
- **Do I have to re-download Cosmic quality tiers every time?** No. Each downloaded tier (`1K`, `2K`, `4K`) caches separately in `%LOCALAPPDATA%\Aurapaper\cosmic-{1k,2k,4k}.bpk` for instant offline switching.
- **Why does memory look higher while a 4K live video plays?** A single uncompressed 4K frame is ~33 MB. Media Foundation's decode queue plus swapchain buffers hold active frames while playing; pausing, using static wallpapers, enabling **Sync All** (shared decoder), or closing the window trims memory immediately.
- **Does it hurt gaming FPS?** No — **Auto-pause on fullscreen apps** is enabled by default.
- **Do I need FFmpeg?** No. Windows Media Foundation handles common formats out of the box; if `ffmpeg` is already on your `PATH`, Bloom quietly uses it as a fallback for exotic preview codecs.

---

## Support Bloom Studio

Bloom Studio is **100% free, open-source, and ad-free** across Windows, Linux, and macOS. If it makes your desktop calmer and faster:

<p align="center">
  <a href="https://bloomstudio.bas1cvisuals.online/donate.html">
    <img src="https://img.shields.io/badge/UPI-riteshbera%40kotakbank-2dd4bf?style=for-the-badge&logoColor=09090b&labelColor=18181b" alt="Donate via UPI" />
  </a>
  <a href="https://www.patreon.com/RiteshBera">
    <img src="https://img.shields.io/badge/Patreon-Support%20RiteshBera-FF424D?style=for-the-badge&logo=patreon&logoColor=white" alt="Support on Patreon" />
  </a>
  <a href="https://github.com/sponsors/Bas1cVisuals">
    <img src="https://img.shields.io/badge/GitHub%20Sponsors-@Bas1cVisuals-DB61A2?style=for-the-badge&logo=githubsponsors&logoColor=white" alt="GitHub Sponsors" />
  </a>
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio">
    <img src="https://img.shields.io/badge/Star%20This%20Repo-Show%20Support-e4e4e7?style=for-the-badge&logo=github&logoColor=18181b" alt="Star on GitHub" />
  </a>
</p>

<p align="center">
  <sub><strong>India (UPI):</strong> <code>riteshbera@kotakbank</code> · Ritesh Bera — <a href="https://bloomstudio.bas1cvisuals.online/donate.html">Open Donate / UPI &amp; QR Page</a></sub>
</p>

---

## License

Released under the [**MIT License**](LICENSE) — free to use, modify, and share.

| Allowed | Condition |
| :--- | :--- |
| Commercial & personal use | Keep the copyright notice |
| Modify & distribute | Provided as-is, without warranty |
