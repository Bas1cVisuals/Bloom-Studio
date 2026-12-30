//! Streaming pure-Rust reader and decoder for Wallpaper Engine `PKGV00xx` scene archives.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_PKG_ENTRIES: u32 = 50_000;
const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TEX_DIM: u32 = 8192;
const MAX_MDL_VERTS: usize = 250_000;
const MAX_MDL_INDICES: usize = 750_000;

#[derive(Debug, Clone, Copy)]
pub struct PkgEntry {
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum TexFormat {
    Rgba8,
    Bc1,
    Bc2,
    Bc3,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct DecodedTexture {
    pub width: u32,
    pub height: u32,
    pub format: TexFormat,
    /// Raw Wallpaper Engine `.tex` header flags (`0x1` = no interpolation/POINT, `0x2` = clamp UV).
    pub flags: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgVertex {
    pub x: f32,
    pub y: f32,
    pub u: f32,
    pub v: f32,
    /// Root-pinned GPU cloth/hair sway weight in `[0.0, 1.0]` derived from `MDLV0023` bone weights.
    pub sway: f32,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgBone {
    pub parent: i32,
    pub local_mat: [f32; 16],
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgSkinVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub bidx: [u32; 4],
    pub bwgt: [f32; 4],
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgMesh {
    pub vertices: Vec<PkgVertex>,
    pub indices: Vec<u32>,
    pub bones: Vec<PkgBone>,
    pub skin_verts: Vec<PkgSkinVertex>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum PkgBlend {
    Opaque,
    Alpha,
    Additive,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum PkgShaderKind {
    Standard,
    Custom {
        name: String,
        vert_entry: String,
        frag_entry: String,
    },
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgLayer {
    #[allow(dead_code)]
    pub name: String,
    pub tex_entry: String,
    pub tex_entries: Vec<String>,
    pub shader_kind: PkgShaderKind,
    pub combos: HashMap<String, i32>,
    pub const_values: HashMap<String, [f32; 4]>,
    pub mdl_entry: Option<String>,
    pub origin_x: f32,
    pub origin_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub width: f32,
    pub height: f32,
    pub alpha: f32,
    pub parallax_x: f32,
    pub parallax_y: f32,
    pub blend: PkgBlend,
    /// True for initially hidden eclipse/gather overlays activated by a double-tap.
    pub eclipse_fx: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PkgProperty {
    pub key: String,
    pub label: String,
    pub kind: String, // "slider" | "bool" | "combo" | "color"
    pub value: f32,
    pub min: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgMoonSpec {
    pub center_x: f32,
    pub center_y: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum PkgParticleKind {
    Wildfire,
    Ember,
    Ash,
    Fog,
    Dust,
    Spark,
    SlashTrail,
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgParticleEmitter {
    pub kind: PkgParticleKind,
    pub origin_x: f32,
    pub origin_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub alpha: f32,
    pub size_mul: f32,
    #[allow(dead_code)]
    pub count_mul: f32,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgSceneSpec {
    pub ortho_w: f32,
    pub ortho_h: f32,
    pub clear_color: [f32; 3],
    pub layers: Vec<PkgLayer>,
    pub particles: Vec<PkgParticleEmitter>,
    pub moon: Option<PkgMoonSpec>,
    #[allow(dead_code)]
    pub puppet_count: usize,
    #[allow(dead_code)]
    pub shader_count: usize,
    #[allow(dead_code)]
    pub audio_count: usize,
}

/// Zero-extraction streaming reader over a Wallpaper Engine `PKGV00xx` archive.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct PkgArchive {
    file: File,
    data_base: u64,
    entries: HashMap<String, PkgEntry>,
    pub shader_count: usize,
    pub audio_count: usize,
}

fn read_u32_le(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn norm_key(name: &str) -> String {
    name.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl PkgArchive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let file_len = file.metadata()?.len();

        let magic_len = read_u32_le(&mut file).context("read PKGV magic length")?;
        if !(4..=32).contains(&magic_len) {
            bail!("Invalid .pkg header length.");
        }
        let mut magic = vec![0u8; magic_len as usize];
        file.read_exact(&mut magic)?;
        if !magic.starts_with(b"PKGV") {
            bail!("Missing PKGV signature.");
        }

        let count = read_u32_le(&mut file)?;
        if count > MAX_PKG_ENTRIES {
            bail!("Package entry count exceeds limit ({count}).");
        }

        let mut raw_entries = Vec::with_capacity(count.min(4096) as usize);
        let mut shader_count = 0usize;
        let mut audio_count = 0usize;
        for _ in 0..count {
            let nlen = read_u32_le(&mut file)?;
            if nlen == 0 || nlen > 1024 {
                bail!("Invalid .pkg entry name length.");
            }
            let mut nbuf = vec![0u8; nlen as usize];
            file.read_exact(&mut nbuf)?;
            let name = String::from_utf8_lossy(&nbuf).into_owned();
            let offset = read_u32_le(&mut file)? as u64;
            let size = read_u32_le(&mut file)? as u64;
            let key = norm_key(&name);
            if key.ends_with(".frag") || key.ends_with(".vert") {
                shader_count += 1;
            } else if key.ends_with(".ogg") || key.ends_with(".mp3") || key.ends_with(".wav") {
                audio_count += 1;
            }
            raw_entries.push((key, PkgEntry { offset, size }));
        }

        let data_base = file.stream_position()?;
        let mut entries: HashMap<String, PkgEntry> = HashMap::with_capacity(raw_entries.len());
        for (key, entry) in raw_entries {
            let end = data_base
                .checked_add(entry.offset)
                .and_then(|v| v.checked_add(entry.size));
            if end.is_none_or(|e| e > file_len) {
                continue;
            }
            // Prefer the largest entry when duplicate virtual paths exist (e.g. material pass JSON vs stub).
            match entries.get(&key) {
                Some(prev) if prev.size >= entry.size => {}
                _ => {
                    entries.insert(key, entry);
                }
            }
        }

        Ok(Self {
            file,
            data_base,
            entries,
            shader_count,
            audio_count,
        })
    }

    pub fn has_entry(&self, name: &str) -> bool {
        self.entries.contains_key(&norm_key(name))
    }

    /// Returns playable audio entry paths (`.ogg`/`.mp3`/`.wav`) inside the `.pkg`,
    /// preferring music tracks (`>= 50 KB`, largest first) and falling back to all audio entries.
    pub fn music_entries(&self) -> Vec<String> {
        let mut music: Vec<(u64, String)> = Vec::new();
        let mut all_audio: Vec<(u64, String)> = Vec::new();
        for (k, e) in &self.entries {
            if k.ends_with(".ogg") || k.ends_with(".mp3") || k.ends_with(".wav") {
                all_audio.push((e.size, k.clone()));
                if e.size >= 50 * 1024 {
                    music.push((e.size, k.clone()));
                }
            }
        }
        let mut list = if !music.is_empty() { music } else { all_audio };
        list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        list.into_iter().map(|(_, k)| k).collect()
    }

    /// Returns short pluck/string audio entries (`< 50 KB`, sorted naturally by embedded digits)
    /// so interactive `.pkg` scenes can trigger native harp/reed voices straight from RAM.
    pub fn pluck_entries(&self) -> Vec<String> {
        let mut items: Vec<(u32, String)> = Vec::new();
        for (k, e) in &self.entries {
            if e.size > 0
                && e.size < 50 * 1024
                && (k.ends_with(".ogg") || k.ends_with(".mp3") || k.ends_with(".wav"))
            {
                let stem = Path::new(k)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let digits: String = stem.chars().filter(|c| c.is_ascii_digit()).collect();
                let idx = digits.parse::<u32>().unwrap_or(u32::MAX);
                items.push((idx, k.clone()));
            }
        }
        items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        items.into_iter().map(|(_, k)| k).collect()
    }

    pub fn read_entry(&mut self, name: &str) -> Result<Vec<u8>> {
        let key = norm_key(name);
        let entry = *self
            .entries
            .get(&key)
            .ok_or_else(|| anyhow!("Missing entry \"{name}\" in .pkg"))?;
        if entry.size > MAX_ENTRY_BYTES {
            bail!("Entry \"{name}\" exceeds 128 MB safety limit.");
        }
        self.file
            .seek(SeekFrom::Start(self.data_base + entry.offset))?;
        let mut buf = vec![0u8; entry.size as usize];
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }

    pub fn read_json(&mut self, name: &str) -> Result<Value> {
        let bytes = self.read_entry(name)?;
        let text = String::from_utf8_lossy(&bytes);
        let trimmed = text.strip_prefix('\u{feff}').unwrap_or(&text);
        serde_json::from_str(trimmed).with_context(|| format!("parse JSON entry {name}"))
    }
}

/// Computes uniform downscale factor so a scene authored at `(ortho_w, ortho_h)`
/// fits the target display `(mon_w, mon_h)` without wasting VRAM on invisible pixels.
pub fn compute_native_tex_scale(ortho_w: f32, ortho_h: f32, mon_w: u32, mon_h: u32) -> f32 {
    if ortho_w <= 1.0 || ortho_h <= 1.0 || mon_w == 0 || mon_h == 0 {
        return 1.0;
    }
    let sx = mon_w as f32 / ortho_w;
    let sy = mon_h as f32 / ortho_h;
    sx.max(sy).clamp(0.15, 1.0)
}

fn read_cstr(bytes: &[u8], pos: &mut usize) -> Result<String> {
    let start = *pos;
    let rel_end = bytes
        .get(start..)
        .and_then(|s| s.iter().position(|&b| b == 0))
        .ok_or_else(|| anyhow!("Unterminated C string in binary header"))?;
    *pos = start + rel_end + 1;
    Ok(String::from_utf8_lossy(&bytes[start..start + rel_end]).into_owned())
}

fn read_u32_at(bytes: &[u8], pos: &mut usize) -> Result<u32> {
    let slice = bytes
        .get(*pos..*pos + 4)
        .ok_or_else(|| anyhow!("Unexpected EOF reading u32"))?;
    *pos += 4;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Minimal safe LZ4 raw block decompressor (zero external crates).
pub fn lz4_decompress_block(src: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    if expected_len > MAX_ENTRY_BYTES as usize {
        bail!("LZ4 output exceeds safety limit.");
    }
    let mut dst = Vec::with_capacity(expected_len);
    let mut i = 0usize;
    while i < src.len() {
        let token = src[i] as usize;
        i += 1;

        let mut lit_len = token >> 4;
        if lit_len == 15 {
            loop {
                let b = *src.get(i).ok_or_else(|| anyhow!("Truncated LZ4 literal length"))? as usize;
                i += 1;
                lit_len += b;
                if b != 255 {
                    break;
                }
            }
        }
        let lit_end = i.checked_add(lit_len).ok_or_else(|| anyhow!("LZ4 literal overflow"))?;
        let lits = src
            .get(i..lit_end)
            .ok_or_else(|| anyhow!("Truncated LZ4 literals"))?;
        if dst.len() + lits.len() > expected_len {
            bail!("LZ4 output overflow on literals.");
        }
        dst.extend_from_slice(lits);
        i = lit_end;

        if i >= src.len() || dst.len() == expected_len {
            break;
        }

        let off_bytes = src
            .get(i..i + 2)
            .ok_or_else(|| anyhow!("Truncated LZ4 match offset"))?;
        i += 2;
        let offset = u16::from_le_bytes([off_bytes[0], off_bytes[1]]) as usize;
        if offset == 0 || offset > dst.len() {
            bail!("Invalid LZ4 match offset {offset}.");
        }

        let mut match_len = (token & 0x0F) + 4;
        if (token & 0x0F) == 15 {
            loop {
                let b = *src.get(i).ok_or_else(|| anyhow!("Truncated LZ4 match length"))? as usize;
                i += 1;
                match_len += b;
                if b != 255 {
                    break;
                }
            }
        }
        if dst.len() + match_len > expected_len {
            bail!("LZ4 output overflow on match.");
        }
        let start = dst.len() - offset;
        for k in 0..match_len {
            let b = dst[start + k];
            dst.push(b);
        }
    }
    if dst.len() != expected_len {
        bail!("LZ4 length mismatch: got {}, expected {expected_len}.", dst.len());
    }
    Ok(dst)
}

/// Fast bilinear-ish box downscale for RGBA8 buffers during upload so GPU VRAM matches display res.
pub fn downscale_rgba8(src: &[u8], w: u32, h: u32, scale: f32) -> (u32, u32, Vec<u8>) {
    let s = scale.clamp(0.1, 1.0);
    if s >= 0.98 || w <= 8 || h <= 8 {
        return (w, h, src.to_vec());
    }
    let nw = ((w as f32 * s).round() as u32).max(1).min(w);
    let nh = ((h as f32 * s).round() as u32).max(1).min(h);
    if nw == w && nh == h {
        return (w, h, src.to_vec());
    }
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    let sw = w as usize;
    let sh = h as usize;
    let dw = nw as usize;
    let dh = nh as usize;
    for dy in 0..dh {
        let y0 = dy * sh / dh;
        let y1 = (((dy + 1) * sh) / dh).max(y0 + 1).min(sh);
        for dx in 0..dw {
            let x0 = dx * sw / dw;
            let x1 = (((dx + 1) * sw) / dw).max(x0 + 1).min(sw);
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let mut a = 0u32;
            let mut cnt = 0u32;
            for sy in y0..y1 {
                let row = sy * sw;
                for sx in x0..x1 {
                    let idx = (row + sx) * 4;
                    r += src[idx] as u32;
                    g += src[idx + 1] as u32;
                    b += src[idx + 2] as u32;
                    a += src[idx + 3] as u32;
                    cnt += 1;
                }
            }
            let di = (dy * dw + dx) * 4;
            out[di] = (r / cnt) as u8;
            out[di + 1] = (g / cnt) as u8;
            out[di + 2] = (b / cnt) as u8;
            out[di + 3] = (a / cnt) as u8;
        }
    }
    (nw, nh, out)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn decode_tex_mip0(bytes: &[u8], display_scale: f32) -> Result<DecodedTexture> {
    let mut pos = 0usize;
    let magic = read_cstr(bytes, &mut pos)?;
    if !magic.starts_with("TEXV") {
        bail!("Invalid TEX magic: {magic}");
    }
    let texi = read_cstr(bytes, &mut pos)?;
    if !texi.starts_with("TEXI") {
        bail!("Invalid TEXI magic: {texi}");
    }

    let fmt = read_u32_at(bytes, &mut pos)?;
    let flags = read_u32_at(bytes, &mut pos)?;
    let _tex_w = read_u32_at(bytes, &mut pos)?;
    let _tex_h = read_u32_at(bytes, &mut pos)?;
    let _img_w = read_u32_at(bytes, &mut pos)?;
    let _img_h = read_u32_at(bytes, &mut pos)?;
    let _unk = read_u32_at(bytes, &mut pos)?;

    let texb = read_cstr(bytes, &mut pos)?;
    if !texb.starts_with("TEXB") {
        bail!("Invalid TEXB magic: {texb}");
    }
    let _img_count = read_u32_at(bytes, &mut pos)?;
    let free_image_fmt = if texb == "TEXB0001" {
        u32::MAX
    } else {
        read_u32_at(bytes, &mut pos)?
    };
    let mip_count = read_u32_at(bytes, &mut pos)?;
    if mip_count == 0 {
        bail!("TEX archive has 0 mipmaps.");
    }

    let mip_w = read_u32_at(bytes, &mut pos)?;
    let mip_h = read_u32_at(bytes, &mut pos)?;
    if mip_w == 0 || mip_h == 0 || mip_w > MAX_TEX_DIM || mip_h > MAX_TEX_DIM {
        bail!("Unsupported TEX dimensions {mip_w}x{mip_h}.");
    }
    let (is_lz4, decomp_len, byte_size) = if texb == "TEXB0003" || texb == "TEXB0002" {
        let lz4 = read_u32_at(bytes, &mut pos)?;
        let dl = read_u32_at(bytes, &mut pos)?;
        let bs = read_u32_at(bytes, &mut pos)?;
        (lz4 != 0, dl as usize, bs as usize)
    } else {
        let bs = read_u32_at(bytes, &mut pos)?;
        (false, bs as usize, bs as usize)
    };

    let end = pos
        .checked_add(byte_size)
        .ok_or_else(|| anyhow!("TEX mip0 offset overflow"))?;
    let raw_slice = bytes
        .get(pos..end)
        .ok_or_else(|| anyhow!("Truncated TEX mip0 payload"))?;

    let payload = if is_lz4 {
        lz4_decompress_block(raw_slice, decomp_len)?
    } else {
        raw_slice.to_vec()
    };

    if free_image_fmt != u32::MAX {
        let img = image::load_from_memory(&payload).context("decode embedded TEX image")?;
        let rgba = img.to_rgba8();
        let (rw, rh) = rgba.dimensions();
        let (dw, dh, scaled) = downscale_rgba8(&rgba, rw, rh, display_scale);
        return Ok(DecodedTexture {
            width: dw,
            height: dh,
            format: TexFormat::Rgba8,
            flags,
            bytes: scaled,
        });
    }

    match fmt {
        0 => {
            let expected = (mip_w as usize) * (mip_h as usize) * 4;
            if payload.len() < expected {
                bail!("RGBA8 TEX truncated.");
            }
            let (dw, dh, scaled) = downscale_rgba8(&payload[..expected], mip_w, mip_h, display_scale);
            Ok(DecodedTexture {
                width: dw,
                height: dh,
                format: TexFormat::Rgba8,
                flags,
                bytes: scaled,
            })
        }
        4 => Ok(DecodedTexture {
            width: mip_w,
            height: mip_h,
            format: TexFormat::Bc3,
            flags,
            bytes: payload,
        }),
        6 => Ok(DecodedTexture {
            width: mip_w,
            height: mip_h,
            format: TexFormat::Bc2,
            flags,
            bytes: payload,
        }),
        7 => Ok(DecodedTexture {
            width: mip_w,
            height: mip_h,
            format: TexFormat::Bc1,
            flags,
            bytes: payload,
        }),
        8 => {
            // RG88 -> RGBA8
            let px = (mip_w as usize) * (mip_h as usize);
            if payload.len() < px * 2 {
                bail!("RG88 TEX truncated.");
            }
            let mut rgba = vec![0u8; px * 4];
            for k in 0..px {
                rgba[k * 4] = payload[k * 2];
                rgba[k * 4 + 1] = payload[k * 2 + 1];
                rgba[k * 4 + 2] = 0;
                rgba[k * 4 + 3] = 255;
            }
            let (dw, dh, scaled) = downscale_rgba8(&rgba, mip_w, mip_h, display_scale);
            Ok(DecodedTexture {
                width: dw,
                height: dh,
                format: TexFormat::Rgba8,
                flags,
                bytes: scaled,
            })
        }
        9 => {
            // R8 -> RGBA8
            let px = (mip_w as usize) * (mip_h as usize);
            if payload.len() < px {
                bail!("R8 TEX truncated.");
            }
            let mut rgba = vec![0u8; px * 4];
            for k in 0..px {
                let v = payload[k];
                rgba[k * 4] = v;
                rgba[k * 4 + 1] = v;
                rgba[k * 4 + 2] = v;
                rgba[k * 4 + 3] = 255;
            }
            let (dw, dh, scaled) = downscale_rgba8(&rgba, mip_w, mip_h, display_scale);
            Ok(DecodedTexture {
                width: dw,
                height: dh,
                format: TexFormat::Rgba8,
                flags,
                bytes: scaled,
            })
        }
        other => bail!("Unsupported TEX format code {other}."),
    }
}

/// Parses rest-pose vertices `(x, y, u, v)` and triangle indices from Wallpaper Engine `MDLV` puppet files.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn parse_mdl_rest_mesh(bytes: &[u8]) -> Result<PkgMesh> {
    let mut pos = 0usize;
    let magic = read_cstr(bytes, &mut pos)?;
    if !magic.starts_with("MDLV") {
        bail!("Invalid MDL magic: {magic}");
    }
    let _flags = read_u32_at(bytes, &mut pos)?;
    let _unk1 = read_u32_at(bytes, &mut pos)?;
    let mat_count = read_u32_at(bytes, &mut pos)?;
    if mat_count > 64 {
        bail!("Unexpected MDL material count {mat_count}");
    }
    for _ in 0..mat_count {
        let _mat_path = read_cstr(bytes, &mut pos)?;
    }

    // Advance past trailing zero metadata bytes to the vertex-block marker (`0x0180000F` or similar).
    while pos + 8 <= bytes.len() {
        let w = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        if w == 0 {
            pos += 1;
            continue;
        }
        // Standard puppet/static vertex header starts with `0x018000xx` followed by byte_len.
        if (w & 0xFF00_0000) == 0x0100_0000 {
            break;
        }
        pos += 1;
    }
    if pos + 8 > bytes.len() {
        bail!("MDL vertex header not found.");
    }
    let v_flag = read_u32_at(bytes, &mut pos)?;
    let v_bytes = read_u32_at(bytes, &mut pos)? as usize;

    // MDLV0023 puppet vertices with pos(12)+norm(12)+tan(16)+bidx(16)+bwgt(16)+uv(8) = 80 bytes.
    let stride = if v_bytes.is_multiple_of(80) && (v_flag & 0x0F) == 0x0F {
        80usize
    } else if v_bytes.is_multiple_of(52) {
        52usize
    } else if v_bytes.is_multiple_of(20) {
        20usize
    } else if v_bytes.is_multiple_of(80) {
        80usize
    } else {
        bail!("Unsupported MDL vertex stride (flag=0x{v_flag:X}, bytes={v_bytes}).");
    };
    let uv_off = stride - 8;
    let v_count = v_bytes / stride;
    if v_count == 0 || v_count > MAX_MDL_VERTS {
        bail!("MDL vertex count out of range: {v_count}.");
    }
    let v_end = pos
        .checked_add(v_bytes)
        .ok_or_else(|| anyhow!("MDL vertex overflow"))?;
    let v_slice = bytes
        .get(pos..v_end)
        .ok_or_else(|| anyhow!("Truncated MDL vertices"))?;
    pos = v_end;

    let mut vertices = Vec::with_capacity(v_count);
    for i in 0..v_count {
        let base = i * stride;
        let x = f32::from_le_bytes(v_slice[base..base + 4].try_into()?);
        let y = f32::from_le_bytes(v_slice[base + 4..base + 8].try_into()?);
        let u = f32::from_le_bytes(v_slice[base + uv_off..base + uv_off + 4].try_into()?);
        let v = f32::from_le_bytes(v_slice[base + uv_off + 4..base + uv_off + 8].try_into()?);
        // MDLV0023 puppet vertices carry bone indices at +40 and weights at +56.
        // Keep bone 0 pinned strictly at 0.0 so roots never detach while tips flow on GPU.
        let sway = if stride == 80 {
            let mut w_sum = 0.0f32;
            for k in 0..4usize {
                let bi = u32::from_le_bytes(
                    v_slice[base + 40 + k * 4..base + 44 + k * 4].try_into()?,
                );
                let bw = f32::from_le_bytes(
                    v_slice[base + 56 + k * 4..base + 60 + k * 4].try_into()?,
                );
                if bi > 0 && bw.is_finite() && bw > 0.0 {
                    w_sum += bw;
                }
            }
            w_sum.clamp(0.0, 1.0)
        } else {
            0.0
        };
        vertices.push(PkgVertex { x, y, u, v, sway });
    }

    let i_bytes = read_u32_at(bytes, &mut pos)? as usize;
    let i_count = i_bytes / 2;
    if i_count == 0 || i_count > MAX_MDL_INDICES || !i_bytes.is_multiple_of(2) {
        bail!("Invalid MDL index count: {i_count}.");
    }
    let i_end = pos
        .checked_add(i_bytes)
        .ok_or_else(|| anyhow!("MDL index overflow"))?;
    let i_slice = bytes
        .get(pos..i_end)
        .ok_or_else(|| anyhow!("Truncated MDL indices"))?;

    let mut indices = Vec::with_capacity(i_count);
    for chunk in i_slice.as_chunks::<2>().0 {
        let idx = u16::from_le_bytes(*chunk) as u32;
        if idx >= v_count as u32 {
            bail!("MDL index {idx} out of bounds ({v_count}).");
        }
        indices.push(idx);
    }

    let bones = parse_mdl_bones(bytes, i_end);
    let mut skin_verts = Vec::new();
    if stride == 80 && bones.len() > 1 {
        let max_bone = (bones.len() - 1) as u32;
        skin_verts.reserve(v_count);
        for i in 0..v_count {
            let base = i * stride;
            let x = f32::from_le_bytes(v_slice[base..base + 4].try_into()?);
            let y = f32::from_le_bytes(v_slice[base + 4..base + 8].try_into()?);
            let z = f32::from_le_bytes(v_slice[base + 8..base + 12].try_into()?);
            let u = f32::from_le_bytes(v_slice[base + uv_off..base + uv_off + 4].try_into()?);
            let v = f32::from_le_bytes(v_slice[base + uv_off + 4..base + uv_off + 8].try_into()?);
            let mut bidx = [0u32; 4];
            let mut bwgt = [0.0f32; 4];
            let mut wsum = 0.0f32;
            for k in 0..4usize {
                let raw_i = u32::from_le_bytes(
                    v_slice[base + 40 + k * 4..base + 44 + k * 4].try_into()?,
                );
                let raw_w = f32::from_le_bytes(
                    v_slice[base + 56 + k * 4..base + 60 + k * 4].try_into()?,
                );
                if raw_w.is_finite() && raw_w > 0.0 {
                    bidx[k] = raw_i.min(max_bone);
                    bwgt[k] = raw_w;
                    wsum += raw_w;
                }
            }
            if wsum > 1e-5 {
                let inv = 1.0 / wsum;
                for w in &mut bwgt {
                    *w *= inv;
                }
            } else {
                bidx[0] = 0;
                bwgt[0] = 1.0;
            }
            skin_verts.push(PkgSkinVertex {
                pos: [x, y, z],
                uv: [u, v],
                bidx,
                bwgt,
            });
        }
    }

    Ok(PkgMesh {
        vertices,
        indices,
        bones,
        skin_verts,
    })
}

/// Parses generic `MDLS0004` skeleton hierarchies (parent index + column-major 4×4 local bind
/// matrix) from any Wallpaper Engine puppet `.mdl` file. Returns empty if absent or unsupported.
fn parse_mdl_bones(bytes: &[u8], start_pos: usize) -> Vec<PkgBone> {
    const MAGIC: &[u8] = b"MDLS0004\0";
    let search_from = start_pos.min(bytes.len());
    let Some(rel) = bytes[search_from..]
        .windows(MAGIC.len())
        .position(|w| w == MAGIC)
    else {
        return Vec::new();
    };
    let mut pos = search_from + rel + MAGIC.len();
    let Ok(_unk) = read_u32_at(bytes, &mut pos) else {
        return Vec::new();
    };
    let Ok(bone_count) = read_u32_at(bytes, &mut pos) else {
        return Vec::new();
    };
    let n = bone_count as usize;
    if n == 0 || n > 64 {
        return Vec::new();
    }
    let mut bones = Vec::with_capacity(n);
    for _ in 0..n {
        if read_cstr(bytes, &mut pos).is_err() {
            return Vec::new();
        }
        if read_u32_at(bytes, &mut pos).is_err() {
            return Vec::new();
        }
        let Ok(parent_u32) = read_u32_at(bytes, &mut pos) else {
            return Vec::new();
        };
        let parent = parent_u32 as i32;
        if parent < -1 || parent >= n as i32 {
            return Vec::new();
        }
        let Ok(mat_len) = read_u32_at(bytes, &mut pos) else {
            return Vec::new();
        };
        if mat_len != 64 || pos + 65 > bytes.len() {
            return Vec::new();
        }
        let mut local_mat = [0.0f32; 16];
        for slot in &mut local_mat {
            let v = f32::from_le_bytes([
                bytes[pos],
                bytes[pos + 1],
                bytes[pos + 2],
                bytes[pos + 3],
            ]);
            if !v.is_finite() {
                return Vec::new();
            }
            *slot = v;
            pos += 4;
        }
        pos += 1; // trailing flag byte present after each MDLS0004 bone matrix
        bones.push(PkgBone { parent, local_mat });
    }
    bones
}

fn parse_vec2(val: Option<&Value>, default: [f32; 2]) -> [f32; 2] {
    let Some(s) = val.and_then(|v| v.as_str()) else {
        return default;
    };
    let mut it = s.split_whitespace().filter_map(|t| t.parse::<f32>().ok());
    let x = it.next().unwrap_or(default[0]);
    let y = it.next().unwrap_or(default[1]);
    [
        if x.is_finite() { x } else { default[0] },
        if y.is_finite() { y } else { default[1] },
    ]
}

fn parse_vec3(val: Option<&Value>, default: [f32; 3]) -> [f32; 3] {
    let Some(s) = val.and_then(|v| v.as_str()) else {
        return default;
    };
    let mut it = s.split_whitespace().filter_map(|t| t.parse::<f32>().ok());
    let x = it.next().unwrap_or(default[0]);
    let y = it.next().unwrap_or(default[1]);
    let z = it.next().unwrap_or(default[2]);
    [
        if x.is_finite() { x } else { default[0] },
        if y.is_finite() { y } else { default[1] },
        if z.is_finite() { z } else { default[2] },
    ]
}

fn parse_prop_bool(val: Option<&Value>, default: bool) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Object(map)) => map.get("value").and_then(|v| v.as_bool()).unwrap_or(default),
        _ => default,
    }
}

fn parse_prop_f32(val: Option<&Value>, default: f32) -> f32 {
    let raw = match val {
        Some(Value::Number(n)) => n.as_f64().map(|f| f as f32),
        Some(Value::Object(map)) => map
            .get("value")
            .and_then(|v| v.as_f64())
            .map(|f| f as f32),
        _ => None,
    };
    match raw {
        Some(v) if v.is_finite() => v,
        _ => default,
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn parse_scene_spec(archive: &mut PkgArchive) -> Result<PkgSceneSpec> {
    let scene = archive.read_json("scene.json")?;
    let ortho_w = scene
        .pointer("/general/orthogonalprojection/width")
        .and_then(|v| v.as_f64())
        .unwrap_or(1920.0) as f32;
    let ortho_h = scene
        .pointer("/general/orthogonalprojection/height")
        .and_then(|v| v.as_f64())
        .unwrap_or(1080.0) as f32;
    let clear_color = parse_vec3(scene.pointer("/general/clearcolor"), [0.02, 0.02, 0.03]);

    let objects = scene
        .get("objects")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut layers = Vec::new();
    let mut particles = Vec::new();
    let mut puppet_count = 0usize;
    let mut moon_spec: Option<PkgMoonSpec> = None;
    for obj in objects {
        let is_visible = parse_prop_bool(obj.get("visible"), true);
        if let Some(part_path) = obj.get("particle").and_then(|v| v.as_str()) {
            if is_visible && !part_path.trim().is_empty() {
                let low = part_path.to_ascii_lowercase();
                let vis_user = obj
                    .pointer("/visible/user")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let mut kind = if low.contains("wildfire") || low.contains("flame") || low.contains("fire") {
                    Some(PkgParticleKind::Wildfire)
                } else if low.contains("ember") {
                    Some(PkgParticleKind::Ember)
                } else if low.contains("ash") {
                    Some(PkgParticleKind::Ash)
                } else if low.contains("fog") || low.contains("smoke") {
                    Some(PkgParticleKind::Fog)
                } else if low.contains("dust") {
                    Some(PkgParticleKind::Dust)
                } else if low.contains("spark") {
                    Some(PkgParticleKind::Spark)
                } else if low.contains("getsuga")
                    || low.contains("slash")
                    || low.contains("trail")
                    || vis_user.contains("trail")
                    || vis_user.contains("cleave")
                {
                    Some(PkgParticleKind::SlashTrail)
                } else {
                    None
                };
                if kind.is_none() && archive.has_entry(part_path) {
                    if let Ok(pj) = archive.read_json(part_path) {
                        let is_rope = pj
                            .get("renderer")
                            .and_then(|v| v.as_array())
                            .is_some_and(|arr| {
                                arr.iter().any(|r| {
                                    r.get("name")
                                        .and_then(|n| n.as_str())
                                        .is_some_and(|n| n.eq_ignore_ascii_case("rope"))
                                })
                            });
                        if is_rope {
                            kind = Some(PkgParticleKind::SlashTrail);
                        }
                    }
                }
                if let Some(kind) = kind {
                    let origin = parse_vec3(obj.get("origin"), [ortho_w * 0.5, ortho_h * 0.5, 0.0]);
                    let scale = parse_vec3(obj.get("scale"), [1.0, 1.0, 1.0]);
                    let ov = obj.get("instanceoverride");
                    let alpha = ov
                        .and_then(|o| o.get("alpha"))
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(if kind == PkgParticleKind::Wildfire { 0.48 } else { 0.85 });
                    let size_mul = ov
                        .and_then(|o| o.get("size"))
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(1.0);
                    let count_mul = ov
                        .and_then(|o| o.get("count"))
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(1.0);
                    particles.push(PkgParticleEmitter {
                        kind,
                        origin_x: origin[0],
                        origin_y: origin[1],
                        scale_x: scale[0],
                        scale_y: scale[1],
                        alpha,
                        size_mul,
                        count_mul,
                    });
                }
            }
            continue;
        }
        let Some(model_path) = obj.get("image").and_then(|v| v.as_str()) else {
            continue;
        };
        if model_path.trim().is_empty() || !archive.has_entry(model_path) {
            continue;
        }
        let Ok(model_json) = archive.read_json(model_path) else {
            continue;
        };
        let Some(mat_path) = model_json.get("material").and_then(|v| v.as_str()) else {
            continue;
        };
        if !archive.has_entry(mat_path) {
            continue;
        }
        let Ok(mat_json) = archive.read_json(mat_path) else {
            continue;
        };
        let Some(pass0) = mat_json
            .get("passes")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        else {
            continue;
        };
        let shader_raw = pass0
            .get("shader")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let shader_name = shader_raw.to_ascii_lowercase();
        let eclipse_fx = shader_name.ends_with("stm_gather");
        if !is_visible && !eclipse_fx {
            continue;
        }
        let tex_arr: Vec<String> = pass0
            .get("textures")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .take(4)
                    .filter_map(|v| v.as_str())
                    .map(|t| format!("materials/{t}.tex"))
                    .collect()
            })
            .unwrap_or_default();
        let Some(tex_name) = pass0
            .get("textures")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
        else {
            continue;
        };
        let is_generic_img = shader_name.is_empty()
            || shader_name.contains("genericimage")
            || shader_name.contains("genericparticle");

        let shader_kind = if !is_generic_img {
            let vert_entry = format!("shaders/{shader_raw}.vert");
            let frag_entry = format!("shaders/{shader_raw}.frag");
            if archive.has_entry(&vert_entry) && archive.has_entry(&frag_entry) {
                let short = shader_raw
                    .rsplit('/')
                    .next()
                    .unwrap_or(shader_raw)
                    .to_ascii_lowercase();
                if short == "stm_moon" && moon_spec.is_none() {
                    if let Ok(fb) = archive.read_entry(&frag_entry) {
                        moon_spec = parse_moon_spec_from_frag(&String::from_utf8_lossy(&fb));
                    }
                }
                PkgShaderKind::Custom {
                    name: short,
                    vert_entry,
                    frag_entry,
                }
            } else {
                continue;
            }
        } else {
            PkgShaderKind::Standard
        };

        let tex_entry = format!("materials/{tex_name}.tex");
        if !archive.has_entry(&tex_entry) {
            continue;
        }
        let tex_entries: Vec<String> = tex_arr
            .into_iter()
            .filter(|t| archive.has_entry(t))
            .collect();

        let blend = match pass0
            .get("blending")
            .and_then(|v| v.as_str())
            .unwrap_or("normal")
            .to_ascii_lowercase()
            .as_str()
        {
            "additive" => PkgBlend::Additive,
            "translucent" => PkgBlend::Alpha,
            _ => PkgBlend::Opaque,
        };

        let mdl_entry = model_json
            .get("puppet")
            .and_then(|v| v.as_str())
            .filter(|p| archive.has_entry(p))
            .map(|p| p.to_string());
        if mdl_entry.is_some() {
            puppet_count += 1;
        }

        let origin = parse_vec3(obj.get("origin"), [ortho_w * 0.5, ortho_h * 0.5, 0.0]);
        let scale = parse_vec3(obj.get("scale"), [1.0, 1.0, 1.0]);
        let size = parse_vec2(
            obj.get("size"),
            [
                model_json.get("width").and_then(|v| v.as_f64()).unwrap_or(ortho_w as f64) as f32,
                model_json.get("height").and_then(|v| v.as_f64()).unwrap_or(ortho_h as f64) as f32,
            ],
        );
        let parallax = parse_vec2(obj.get("parallaxDepth"), [0.0, 0.0]);
        let alpha = parse_prop_f32(obj.get("alpha"), 1.0).clamp(0.0, 1.0);
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("layer")
            .to_string();

        let mut combos = HashMap::new();
        if let Some(c_obj) = pass0.get("combos").and_then(|v| v.as_object()) {
            for (k, v) in c_obj {
                let n = v
                    .as_i64()
                    .map(|x| x as i32)
                    .or_else(|| v.as_bool().map(|b| if b { 1 } else { 0 }));
                if let Some(val) = n {
                    combos.insert(k.clone(), val);
                }
            }
        }
        let mut const_values = HashMap::new();
        if let Some(cv_obj) = pass0.get("constantshadervalues").and_then(|v| v.as_object()) {
            for (k, v) in cv_obj {
                let arr = if let Some(n) = v.as_f64() {
                    [n as f32, 0.0, 0.0, 0.0]
                } else if let Some(s) = v.as_str() {
                    let mut it = s.split_whitespace().filter_map(|t| t.parse::<f32>().ok());
                    [
                        it.next().unwrap_or(0.0),
                        it.next().unwrap_or(0.0),
                        it.next().unwrap_or(0.0),
                        it.next().unwrap_or(1.0),
                    ]
                } else {
                    continue;
                };
                const_values.insert(k.to_ascii_lowercase(), arr);
            }
        }

        layers.push(PkgLayer {
            name,
            tex_entry,
            tex_entries,
            shader_kind,
            combos,
            const_values,
            mdl_entry,
            origin_x: origin[0],
            origin_y: origin[1],
            scale_x: scale[0],
            scale_y: scale[1],
            width: size[0],
            height: size[1],
            alpha,
            parallax_x: parallax[0],
            parallax_y: parallax[1],
            blend,
            eclipse_fx,
        });
    }

    Ok(PkgSceneSpec {
        ortho_w,
        ortho_h,
        clear_color,
        layers,
        particles,
        moon: moon_spec,
        puppet_count,
        shader_count: archive.shader_count,
        audio_count: archive.audio_count,
    })
}

/// Reads user-editable `general.properties` from a `.pkg` archive or sibling `project.json`
/// so Bloom Studio can surface generic scene sliders/toggles without hardcoding scene names.
pub fn parse_pkg_properties(pkg_path: &Path) -> Vec<PkgProperty> {
    let raw_json = if let Some(parent) = pkg_path.parent() {
        let proj = parent.join("project.json");
        if proj.is_file() {
            std::fs::read_to_string(proj).ok()
        } else {
            None
        }
    } else {
        None
    };
    let val: Option<Value> = raw_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s.strip_prefix('\u{feff}').unwrap_or(s)).ok())
        .or_else(|| {
            PkgArchive::open(pkg_path)
                .ok()
                .and_then(|mut a| a.read_json("project.json").ok())
        });
    let Some(props) = val
        .as_ref()
        .and_then(|v| v.pointer("/general/properties"))
        .and_then(|v| v.as_object())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, meta) in props {
        let ptype = meta
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let label = meta
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or(key)
            .to_string();
        match ptype.as_str() {
            "slider" => {
                let value = meta.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let min = meta.get("min").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let max = meta.get("max").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                if value.is_finite() && min.is_finite() && max.is_finite() && max > min {
                    out.push(PkgProperty {
                        key: key.clone(),
                        label,
                        kind: "slider".to_string(),
                        value: value.clamp(min, max),
                        min,
                        max,
                    });
                }
            }
            "bool" => {
                let b = meta.get("value").and_then(|v| v.as_bool()).unwrap_or(false);
                out.push(PkgProperty {
                    key: key.clone(),
                    label,
                    kind: "bool".to_string(),
                    value: if b { 1.0 } else { 0.0 },
                    min: 0.0,
                    max: 1.0,
                });
            }
            "combo" => {
                let value = meta.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                out.push(PkgProperty {
                    key: key.clone(),
                    label,
                    kind: "combo".to_string(),
                    value: if value.is_finite() { value } else { 0.0 },
                    min: 0.0,
                    max: 10.0,
                });
            }
            _ => {}
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// Extracts sphere center (top-down UHD coords) and radius dynamically from a lunar `.frag` shader.
fn parse_moon_spec_from_frag(frag: &str) -> Option<PkgMoonSpec> {
    let mut cx = None;
    let mut cy = None;
    let mut radius = None;
    for line in frag.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("float radius=") {
            if let Some(num) = rest.split(';').next() {
                if let Ok(v) = num.trim().parse::<f32>() {
                    if v.is_finite() && v > 20.0 {
                        radius = Some(v);
                    }
                }
            }
        } else if let Some(idx) = t.find("vec2 contactPoint=p+vec2(") {
            let sub = &t[idx + "vec2 contactPoint=p+vec2(".len()..];
            if let Some(end) = sub.find(')') {
                let mut parts = sub[..end].split(',');
                if let (Some(xs), Some(ys)) = (parts.next(), parts.next()) {
                    if let (Ok(x), Ok(y)) = (xs.trim().parse::<f32>(), ys.trim().parse::<f32>()) {
                        cx = Some(x);
                        cy = Some(y);
                    }
                }
            }
        }
    }
    Some(PkgMoonSpec {
        center_x: cx?,
        center_y: cy?,
        radius: radius?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_tex_scale_matches_display_resolution_without_upscaling() {
        // 4K scene on 720p, 1080p, 2.5K (2560x1600), and 4K displays
        let s720 = compute_native_tex_scale(3840.0, 2160.0, 1280, 720);
        assert!((s720 - 1.0 / 3.0).abs() < 0.01);
        let s1080 = compute_native_tex_scale(3840.0, 2160.0, 1920, 1080);
        assert!((s1080 - 0.5).abs() < 0.01);
        let s2560 = compute_native_tex_scale(3840.0, 2160.0, 2560, 1600);
        assert!((s2560 - 1600.0 / 2160.0).abs() < 0.01);
        assert_eq!(compute_native_tex_scale(3840.0, 2160.0, 3840, 2160), 1.0);
        assert_eq!(compute_native_tex_scale(1920.0, 1080.0, 3840, 2160), 1.0);
    }

    #[test]
    fn downscale_rgba8_reduces_dimensions_and_preserves_color() {
        let mut src = vec![0u8; 4 * 4 * 4];
        for px in src.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[20, 120, 220, 255]);
        }
        let (nw, nh, out) = downscale_rgba8(&src, 4, 4, 0.5);
        assert_eq!((nw, nh), (4, 4)); // <= 8 stays unchanged
        let mut big = vec![0u8; 32 * 32 * 4];
        for px in big.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[40, 160, 240, 255]);
        }
        let (nw2, nh2, out2) = downscale_rgba8(&big, 32, 32, 0.5);
        assert_eq!((nw2, nh2), (16, 16));
        assert_eq!(&out2[0..4], &[40, 160, 240, 255]);
        let _ = out;
    }

    #[test]
    fn lz4_block_decompresses_literals_and_match() {
        // Token: 4 literals ("abcd"), offset=4, match len = 0+4 = 4 ("abcd") -> "abcdabcd"
        let compressed = [0x40u8, b'a', b'b', b'c', b'd', 0x04, 0x00];
        let out = lz4_decompress_block(&compressed, 8).unwrap();
        assert_eq!(&out, b"abcdabcd");
    }

    #[test]
    fn real_pkg_parses_cleanly_if_env_set() {
        let Ok(raw_path) = std::env::var("BLOOM_TEST_PKG") else {
            return;
        };
        let p = Path::new(&raw_path);
        if !p.is_file() {
            return;
        }
        let mut arch = PkgArchive::open(p).expect("open scene.pkg");
        let spec = parse_scene_spec(&mut arch).expect("parse scene.json");
        assert!(spec.layers.len() > 20, "expected layers, got {}", spec.layers.len());
        assert!(spec.puppet_count > 10, "expected puppets, got {}", spec.puppet_count);
        // Verify all puppet MDLs parse rest geometry cleanly.
        let mut mdl_ok = 0usize;
        for layer in &spec.layers {
            if let Some(mdl) = &layer.mdl_entry {
                let bytes = arch.read_entry(mdl).unwrap();
                let mesh = parse_mdl_rest_mesh(&bytes).unwrap_or_else(|e| panic!("MDL {mdl}: {e}"));
                assert!(!mesh.vertices.is_empty());
                assert!(!mesh.indices.is_empty());
                mdl_ok += 1;
            }
        }
        assert!(mdl_ok > 10);
        // Verify real TEXV0005 decode + 2.5K display-native scaling.
        let tex_bytes = arch.read_entry("materials/s_still.tex").unwrap();
        let scale = compute_native_tex_scale(spec.ortho_w, spec.ortho_h, 2560, 1600);
        let tex = decode_tex_mip0(&tex_bytes, scale).unwrap();
        assert!(tex.width <= 2900 && tex.height <= 1650);
    }
}
