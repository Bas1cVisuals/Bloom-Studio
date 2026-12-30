# Changelog

All notable changes to **Bloom Live Wallpaper Studio** are documented here.

## `v3.1.2` — Single-File `.pkg` Ripple Packs & Docs Cleanup (`2026-12-30`)
- **Single-file `.pkg` Ripple Pack support:** `PKGV00xx` archives containing `ripple.json` now import directly through **`+ Add Media`** (zero unzipping, zero loose folders) and stream assets straight from RAM inside native Direct3D 11.
- **Automatic preview thumbnails:** Extracts embedded `preview.jpg` (or background fallback) for both `.pkg` Ripple Packs and loose `.ripple.json` sidecars into the `480×270` JPEG thumbnail cache.
- **File picker fix:** Added `.json` to the **`+ Add Media`** filter alongside `.pkg` and `.hlsl`.
- **Docs & link audit:** Fixed the broken macOS download table link (`BoomStudio-macOS-arm64.dmg` → `BloomStudio-macOS-arm64.dmg`), removed already-shipped items from *Planned Next*, added hardware specs to dual-display benchmarks, and moved history & authoring specs into `CHANGELOG.md` and `docs/AUTHORING.md`.
- **Companion pack:** Updated [`koi-pond-pack-v1`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1) to ship single-file `Koi Pond.pkg` (`1.30 MB`).

## `v3.1.1` — High-Hz Pacing, GPU Bone Skinning, Ripple Engine & macOS `.dmg` Fix (`2026-12-30`)
- **High-Hz frame pacing:** Replaced coarse timers with `CreateWaitableTimerExW` (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`) capped per monitor refresh rate (up to `120 Hz`, `0%` CPU when parked, no burst catch-up ticks) plus `D3D11_USAGE_DYNAMIC` (`Map(WRITE_DISCARD)`) constant buffers.
- **Native `.pkg` engine upgrades (sideload-only):** Generic `MDLS0004` GPU bone skinning + cloth/hair spring solver (`pkg_bones.rs`, static rest-mesh fallback on malformed rigs), exact 19-string physics sweep (`pkg_physics.rs`), modularized renderer/preview (`pkg_player.rs`, `pkg_preview.rs`), particle foundation (`pkg_particles.rs`), and expanded in-memory audio (`pkg_audio.rs`).
- **Interactive water-ripple engine (`ripple_player.rs`):** 2-pass D3D11 shader with up to 12 expanding concentric ripples, caustics, Catmull-Rom swimming sprite loops (S-curve tail waves, 5-tap blurred underwater shadows, crest glints, tap-to-scatter), 12-slot spring-driven floating flora (`pad`, `lotus`, `bud`, `plant`), bare-desktop mouse tap/glide, and WASAPI audio-reactive bass ripples. Pinned `ripple_*` cards stay protected under **Shaders**.
- **Clock Studio custom color & optimizations:** Native zero-stroke `<input type="color">` picker + uppercase hex readout with perceptual auto-contrast (`u_clock_rgb`), rAF-throttled live updates, cached RTV, and tight bounding-box early-out.
- **Mouse On/Off gating:** Always-visible **Mouse interaction** setting + top-bar **`Mouse On` / `Mouse Off`** toggle; skips `GetCursorPos` completely when Off and restricts hover to bare desktop (`150 ms` cached `WindowFromPoint`).
- **Cross-platform CI & macOS `.dmg` fix:** Fixed `BoomStudio-macOS-arm64.dmg` → `BloomStudio-macOS-arm64.dmg` upload path in `release.yml`, enforced `if-no-files-found: error` across all release uploads, added `LSMinimumSystemVersion` (`12.0`), cleaned non-Windows clippy/compile lints, and enabled `macos-arm64` in CI on every push and PR.

## `v3.1.0` — Native `.pkg` Engine, Universal Clock Studio & Live Telemetry (`2026-12-30`)
- Added streaming `PKGV00xx` reader (`src/pkg_engine.rs`) with pure-Rust LZ4 / `TEXV` decoding, display-native VRAM scaling (`720p–4K`), WE-GLSL → HLSL transpiler (`src/pkg_shader.rs`), and in-memory `.ogg/.mp3/.wav` playback via Media Foundation.
- Extended **Universal Clock Studio** to every wallpaper style with a split side-by-side pinned `16:9` drag preview, 4 SDF faces (`Quartz`, `Tube`, `Matrix 5×7`, `Analog`), and System Font glyph atlas.
- Added live RAM/VRAM/browser-process telemetry pill (`K32GetProcessMemoryInfo`) active only while Studio is open.
- Added interactive **How It Works** setup guide; kept optional WebView2 **HTML Pages** OFF by default.
- Added 9 real UI screenshots across `README.md` and the website.

## `v3.0.0` — Zero-Stroke Overhaul (`2026-12-29`)
- **Performance & responsiveness:** Moved config saves to a coalescing background atomic writer, cached thumbnails (`max-age=3600`), diffed `.active` grid/monitor states in place with 0 ms optimistic clicks, and deferred `trim_memory()` until close-to-tray (or manual **Trim RAM**).
- **Zero-Stroke tonal UI:** Replaced wireframe borders and CSS blurs with layered Obsidian (`#08080a`) and Ceramic (`#f3f3f6`) surfaces, concentric corners (`24 → 20 → 14 → 10 → pill`), custom thin scrollbars, inline SVG icons, floating toast bar, and 5 harmonized accents (`Teal`, `Mono`, `Indigo`, `Amber`, `Rose`).
- **Control & reliability:** Removed automatic wallpaper application on fresh launch; rebuilt locked-stage onboarding with zero inline `style=` attributes (strict CSP); added 12 native D3D11 HLSL shaders, Scenes, Playlists, Day/Night scheduling, and opt-in global hotkeys (`Ctrl+Alt+Shift + P/N/M/E`).

## `v2.2.0` – `v2.2.2` — Encrypted Cosmic Vault & Auto-Updater
- Added the 8-item **Signature Cosmic Collection** (`BLMPAK01`, SHA-256 CTR) with per-tier `1K / 2K / 4K` offline caching and RAM-only playback (`SHCreateMemStream`).
- Added live GitHub Releases update checking with `SHA256SUMS.txt` and Ed25519 signature verification plumbing.

## `v1.0.0` – `v2.1.0` — Foundation (`Aura Paper` → `Boom Studio` → `Bloom Studio`)
- Evolved from a minimal native Rust + D3D11 + DirectComposition + Media Foundation prototype into **Bloom Live Wallpaper Studio**, introducing the Single-Decode Shared Multi-Monitor Engine, 3-tier wide-codec thumbnailing, Adaptive Glow Bento UI, drag-to-display cards, and Inno Setup / `.deb` / `.tar.gz` packaging.
