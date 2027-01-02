<p align="center">
  <img src=".github/assets/banner.png" alt="Bloom Studio" width="100%" />
</p>

<p align="center">
  <a href="https://apps.microsoft.com/detail/9MVGK69R2WX5">
    <img src="https://img.shields.io/badge/Microsoft%20Store-Free%20%26%20Signed-0078D4?style=for-the-badge&logo=windows&logoColor=white&labelColor=18181b" alt="Get it on Microsoft Store" />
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
    <img src="https://img.shields.io/github/license/Bas1cVisuals/Bloom-Studio?style=for-the-badge&label=License&color=f4f4f5&labelColor=18181b" alt="MIT License" />
  </a>
</p>

<p align="center">
  <strong>A small, free live wallpaper app for Windows, Linux, and macOS.</strong><br/>
  No Electron. No accounts. No ads. Closes cleanly to the tray.
</p>

<p align="center">
  <a href="https://apps.microsoft.com/detail/9MVGK69R2WX5"><strong>Microsoft Store (recommended)</strong></a> ·
  <a href="#download"><strong>All Downloads</strong></a> ·
  <a href="https://bloomstudio.bas1cvisuals.online/"><strong>Website</strong></a> ·
  <a href="#free-wallpaper-packs"><strong>Free Packs</strong></a> ·
  <a href="#how-this-was-made"><strong>How It Was Made</strong></a> ·
  <a href="#screenshots"><strong>Screenshots</strong></a> ·
  <a href="CHANGELOG.md"><strong>Changelog</strong></a>
</p>

<p align="center">
  <img src=".github/assets/preview.jpg" alt="Bloom Studio main window" width="100%" />
</p>

---

## Why I made this

I am a video editor and visual artist, not a full-time systems programmer. I wanted looping videos, simple shaders, and a clean clock on my two monitors without leaving a heavy browser-based wallpaper app running in the background while editing or gaming.

Everything here is free and MIT-licensed. If you just want to try it on Windows without warnings, grab it from the **Microsoft Store** (Microsoft signs the MSIX package automatically).

---

## Download

