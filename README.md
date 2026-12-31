<p align="center">
  <img src=".github/assets/banner.svg" alt="Bloom Live Wallpaper Studio Banner" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/Bas1cVisuals/Bloom-Studio/ci.yml?branch=main&style=for-the-badge&label=CI&labelColor=18181b" alt="CI Status" />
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
  <strong>~2.75 MB download · ~43 MB dual-display RAM · Zero background browser processes</strong>
</p>

- **Zero Bloat:** Pure Rust engine for Windows, Linux, and macOS. The UI unloads completely when closed to the tray, static wallpapers use **0% GPU**, and synced monitors share **1 video decoder**.
- **Interactive & Audio-Reactive:** 12 built-in shaders, single-file **`Koi.Pond.pkg`** living-pond water ripples, sideloaded `.pkg` scenes, optional audio reactivity, and a customizable desktop clock on every wallpaper style.
- **100% Free & Open Source:** MIT-licensed with no subscriptions, no ads, and no telemetry.

<p align="center">
  <a href="https://bloomstudio.bas1cvisuals.online/"><strong>Website</strong></a> ·
  <a href="#download--install"><strong>Download</strong></a> ·
  <a href="#free-showcase-packs-separate-from-core-app"><strong>Koi Pond .pkg</strong></a> ·
  <a href="#screenshots"><strong>Screenshots</strong></a> ·
  <a href="#architecture--benchmarks"><strong>Benchmarks</strong></a> ·
  <a href="docs/AUTHORING.md"><strong>Authoring Docs</strong></a> ·
  <a href="CHANGELOG.md"><strong>Changelog</strong></a> ·
  <a href="https://www.patreon.com/RiteshBera"><strong>Support</strong></a>
</p>

<p align="center">
  <img src=".github/assets/preview.jpg" alt="Bloom Live Wallpaper Studio — Bento Dashboard Preview" width="100%" />
</p>

---

## Latest Release: `v3.2.0`

- **True Shared Dual-Monitor Output:** Synced monitors with matching resolution/fit mode share **1 DirectComposition swapchain directly** (no duplicate swapchain VRAM, `TransferVideoFrame`, or `Present`), with automatic self-promotion if the primary display is unplugged or reassigned.
- **Folder Auto-Rotate:** Pick any local folder inside **Scenes → Playlist Rotation** to cycle images, videos, or `.pkg` files automatically with shuffle and wake-switch support.
- **Windows Accent Color Sync:** Opt-in toggle in **Settings → Appearance** samples the active wallpaper's dominant vibrant color once per switch (`0%` idle CPU) and restores your original Windows color when turned off.
- **Upgraded Update Detector:** Direct **Download / Install & Restart** action on the top banner, subtle update dot on the **Settings** gear icon, and fixed macOS `.dmg` matching.
- **Full `bloom-studio` De-Branding & SignPath Prep:** Renamed crate, protocols (`bloom://`), logs (`bloom.log`), installer, and `%LOCALAPPDATA%\BloomStudio\` data dir (with automatic 1-time migration from `Aurapaper`). Added [`CODE_SIGNING_POLICY.md`](CODE_SIGNING_POLICY.md) and least-privilege CI/release workflows.

---

## Download & Install

| Platform | Architecture | Recommended Installer | Portable Binary |
| :--- | :--- | :--- | :--- |
| **Windows 10 / 11** | `x86_64` *(Most PCs)* | [**`BloomStudio-Setup-x86_64.exe`**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-Setup-x86_64.exe) | [`Bloom-Studio-windows-x86_64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/Bloom-Studio-windows-x86_64.exe) |
| **Windows 11 on ARM** | `ARM64` *(Snapdragon X)* | [**`BloomStudio-Setup-arm64.exe`**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-Setup-arm64.exe) | [`Bloom-Studio-windows-arm64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/Bloom-Studio-windows-arm64.exe) |
| **Ubuntu / Debian** | `x86_64` | [**Latest `.deb` (`amd64`)**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest) | [`bloom-studio-linux-x86_64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/bloom-studio-linux-x86_64.tar.gz) |
| **Linux ARM64 / Raspberry Pi** | `ARM64` | [**Latest `.deb` (`arm64`)**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest) | [`bloom-studio-linux-arm64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/bloom-studio-linux-arm64.tar.gz) |
| **macOS** | `ARM64` *(Apple Silicon)* | [**`BloomStudio-macOS-arm64.dmg`**](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-macOS-arm64.dmg) | [`bloom-studio-macos-arm64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/bloom-studio-macos-arm64.tar.gz) |

