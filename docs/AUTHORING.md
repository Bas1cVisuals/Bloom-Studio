# Sideloading & Authoring Guide

Bloom Studio is strictly a **local sideloader** — zero third-party copyrighted `.pkg` archives are bundled. Everything below runs natively on **Windows Direct3D 11** with zero Chromium in default modes.

---

## 1. Single-File `.pkg` Ripple Packs (Beginner-Friendly)

Starting in **`v3.1.2`**, Bloom Studio supports self-contained `PKGV0022` `.pkg` archives containing a `ripple.json` manifest — one file, automatic `480×270` thumbnail, zero unzipping, zero loose folders:

1. Download **`Koi Pond.pkg`** from [`koi-pond-pack-v1`](https://github.com/Bas1cVisuals/Bloom-Studio/releases/tag/koi-pond-pack-v1).
2. Open **Bloom Studio** → click **`+ Add Media`** → pick **`Koi Pond.pkg`**.
3. Click the card under **Packages** to apply it.
4. Enable **Mouse On** (or **Settings → Mouse interaction**) for bare-desktop ripples, koi tap-to-scatter, and lily pad/lotus dip physics.
5. Enable **Settings → Audio-reactive shaders & scenes** for WASAPI bass-triggered pond ripples.

### Archive Layout (`PKGV0022`)
```
ripple.json           # Required scene manifest
preview.jpg           # Optional (auto-used for 480×270 card thumbnail)
assets/bg.jpg         # Pond / water background
assets/fish.png       # Optional top-down transparent sprites (head pointing UP / -Y)
```

Binary format (all integers little-endian):
```
u32 magic_len (8) | "PKGV0022" | u32 entry_count
repeated entry_count times:
  u32 name_len | utf8 name | u32 offset (from end of table) | u32 size
concatenated raw entry bytes
```

---

## 2. Loose `.ripple.json` Sidecars

For rapid iteration while designing a scene, keep your background image, optional sprites, and `MyScene.ripple.json` side by side and either drop `MyScene.ripple.json` onto Studio or pick it via **`+ Add Media`**:

```json
{
  "image": "koi_pond/pond_bg.jpg",
  "water_intensity": 1.0,
  "caustics": 0.45,
  "audio_ripples": true,
  "sprites": [
    {
      "image": "koi_pond/koi.png",
      "scale": 0.36,
      "speed": 0.035,
      "swim_rate": 3.0,
      "phase": 0.0,
      "path": [[0.52, 0.26], [0.62, 0.44], [0.52, 0.65], [0.38, 0.48]]
    }
  ],
  "pads": [
    { "pos": [0.18, 0.20], "radius": 0.13, "phase": 0.3, "kind": "lotus" },
    { "pos": [0.31, 0.26], "radius": 0.14, "phase": 1.9, "kind": "pad" }
  ],
  "emitters": [[0.50, 0.52]]
}
```

- **Sprite orientation:** Head faces straight UP (`-Y` in UV); the engine computes tangent heading along closed Catmull-Rom `path` points and adds S-curve tail undulation + 5-tap blurred underwater shadows + ripple crest glints.
- **Flora `kind` values:** `"pad"` (gliding lily pad), `"lotus"` (stiffer anchored bloom with lean/tilt), `"bud"` (livelier sway), `"plant"` (underwater swaying weeds/reeds). Up to `12` flora and `6` sprites.
- **Thumbnail lookup:** Uses sibling `preview.{jpg,png,webp,jpeg}` if present, otherwise falls back to `"image"`.

---

## 3. Custom Native `.hlsl` Shaders (D3D11 `ps_5_0`)

Drop or pick any `.hlsl` file (up to `256 KB`) via **`+ Add Media`**. Write a minimal `renderShader(float2 uv)` function to get automatic thumbnails, Universal Clock Studio, and live **Speed / Glow / Hue / Accent** controls:

```hlsl
// Uniforms: u_res, u_time, u_intensity, u_accent, u_hue, u_sync_accent
// Interactive: u_mouse = (nx, ny, smooth_nx, smooth_ny), u_audio = (bass, mid, treble, rms)
float4 renderShader(float2 uv) {
    float beat = u_audio.x * 0.35;
    float wave = 0.5 + 0.5 * sin(uv.x * 12.0 + u_time);
    return float4(uv.x * (0.2 + beat), uv.y * 0.3 + wave * 0.1, 0.35, 1.0);
}
```

Full `float4 ps_main(VSOut inp) : SV_Target` pixel shaders (with or without your own `cbuffer Params : register(b0)`) are also supported.

---

## 4. Sideloaded Wallpaper Engine `.pkg` Archives

Dropping or picking a Wallpaper Engine `.pkg` streams its `PKGV00xx` archive with **zero temp disk extraction**:
- Embedded `.mp4/.webm/.mkv` videos import directly for Media Foundation playback.
- `scene.json` packages run **natively on Direct3D 11** with pure-Rust LZ4 / `TEXV` decoding, display-native VRAM scaling (`720p–4K`), `MDLS0004` GPU bone skinning / cloth & hair sway (`pkg_bones.rs`), 19-string physics (`pkg_physics.rs`), WE-GLSL → HLSL shader transpilation (`src/pkg_shader.rs`), particle foundation (`pkg_particles.rs`), and in-memory `.ogg/.mp3/.wav` audio via Media Foundation.
- **Honest limits:** Arbitrary SceneScript JS VMs are not executed natively.

---

## 5. Optional HTML5 / WebGL2 / 3D Scene Folders *(OFF by Default)*

Enable **Settings → HTML Pages (optional WebView2)**, then click **Add Scene** (or drop a folder). Bloom starts an isolated, token-protected loopback server (`127.0.0.1:0`, Range `206`, path-traversal guard, zero Node.js) and spawns an on-demand WebView2 host (destroyed when switching away). Auto-detects:
- `bloom-scene.json` (`{ "name": "...", "entry": "index.html", "preview": "preview.jpg" }`)
- Wallpaper Engine `project.json` (`type: "web"` → interactive scene, `type: "video"` → native video)
- Direct `index.html` or `web/index.html`

Scenes can read `window.__bloom.audio` (`[bass, mid, treble, rms]`) or define `window.onBloomAudio(b, m, t, r)`. Global Pause/Mute/Volume automatically suspend `<audio>`, `<video>`, `AudioContext`, and `requestAnimationFrame`.