**Windows 10 / 11 (easiest, signed, auto-updates):**
- [**Get Bloom Studio on the Microsoft Store**](https://apps.microsoft.com/detail/9MVGK69R2WX5) (`x64`)

**Or install with [Scoop](https://scoop.sh/):**
```powershell
scoop bucket add bloom https://github.com/Bas1cVisuals/scoop-bloom
scoop install bloom-studio
```

**Direct downloads from GitHub Releases (`v3.2.0`):**

| Platform | Arch | Installer | Portable |
| :--- | :--- | :--- | :--- |
| Windows 10 / 11 | `x86_64` | [`BloomStudio-Setup-x86_64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-Setup-x86_64.exe) | [`Bloom-Studio-windows-x86_64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/Bloom-Studio-windows-x86_64.exe) |
| Windows 11 on ARM | `ARM64` | [`BloomStudio-Setup-arm64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-Setup-arm64.exe) | [`Bloom-Studio-windows-arm64.exe`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/Bloom-Studio-windows-arm64.exe) |
| Ubuntu / Debian | `x86_64` | [Latest `.deb` (`amd64`)](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest) | [`bloom-studio-linux-x86_64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/bloom-studio-linux-x86_64.tar.gz) |
| Linux ARM64 | `ARM64` | [Latest `.deb` (`arm64`)](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest) | [`bloom-studio-linux-arm64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/bloom-studio-linux-arm64.tar.gz) |
| macOS | `ARM64` | [`BloomStudio-macOS-arm64.dmg`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/BloomStudio-macOS-arm64.dmg) | [`bloom-studio-macos-arm64.tar.gz`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/latest/download/bloom-studio-macos-arm64.tar.gz) |

*Note on Windows SmartScreen:* Direct GitHub `.exe` downloads are still unsigned, so Windows may warn on first run. If you want a signed install with zero popup, use the **Microsoft Store** link above. Every GitHub release also includes `SHA256SUMS.txt`.

*Note on older installs:* Upgrading automatically moves your saved data from `%LOCALAPPDATA%\Aurapaper\` to `%LOCALAPPDATA%\BloomStudio\`.

---

## What it does (and what it does not do yet)

- **Windows (`x64` / `ARM64`):** Static images (`0%` GPU), live video via Direct3D 11 + Media Foundation, 12 built-in HLSL shaders + custom `.hlsl`, optional audio reactivity, single-file `.pkg` scenes (like the free Koi Pond pack), a clock overlay on any wallpaper style, folder auto-rotate, optional Windows accent color sync, and auto-pause for fullscreen apps, battery, and lock screen.
- **Linux (`x64` / `ARM64`):** Static wallpapers plus live video through `mpvpaper` or `mpv`.
- **macOS (`ARM64`):** Static wallpapers only right now.
- **Multi-monitor:** Synced displays share one decoder, and matching displays share one DirectComposition swapchain directly. The settings window uses Windows WebView2 only while it is open and shuts down when closed to the tray.
- **Optional HTML pages:** Off by default because web pages use a lot more RAM (`150-300 MB+`).

### Honest limits
- Not a 1:1 replacement for Wallpaper Engine's huge Steam Workshop or SceneScript JS.
- Paid Wallpaper Engine is already very well optimized on VRAM (someone on Reddit measured `111 MB` VRAM on their setup vs `143 MB` on our `v3.1.2` build before shared swapchain support in `v3.2.0`). I test changes on my own machine and share real numbers instead of pretending this is magic.
- macOS GitHub builds occasionally get cancelled in GitHub's free runner queue, so a release can sometimes lag on Mac `.dmg`.

---

## How this was made

Being upfront since people fairly ask about this:

I designed the app, chose the layout and features, made the visual packs and artwork, tested every build on my own dual-monitor laptop, and used **AI coding tools** heavily to write and debug the Rust, HLSL, and UI code along the way.

That makes shipping a native app like this possible as a solo visual artist, and it also means there will be rough edges to keep improving. Everything is open source under MIT so anyone can read the code, point out real bugs (which already helped improve `v3.2.0`), fork it, or skip it.

---

## What changed in `v3.2.0`

- Live on the **Microsoft Store** (free, signed MSIX, auto-updates).
- Shared DirectComposition swapchain when synced displays match resolution and fit mode.
- **Folder auto-rotate** inside Scenes & Playlists (images, videos, or `.pkg` files).
- **Optional Windows accent color sync** (off by default, restores your previous color when turned off).
- Direct download/install button on the top update banner and cleaner release notes.
- Full cleanup from the old `Aurapaper` / `boom-studio` names to `bloom-studio` (with automatic data migration).

Full history: [`CHANGELOG.md`](CHANGELOG.md)

---

## Free wallpaper packs

These are separate from the core app so the main binary stays around `~2.75 MB`.

### Koi Pond (`Koi.Pond.pkg`, 1.30 MB)
<p align="center">
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1">
    <img src="https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/koi-pond-pack-v1/koi-pond-preview.jpg" alt="Koi Pond preview" width="560" />
  </a>
</p>

Single-file interactive pond with 3 swimming koi, floating lotus/lily pads, mouse-tap ripples, and optional bass-reactive ripples. Download from [koi-pond-pack-v1](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1), click **+ Add Media**, and pick `Koi.Pond.pkg`.

### Trust the Process (9 static `2560x1600` PNGs)
<p align="center">
  <a href="https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/trust-the-process-pack-v1">
    <img src="https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/trust-the-process-pack-v1/trust-the-process-preview.jpg" alt="Trust the Process preview" width="560" />
  </a>
</p>

Download from [trust-the-process-pack-v1](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/trust-the-process-pack-v1). Original art by Ritesh Bera (Bas1c Visuals), free for personal use (please do not sell or re-upload).

---

## Screenshots

| | |
| :---: | :---: |
| <img src=".github/assets/v3-2/01-dashboard-dark.jpg" alt="Bloom Studio v3.2.0 Dashboard" width="100%" /><br/><sub>`v3.2.0` dashboard with Koi Pond (Ripple), shared sync & Cosmic bar</sub> | <img src=".github/assets/v3-1/06-studio-light-shaders.jpg" alt="Light Mode and Shaders" width="100%" /><br/><sub>Light theme & shaders tab</sub> |
| <img src=".github/assets/v3-2/02-settings-dark.jpg" alt="Settings with Windows Accent Sync" width="100%" /><br/><sub>Settings (Windows accent color sync & power controls)</sub> | <img src=".github/assets/v3-2/03-scenes-folder-rotate.jpg" alt="Scenes and Folder Auto-Rotate" width="100%" /><br/><sub>Scenes, playlists & folder auto-rotate</sub> |

<details>
<summary>More screenshots</summary>

| | |
| :---: | :---: |
| <img src=".github/assets/v3-1/07-clock-studio-split.jpg" alt="Clock Studio" width="100%" /> | <img src=".github/assets/v3-1/01-setup-intro.jpg" alt="Setup Intro" width="100%" /> |
| <img src=".github/assets/v3-1/02-setup-appearance.jpg" alt="Appearance" width="100%" /> | <img src=".github/assets/v3-1/03-setup-autopilot.jpg" alt="Autopilot" width="100%" /> |

</details>

---

## Notes & numbers from my laptop

Tested on **AMD Ryzen 9 8940HX · RTX 5060 Laptop GPU / Radeon 610M · `2560x1600` + `1920x1080`**:

- Windows x64 binary: **`~2.75 MB`** (`bloom-studio.exe`, `v3.2.0`), Microsoft Store MSIX: **`1.47 MB`**
- Dual-display test (68-layer `.pkg` on Display 1 + HLSL shader on Display 2): **`~42.8 MB` working set RAM**, **`~14%` of 1 CPU core**, `0` browser processes once the settings window is closed
- Static wallpapers: **`0%` GPU**
- Koi Pond `.pkg`: **`~7-11 MB` texture VRAM** (+ swapchain)

Your numbers will vary depending on GPU drivers, monitor resolution, and codec.

---

## Build from source & docs

- **Windows:** `.\build.ps1 -Arch x64`
- **Linux:** `cargo build --release` (needs `libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev`)
- **macOS:** `cargo build --release`
- **Shortcuts:** `Space` pause · `M` mute · `G` Eco 30 FPS · `Ctrl+F` search · `Esc` close
- **Pack & shader docs:** [`docs/AUTHORING.md`](docs/AUTHORING.md)
- **Code signing policy:** [`CODE_SIGNING_POLICY.md`](CODE_SIGNING_POLICY.md)
- **Contributing / Security:** [`CONTRIBUTING.md`](CONTRIBUTING.md) · [`SECURITY.md`](SECURITY.md)

---

## Support & License

Free and MIT-licensed ([`LICENSE`](LICENSE)). Made by **Ritesh Bera** ([BAS1C VISUALS](https://bas1cvisuals.online/)).
Bugs, honest feedback, and feature ideas are always welcome in [Issues](https://github.com/Bas1cVisuals/Bloom-Studio/issues) and [Discussions](https://github.com/Bas1cVisuals/Bloom-Studio/discussions).

<p align="center">
  <a href="https://bloomstudio.bas1cvisuals.online/donate.html">
    <img src="https://img.shields.io/badge/UPI-riteshbera%40kotakbank-2dd4bf?style=for-the-badge&logoColor=09090b&labelColor=18181b" alt="Donate via UPI" />
  </a>
  <a href="https://www.patreon.com/RiteshBera">
    <img src="https://img.shields.io/badge/Patreon-RiteshBera-FF424D?style=for-the-badge&logo=patreon&logoColor=white" alt="Patreon" />
  </a>
  <a href="https://github.com/sponsors/Bas1cVisuals">
    <img src="https://img.shields.io/badge/GitHub%20Sponsors-@Bas1cVisuals-DB61A2?style=for-the-badge&logo=githubsponsors&logoColor=white" alt="GitHub Sponsors" />
  </a>
</p>