**Or install on Windows via [Scoop](https://scoop.sh/):**
```powershell
scoop bucket add bloom https://github.com/Bas1cVisuals/scoop-bloom
scoop install bloom-studio
```

> **SmartScreen:** Unsigned indie builds may show *"Windows protected your PC"* — click **More info → Run anyway**. Every release includes **`SHA256SUMS.txt`** (`Get-FileHash .\BloomStudio-Setup-x86_64.exe -Algorithm SHA256`).
>
> *Note on data migration:* Upgrading from older installs automatically migrates `%LOCALAPPDATA%\Aurapaper\` to `%LOCALAPPDATA%\BloomStudio\` on first launch.

---

## Free Showcase Packs (Separate from Core App)

### Koi Pond — Interactive Single-File `.pkg`
<p align="center">
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1">
    <img src="https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/koi-pond-pack-v1/koi-pond-preview.jpg" alt="Koi Pond — Free Interactive .pkg Showcase Pack" width="600" />
  </a>
</p>

- **Download:** [**`Koi.Pond.pkg`** (`1.30 MB` · single file · free forever)](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1) — Open Bloom Studio `v3.1.2+` → **`+ Add Media`** → pick **`Koi.Pond.pkg`** → apply (**`0` browser processes · `~7–11 MB` texture VRAM**; 3 looping koi, 12 spring-driven flora, bare-desktop tap/scatter & WASAPI bass ripples).

### Trust the Process — Original Static Pack (`2560×1600`, 9 PNGs)
<p align="center">
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/trust-the-process-pack-v1">
    <img src="https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/trust-the-process-pack-v1/trust-the-process-preview.jpg" alt="Trust the Process — 2560x1600 Wallpaper Pack © 2026 Ritesh" width="600" />
  </a>
</p>

- **Download:** [**`Trust-the-Process-2560x1600-v1.zip`** (`45.1 MB` · 9 lossless PNGs · `0%` GPU)](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/trust-the-process-pack-v1) — **© 2026 Ritesh (Bas1c Visuals), All Rights Reserved.** Free to download for personal desktop/lock-screen use; do not sell, re-upload, or redistribute without written permission.

---

## Screenshots

<sub>Real `v3.1` Bloom Studio UI captures (`1080×720`) using built-in D3D11 HLSL shaders and watermarked © Bas1c Visuals Cosmic previews.</sub>

| | |
| :---: | :---: |
| <img src=".github/assets/v3-1/05-studio-dark.jpg" alt="Dark Dashboard & Live Telemetry" width="100%" /><br/><sub>**Dark + Teal Dashboard** — Live telemetry pill, `Static · Live · Shaders · Packages` tabs, drag-to-display cards & Clock button.</sub> | <img src=".github/assets/v3-1/06-studio-light-shaders.jpg" alt="Light Mode & 12 HLSL Shaders" width="100%" /><br/><sub>**Light + Indigo · Shaders** — 12 native D3D11 HLSL shaders with Speed / Glow / Hue / Accent controls.</sub> |
| <img src=".github/assets/v3-1/07-clock-studio-split.jpg" alt="Split Clock Studio" width="100%" /><br/><sub>**Split Clock Studio** — Pinned `16:9` drag preview, 4 SDF faces + System Font atlas & Custom hex color picker.</sub> | <img src=".github/assets/v3-1/04-setup-how-it-works.jpg" alt="How It Works Setup" width="100%" /><br/><sub>**Interactive Setup** — Zero-stroke onboarding with transparent per-mode renderer & memory specs.</sub> |

<details>
<summary><strong>More screenshots (Setup, Settings, Scenes & 8 Cosmic Packs)</strong></summary>

| | |
| :---: | :---: |
| <img src=".github/assets/v3-1/01-setup-intro.jpg" alt="Setup Intro" width="100%" /><br/><sub>**Setup Intro**</sub> | <img src=".github/assets/v3-1/02-setup-appearance.jpg" alt="Setup Appearance" width="100%" /><br/><sub>**Appearance & 5 Accents**</sub> |
| <img src=".github/assets/v3-1/03-setup-autopilot.jpg" alt="Setup Autopilot" width="100%" /><br/><sub>**Autopilot & Opt-In Web**</sub> | <img src=".github/assets/v3-1/08-settings-dark.jpg" alt="Settings Sheet" width="100%" /><br/><sub>**Settings Sheet**</sub> |
| <img src=".github/assets/v3-1/09-scenes-rotation.jpg" alt="Scenes & Rotation" width="100%" /><br/><sub>**Scenes & Rotation**</sub> | <img src=".github/assets/cosmic-previews/02_emerald_veil_preview.jpg" alt="Cosmic Vault Preview" width="100%" /><br/><sub>**Cosmic Vault (`1K / 2K / 4K` RAM-only)** · *© Bas1c Visuals*</sub> |

</details>

---

## Architecture & Benchmarks

```mermaid
flowchart LR
    subgraph Engine ["Always-On Native Rust Engine (~2.75 MB x64)"]
        MF["D3D11 + DirectComposition + Media Foundation"]
        Pkg["Native PKGV00xx + WE-GLSL + Ripple Engine"]
        Clk["Universal Clock Overlay (0 Cost When Off)"]
        Vault["Encrypted Cosmic Vault → RAM Stream"]
    end
    subgraph UI ["On-Demand Studio UI (Closed = Destroyed)"]
        WV["OS WebView2 (via wry)"]
    end
    Vault --> MF
    Pkg --> MF
    WV <-->|"Strict origin-checked IPC"| Engine
```

| Mode | Engine / Implementation | Measured Resource Profile | Limits |
| :--- | :--- | :--- | :--- |
| **Static** | `IDesktopWallpaper` / native Linux & macOS | **0% GPU**, `0` browser processes | Still images only |
| **Live Video** | D3D11 + Media Foundation (`1` shared decoder) | ~33 MB per active 4K frame; **Sync All** shares 1 decoder | Linux uses `mpvpaper`/`mpv`; macOS planned |
| **Shaders** | 12 built-in + custom `.hlsl` (`ps_5_0`) + opt-in WASAPI | Tiny GPU draw, `0` browser processes | Windows D3D11 only |
| **Ripple `.pkg`** | 2-pass D3D11 water shader, sprites & spring flora (`ripple_player.rs`) | **~7–11 MB texture VRAM**, `0` browser processes | Windows D3D11 only |
| **Packages (`.pkg`)** | Streaming `PKGV00xx`, LZ4/`TEXV`, `MDLS0004` GPU skinning, 19-string physics, WE-GLSL → HLSL, in-memory `.ogg` | **43–192 MB VRAM** (68-layer 4K scene, `720p–4K`), `0` browser processes | Sideload-only; no arbitrary SceneScript JS VM |
| **HTML Pages** *(Off)* | Opt-in isolated WebView2 + `127.0.0.1:0` loopback | ~150–300 MB+ RAM while active | Windows only; OFF by default |
| **Universal Clock** | Inline shader SDF / DirectComposition overlay (`u_clock_rgb`) | `0` VRAM when off; 80–95% pixel early-out | Windows D3D11 |

> **Dual-display benchmark context** *(measured on **AMD Ryzen 9 8940HX · NVIDIA RTX 5060 Laptop GPU / Radeon 610M · `2560×1600` + `1920×1080`**, 68-layer `.pkg` on Display 1 + HLSL shader on Display 2)*: optimizing bone skinning, dynamic constant buffers, and state-bind caching reduced single-core CPU usage from **`23–30%` → `~14%`** and working set RAM from **`56.4 MB` → `42.8 MB`**.

### Platform Support

| Feature | Windows (`x64` / `ARM64`) | Linux (`x64` / `ARM64`) | macOS (`ARM64`) |
| :--- | :---: | :---: | :---: |
| Static Wallpapers | `IDesktopWallpaper` | `gsettings`, `plasma`, `swww`, `swaybg`, `feh` | `osascript` |
| Live Video | D3D11 + DirectComposition + MF | `mpvpaper` (Wayland) / `mpv` (X11) | Planned |
| Shaders, `.pkg` & Clock | Native D3D11 | — | — |
| Auto-Pause (Battery / Fullscreen / Lock) | Fullscreen, Battery, Lock | Battery (`/sys/class/power_supply`) | Battery (`pmset`) |

---

## Quick Links & Authoring

- **Create your own `.pkg` Ripple Packs, `.ripple.json` sidecars, `.hlsl` shaders & HTML5 scenes:** **[`docs/AUTHORING.md`](docs/AUTHORING.md)**
- **Full release history (`v1.0` → `v3.2.0`):** **[`CHANGELOG.md`](CHANGELOG.md)**
- **Keyboard shortcuts:** `Space` pause · `M` mute · `G` Eco 30 FPS · `Ctrl+F` search · `Esc` close · global `Ctrl+Alt+Shift + P/N/M/E` (opt-in)
- **Build from source:** `.\build.ps1 -Arch x64` (Windows) · `cargo build --release` (Linux with `libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev`, macOS)

---

## Roadmap

### Shipped (`v3.2.0`)
- [x] `~2.75 MB` native Rust engine with high-Hz `CreateWaitableTimerExW` pacing & single-decode multi-monitor sync
- [x] Native sideloaded `.pkg` D3D11 renderer (`MDLS0004` GPU skinning, 19-string physics, WE-GLSL → HLSL, in-memory audio)
- [x] Single-file `.pkg` Ripple Packs + `.ripple.json` sidecars with auto `480×270` thumbnails & free `Koi Pond.pkg`
- [x] 12 D3D11 HLSL shaders + custom `.hlsl` + opt-in WASAPI audio reactivity
- [x] Universal Clock Studio (5 faces incl. System Font + Custom hex color picker)
- [x] Scenes / Profiles, Playlists, Day/Night scheduling, live RAM/VRAM telemetry & encrypted Cosmic Vault (`1K/2K/4K`)
- [x] Green CI across `windows`, `linux-x64`, `linux-arm64`, and `macos-arm64`

### Planned Next
- [ ] **Event-driven fullscreen pause** (`SetWinEventHook`) for instant Game Mode handoff
- [ ] **Open-source code signing** (e.g. SignPath) to eliminate Windows SmartScreen prompts
- [ ] **Cross-platform `wgpu` shader & ripple backend** for native Linux and macOS animated wallpapers
- [ ] **Reproducible side-by-side benchmark suite** vs. Wallpaper Engine & Lively on documented hardware

---

## Support & License

Free, ad-free, and MIT-licensed ([`LICENSE`](LICENSE)). Built independently by **BAS1C VISUALS** (Ritesh Bera). Contributions: [`CONTRIBUTING.md`](CONTRIBUTING.md) · Security: [`SECURITY.md`](SECURITY.md) · [Issues](https://github.com/Bas1cVisuals/Bloom-Studio/issues) · [Discussions](https://github.com/Bas1cVisuals/Bloom-Studio/discussions).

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
</p>
