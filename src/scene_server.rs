use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::hash_map::RandomState;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_PKG_ENTRIES: u32 = 50_000;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_PKG_NAME_LEN: u32 = 1_024;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_PKG_VIDEO_BYTES: u64 = 512 * 1024 * 1024;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_CONCURRENT_CONNS: usize = 32;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const COPY_BUF_SIZE: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
struct BloomSceneManifest {
    name: Option<String>,
    entry: Option<String>,
    preview: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WorkshopProject {
    title: Option<String>,
    file: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    preview: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PkgSummary {
    pub title: String,
    pub entry_count: u32,
    pub has_scene_json: bool,
    pub has_ripple_json: bool,
    pub embedded_video: Option<String>,
    #[allow(dead_code)]
    pub embedded_preview: Option<String>,
}

#[derive(Debug, Clone)]
pub enum SideloadSource {
    WebScene {
        root: PathBuf,
        #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
        entry: String,
        name: String,
        #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
        preview_path: Option<PathBuf>,
    },
    WorkshopVideo {
        video_path: PathBuf,
        #[allow(dead_code)]
        name: String,
    },
    WallpaperEnginePkg(PkgSummary),
}

pub fn is_pkg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pkg"))
}

fn read_u32_le(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// Inspects a Wallpaper Engine `PKGV00xx` archive header and entry table without extracting files.
pub fn inspect_pkg_file(path: &Path) -> Result<PkgSummary> {
    let meta = fs::metadata(path).with_context(|| format!("read metadata {}", path.display()))?;
    let file_len = meta.len();
    let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;

    let magic_len = read_u32_le(&mut f).context("read PKGV magic length")?;
    if !(4..=32).contains(&magic_len) {
        bail!("Not a valid Wallpaper Engine .pkg archive (unexpected header length).");
    }
    let mut magic = vec![0u8; magic_len as usize];
    f.read_exact(&mut magic).context("read PKGV magic")?;
    if !magic.starts_with(b"PKGV") {
        bail!("Not a valid Wallpaper Engine .pkg archive (missing PKGV signature).");
    }

    let entry_count = read_u32_le(&mut f).context("read PKGV entry count")?;
    if entry_count > MAX_PKG_ENTRIES {
        bail!("Archive entry count exceeds safety limit ({entry_count}).");
    }

    let mut entries = Vec::with_capacity(entry_count.min(4096) as usize);
    let mut has_scene_json = false;
    let mut has_ripple_json = false;
    let mut embedded_video = None;
    let mut embedded_preview = None;

    for _ in 0..entry_count {
        let name_len = read_u32_le(&mut f).context("read entry name length")?;
        if name_len == 0 || name_len > MAX_PKG_NAME_LEN {
            bail!("Invalid entry name length in .pkg archive.");
        }
        let mut name_buf = vec![0u8; name_len as usize];
        f.read_exact(&mut name_buf).context("read entry name")?;
        let name = String::from_utf8_lossy(&name_buf).into_owned();
        let offset = read_u32_le(&mut f).context("read entry offset")? as u64;
        let size = read_u32_le(&mut f).context("read entry size")? as u64;
        entries.push((name, offset, size));
    }

    let data_base = f.stream_position().context("read PKGV data offset")?;
    for (name, offset, size) in entries {
        let end = data_base
            .checked_add(offset)
            .and_then(|v| v.checked_add(size));
        if end.is_none_or(|e| e > file_len) {
            bail!("Corrupted .pkg archive (entry \"{name}\" exceeds file size).");
        }
        let lower = name.to_ascii_lowercase();
        if lower == "scene.json" {
            has_scene_json = true;
        } else if lower == "ripple.json" {
            has_ripple_json = true;
        } else if embedded_video.is_none()
            && (lower.ends_with(".mp4") || lower.ends_with(".webm") || lower.ends_with(".mkv"))
        {
            embedded_video = Some(name);
        } else if embedded_preview.is_none()
            && lower.contains("preview")
            && (lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
                || lower.ends_with(".png")
                || lower.ends_with(".webp")
                || lower.ends_with(".gif"))
        {
            embedded_preview = Some(name);
        }
    }

    let title = path
        .parent()
        .and_then(read_workshop_project)
        .and_then(|p| p.title)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Wallpaper Package")
                .to_string()
        });

    Ok(PkgSummary {
        title,
        entry_count,
        has_scene_json,
        has_ripple_json,
        embedded_video,
        embedded_preview,
    })
}

/// Extracts the first embedded video (`.mp4` / `.webm` / `.mkv`) from a Wallpaper Engine `PKGV`
/// archive into `out_dir` using bounded streaming I/O and atomic temp-file replacement.
pub fn extract_pkg_video_to(pkg_path: &Path, out_dir: &Path) -> Result<PathBuf> {
    let meta =
        fs::metadata(pkg_path).with_context(|| format!("read metadata {}", pkg_path.display()))?;
    let file_len = meta.len();
    let mut f = File::open(pkg_path).with_context(|| format!("open {}", pkg_path.display()))?;

    let magic_len = read_u32_le(&mut f).context("read PKGV magic length")?;
    if !(4..=32).contains(&magic_len) {
        bail!("Not a valid Wallpaper Engine .pkg archive.");
    }
    let mut magic = vec![0u8; magic_len as usize];
    f.read_exact(&mut magic).context("read PKGV magic")?;
    if !magic.starts_with(b"PKGV") {
        bail!("Not a valid Wallpaper Engine .pkg archive.");
    }

    let entry_count = read_u32_le(&mut f).context("read PKGV entry count")?;
    if entry_count > MAX_PKG_ENTRIES {
        bail!("Archive entry count exceeds safety limit.");
    }

    let mut target: Option<(String, u64, u64)> = None;
    for _ in 0..entry_count {
        let name_len = read_u32_le(&mut f).context("read entry name length")?;
        if name_len == 0 || name_len > MAX_PKG_NAME_LEN {
            bail!("Invalid entry name length in .pkg archive.");
        }
        let mut name_buf = vec![0u8; name_len as usize];
        f.read_exact(&mut name_buf).context("read entry name")?;
        let name = String::from_utf8_lossy(&name_buf).into_owned();
        let offset = read_u32_le(&mut f).context("read entry offset")? as u64;
        let size = read_u32_le(&mut f).context("read entry size")? as u64;
        let lower = name.to_ascii_lowercase();
        if target.is_none()
            && (lower.ends_with(".mp4") || lower.ends_with(".webm") || lower.ends_with(".mkv"))
        {
            target = Some((name, offset, size));
        }
    }

    let Some((entry_name, offset, size)) = target else {
        bail!("No embedded video file found in .pkg archive.");
    };
    if size == 0 || size > MAX_PKG_VIDEO_BYTES {
        bail!("Embedded video size is invalid or exceeds 512 MB safety limit.");
    }
    let data_base = f.stream_position().context("read PKGV data offset")?;
    let abs_start = data_base
        .checked_add(offset)
        .ok_or_else(|| anyhow!("Archive offset overflow."))?;
    let abs_end = abs_start
        .checked_add(size)
        .ok_or_else(|| anyhow!("Archive size overflow."))?;
    if abs_end > file_len {
        bail!("Embedded video exceeds .pkg file size.");
    }

    let ext = Path::new(&entry_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "mp4" | "webm" | "mkv"))
        .unwrap_or_else(|| "mp4".to_string());
    let mut hasher = Sha256::new();
    hasher.update(pkg_path.to_string_lossy().as_bytes());
    hasher.update(entry_name.as_bytes());
    let digest = hasher.finalize();
    let short_hash: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    let stem: String = pkg_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("pkg")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(40)
        .collect();

    fs::create_dir_all(out_dir).with_context(|| format!("create dir {}", out_dir.display()))?;
    let final_path = out_dir.join(format!("{stem}_{short_hash}.{ext}"));
    let tmp_path = final_path.with_extension(format!("{ext}.tmp"));

    f.seek(SeekFrom::Start(abs_start))?;
    let mut out = File::create(&tmp_path).with_context(|| format!("create {}", tmp_path.display()))?;
    let mut remaining = size;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = f.read(&mut buf[..want])?;
        if n == 0 {
            let _ = fs::remove_file(&tmp_path);
            bail!("Unexpected EOF while extracting embedded video.");
        }
        out.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    drop(out);
    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&tmp_path, &final_path)?;
    Ok(final_path)
}

fn read_workshop_project(dir: &Path) -> Option<WorkshopProject> {
    let text = fs::read_to_string(dir.join("project.json")).ok()?;
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(trimmed).ok()
}

fn read_bloom_manifest(dir: &Path) -> Option<BloomSceneManifest> {
    let text = fs::read_to_string(dir.join("bloom-scene.json")).ok()?;
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(trimmed).ok()
}

fn clean_rel_entry(raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    for c in p.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => return None,
        }
    }
    Some(trimmed.to_string())
}

fn html_title(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; 4096];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    let s = String::from_utf8_lossy(&buf);
    let lower = s.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let gt = s[start..].find('>')? + start + 1;
    let end = lower[gt..].find("</title>")? + gt;
    let raw = s[gt..end].replace("&amp;", "&").replace("&#39;", "'");
    let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        None
    } else {
        Some(clean.chars().take(64).collect())
    }
}

pub fn find_scene_preview(root: &Path) -> Option<PathBuf> {
    let candidates = [
        "preview.jpg",
        "preview.jpeg",
        "preview.png",
        "preview.webp",
        "poster.jpg",
        "poster.jpeg",
        "poster.png",
        "poster.webp",
        "thumbnail.jpg",
        "thumbnail.png",
    ];
    for name in candidates {
        let p = root.join(name);
        if p.is_file() {
            return Some(p);
        }
    }

    // Fallback: pick largest root-level static image (up to 40 MB), e.g. preview_4K.png
    let mut best: Option<(u64, PathBuf)> = None;
    if let Ok(rd) = fs::read_dir(root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            if !matches!(
                ext.as_deref(),
                Some("png" | "jpg" | "jpeg" | "webp" | "bmp")
            ) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                let len = m.len();
                if len > 0
                    && len <= 40 * 1024 * 1024
                    && best.as_ref().is_none_or(|(b, _)| len > *b)
                {
                    best = Some((len, p));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

fn resolve_preview(root: &Path, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(rel) = explicit.and_then(clean_rel_entry) {
        let p = root.join(rel);
        if p.is_file() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            if matches!(
                ext.as_deref(),
                Some("png" | "jpg" | "jpeg" | "webp" | "bmp")
            ) {
                return Some(p);
            }
        }
    }
    find_scene_preview(root)
}

fn folder_fallback_name(root: &Path) -> String {
    root.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Interactive Scene")
        .to_string()
}

/// Detects a sideloaded scene folder, Wallpaper Engine `project.json` folder, or `.pkg` archive.
pub fn detect_sideload_source(path: &Path) -> Result<SideloadSource> {
    if path.is_file() {
        if is_pkg_path(path) {
            return Ok(SideloadSource::WallpaperEnginePkg(inspect_pkg_file(path)?));
        }
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(file_name.as_str(), "bloom-scene.json" | "project.json") {
            let parent = path
                .parent()
                .ok_or_else(|| anyhow!("Manifest file has no parent folder."))?;
            return detect_sideload_source(parent);
        }
        if file_name.ends_with(".html") || file_name.ends_with(".htm") {
            let parent = path
                .parent()
                .ok_or_else(|| anyhow!("HTML file has no parent folder."))?;
            let entry = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| anyhow!("Invalid HTML filename."))?
                .to_string();
            let name = html_title(path).unwrap_or_else(|| folder_fallback_name(parent));
            let preview_path = find_scene_preview(parent);
            return Ok(SideloadSource::WebScene {
                root: parent.to_path_buf(),
                entry,
                name,
                preview_path,
            });
        }
        bail!("Select a scene folder (containing index.html, web/index.html, bloom-scene.json, or project.json) or a .pkg file.");
    }

    if !path.is_dir() {
        bail!("\"{}\" could not be found.", path.display());
    }

    // 1. Native Bloom scene manifest (`bloom-scene.json`).
    if let Some(m) = read_bloom_manifest(path) {
        let entry = m
            .entry
            .as_deref()
            .and_then(clean_rel_entry)
            .unwrap_or_else(|| "index.html".to_string());
        let entry_path = path.join(&entry);
        if entry_path.is_file() {
            let name = m
                .name
                .filter(|s| !s.trim().is_empty())
                .or_else(|| html_title(&entry_path))
                .unwrap_or_else(|| folder_fallback_name(path));
            let preview_path = resolve_preview(path, m.preview.as_deref());
            return Ok(SideloadSource::WebScene {
                root: path.to_path_buf(),
                entry,
                name,
                preview_path,
            });
        }
    }

    // 2. Wallpaper Engine `project.json` (video / web / scene).
    if let Some(p) = read_workshop_project(path) {
        let kind = p.kind.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        let file_rel = p.file.as_deref().and_then(clean_rel_entry);
        let title = p
            .title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| folder_fallback_name(path));

        if kind == "video" {
            if let Some(rel) = file_rel {
                let video_path = path.join(rel);
                if video_path.is_file() {
                    return Ok(SideloadSource::WorkshopVideo {
                        video_path,
                        name: title,
                    });
                }
            }
        } else if kind == "web" {
            if let Some(rel) = file_rel {
                let entry_path = path.join(&rel);
                if entry_path.is_file() {
                    let preview_path = resolve_preview(path, p.preview.as_deref());
                    return Ok(SideloadSource::WebScene {
                        root: path.to_path_buf(),
                        entry: rel,
                        name: title,
                        preview_path,
                    });
                }
            }
        } else if kind == "scene" {
            let pkg_path = path.join("scene.pkg");
            if pkg_path.is_file() {
                return Ok(SideloadSource::WallpaperEnginePkg(inspect_pkg_file(
                    &pkg_path,
                )?));
            }
        }
    }

    // 3. Direct HTML5 / WebGL scene folders (`index.html` or `web/index.html`).
    for candidate in ["index.html", "web/index.html"] {
        let entry_path = path.join(candidate);
        if entry_path.is_file() {
            let name = html_title(&entry_path).unwrap_or_else(|| folder_fallback_name(path));
            let preview_path = find_scene_preview(path);
            return Ok(SideloadSource::WebScene {
                root: path.to_path_buf(),
                entry: candidate.to_string(),
                name,
                preview_path,
            });
        }
    }

    // 4. Bare `scene.pkg` folder without `project.json`.
    let pkg = path.join("scene.pkg");
    if pkg.is_file() {
        return Ok(SideloadSource::WallpaperEnginePkg(inspect_pkg_file(&pkg)?));
    }

    bail!("No runnable scene entry found (expected index.html, web/index.html, bloom-scene.json, or project.json).");
}

pub fn format_pkg_notice(summary: &PkgSummary) -> String {
    if let Some(vid) = &summary.embedded_video {
        format!(
            "Wallpaper Engine package \"{}\" contains {} assets including video \"{}\" — extract or choose the video file directly for ultra-low RAM playback.",
            summary.title, summary.entry_count, vid
        )
    } else if summary.has_scene_json {
        format!(
            "Wallpaper Engine scene package \"{}\" detected ({} packed assets, scene.json). Proprietary scene.json/SceneScript playback isn't supported yet — sideload an unpacked WebGL/HTML folder (with index.html or web/index.html), video, or image.",
            summary.title, summary.entry_count
        )
    } else {
        format!(
            "Wallpaper Engine package \"{}\" detected ({} packed assets), but no runnable HTML or video entry was found.",
            summary.title, summary.entry_count
        )
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn generate_session_token() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let mut hasher = Sha256::new();
    let rs = RandomState::new();
    let mut h1 = rs.build_hasher();
    h1.write_u64(SEQ.fetch_add(1, Ordering::Relaxed));
    hasher.update(h1.finish().to_le_bytes());
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u32(std::process::id());
    hasher.update(h2.finish().to_le_bytes());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    hasher.update(now.to_le_bytes());
    let digest = hasher.finalize();
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let val = u8::from_str_radix(hex, 16).ok()?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Safely resolves a request path against `canon_root` using strict traversal checks.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_safe_asset(canon_root: &Path, rel_raw: &str) -> Option<PathBuf> {
    let decoded = percent_decode(rel_raw)?;
    if decoded.contains('\0') || decoded.contains('\\') {
        return None;
    }
    let clean = decoded.trim_start_matches('/');
    if clean.is_empty() {
        return None;
    }
    let mut rel = PathBuf::new();
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(seg) => rel.push(seg),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if rel.as_os_str().is_empty() {
        return None;
    }
    let joined = canon_root.join(rel);
    let canon_target = fs::canonicalize(&joined).ok()?;
    if !canon_target.starts_with(canon_root) || !canon_target.is_file() {
        return None;
    }
    Some(canon_target)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn mime_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("bin") => "application/octet-stream",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("bmp") => "image/bmp",
        Some("ogg" | "oga") => "audio/ogg",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("flac") => "audio/flac",
        Some("m4a") => "audio/mp4",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("glsl" | "frag" | "vert" | "txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Parses a single HTTP `bytes=` range header against `total_len`.
/// Returns `Ok(Some((start, end_inclusive)))`, `Ok(None)` when absent, or `Err(())` when unsatisfiable.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_byte_range(header: &str, total_len: u64) -> std::result::Result<Option<(u64, u64)>, ()> {
    let trimmed = header.trim();
    let spec = match trimmed.strip_prefix("bytes=") {
        Some(s) => s.trim(),
        None => return Ok(None),
    };
    if spec.contains(',') || total_len == 0 {
        return Err(());
    }
    let (start_s, end_s) = spec.split_once('-').ok_or(())?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total_len.saturating_sub(suffix);
        Ok(Some((start, total_len - 1)))
    } else {
        let start: u64 = start_s.parse().map_err(|_| ())?;
        if start >= total_len {
            return Err(());
        }
        let end = if end_s.is_empty() {
            total_len - 1
        } else {
            let parsed: u64 = end_s.parse().map_err(|_| ())?;
            if parsed < start {
                return Err(());
            }
            parsed.min(total_len - 1)
        };
        Ok(Some((start, end)))
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn send_simple(stream: &mut TcpStream, code: u16, reason: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n{body}",
        body.len()
    );
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn handle_connection(mut stream: TcpStream, canon_root: &Path, token: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut req_line = String::new();
    let mut range_hdr: Option<String> = None;
    let is_head;
    let raw_target;

    {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut req_line).is_err() || req_line.is_empty() {
            return;
        }
        let parts: Vec<&str> = req_line.split_whitespace().collect();
        if parts.len() < 2 {
            send_simple(&mut stream, 400, "Bad Request", "Bad request");
            return;
        }
        let method = parts[0];
        is_head = method == "HEAD";
        if method != "GET" && !is_head {
            send_simple(&mut stream, 405, "Method Not Allowed", "Method not allowed");
            return;
        }
        raw_target = parts[1].to_string();

        // Bound header lines read to avoid unbounded memory from weird clients.
        for _ in 0..64 {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("range") {
                            range_hdr = Some(v.trim().to_string());
                        }
                    }
                }
            }
        }
    }

    let path_only = raw_target
        .split('?')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("");
    let prefix = format!("/{token}/");
    let Some(rel_path) = path_only.strip_prefix(&prefix) else {
        send_simple(&mut stream, 404, "Not Found", "Not found");
        return;
    };

    let Some(file_path) = resolve_safe_asset(canon_root, rel_path) else {
        send_simple(&mut stream, 404, "Not Found", "Not found");
        return;
    };

    let mut file = match File::open(&file_path) {
        Ok(f) => f,
        Err(_) => {
            send_simple(&mut stream, 404, "Not Found", "Not found");
            return;
        }
    };
    let total_len = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => {
            send_simple(&mut stream, 500, "Internal Server Error", "Stat failed");
            return;
        }
    };
    let mime = mime_for_path(&file_path);

    let (status_line, start, length, content_range_hdr) = match range_hdr.as_deref() {
        Some(hdr) => match parse_byte_range(hdr, total_len) {
            Ok(Some((s, e))) => (
                "HTTP/1.1 206 Partial Content",
                s,
                e - s + 1,
                Some(format!("Content-Range: bytes {s}-{e}/{total_len}\r\n")),
            ),
            Ok(None) => ("HTTP/1.1 200 OK", 0, total_len, None),
            Err(()) => {
                let _ = write!(
                    stream,
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total_len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                return;
            }
        },
        None => ("HTTP/1.1 200 OK", 0, total_len, None),
    };

    let cr = content_range_hdr.as_deref().unwrap_or("");
    let header = format!(
        "{status_line}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\n{cr}Content-Length: {length}\r\nCache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(header.as_bytes()).is_err() || is_head || length == 0 {
        return;
    }

    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let mut remaining = length;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        match file.read(&mut buf[..want]) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if stream.write_all(&buf[..n]).is_err() {
                    break;
                }
                remaining -= n as u64;
            }
        }
    }
}

/// Hardened loopback-only static HTTP server (ephemeral port + random token + Range support)
/// for running sideloaded HTML5 / WebGL2 scenes without requiring Node.js or weakening isolation.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct SceneServer {
    addr: SocketAddr,
    token: String,
    entry_url: String,
    origin_prefix: String,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl SceneServer {
    pub fn start(root_dir: &Path, entry_rel: &str) -> Result<Self> {
        let canon_root = fs::canonicalize(root_dir)
            .with_context(|| format!("canonicalize scene root {}", root_dir.display()))?;
        let clean_entry = clean_rel_entry(entry_rel)
            .ok_or_else(|| anyhow!("Invalid scene entry path: {entry_rel}"))?;
        if resolve_safe_asset(&canon_root, &clean_entry).is_none() {
            bail!("Scene entry \"{clean_entry}\" does not exist inside {}", root_dir.display());
        }

        let listener = TcpListener::bind("127.0.0.1:0").context("bind scene loopback server")?;
        let addr = listener.local_addr().context("read bound scene address")?;
        let token = generate_session_token();
        let origin_prefix = format!("http://{addr}/{token}/");
        let entry_url = format!("{origin_prefix}{clean_entry}");

        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = shutdown.clone();
        let tok_clone = token.clone();
        let active_conns = Arc::new(AtomicUsize::new(0));

        let worker = thread::Builder::new()
            .name("bloom-scene-http".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    if active_conns.load(Ordering::Relaxed) >= MAX_CONCURRENT_CONNS {
                        let mut s = stream;
                        send_simple(&mut s, 503, "Service Unavailable", "Busy");
                        continue;
                    }
                    let root_c = canon_root.clone();
                    let tok_c = tok_clone.clone();
                    let conns_c = active_conns.clone();
                    conns_c.fetch_add(1, Ordering::Relaxed);
                    let _ = thread::Builder::new()
                        .name("bloom-scene-req".into())
                        .spawn(move || {
                            handle_connection(stream, &root_c, &tok_c);
                            conns_c.fetch_sub(1, Ordering::Relaxed);
                        });
                }
            })
            .context("spawn scene HTTP server thread")?;

        Ok(Self {
            addr,
            token,
            entry_url,
            origin_prefix,
            shutdown,
            worker: Some(worker),
        })
    }

    pub fn entry_url(&self) -> &str {
        &self.entry_url
    }

    pub fn origin_prefix(&self) -> &str {
        &self.origin_prefix
    }

    #[allow(dead_code)]
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for SceneServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        // Self-connect wakes the blocking `listener.incoming()` immediately.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bloom_scene_test_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_fake_pkg(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let magic = b"PKGV0018";
        out.extend_from_slice(&(magic.len() as u32).to_le_bytes());
        out.extend_from_slice(magic);
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        let mut data = Vec::new();
        for (name, body) in entries {
            let nb = name.as_bytes();
            out.extend_from_slice(&(nb.len() as u32).to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            data.extend_from_slice(body);
        }
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn pkg_inspector_reads_valid_and_rejects_corrupt() {
        let dir = make_temp_dir("pkg");
        let pkg_path = dir.join("scene.pkg");
        fs::write(
            &pkg_path,
            build_fake_pkg(&[
                ("scene.json", b"{}"),
                ("preview.jpg", b"jpeg"),
                ("textures/bg.tex", b"tex"),
            ]),
        )
        .unwrap();
        let info = inspect_pkg_file(&pkg_path).unwrap();
        assert_eq!(info.entry_count, 3);
        assert!(info.has_scene_json);
        assert_eq!(info.embedded_preview.as_deref(), Some("preview.jpg"));
        assert!(format_pkg_notice(&info).contains("scene.json"));

        let bad_path = dir.join("bad.pkg");
        fs::write(&bad_path, b"not a pkg file").unwrap();
        assert!(inspect_pkg_file(&bad_path).is_err());

        // Verify bounded embedded video extraction from PKGV archive.
        let vpkg = dir.join("clip.pkg");
        let payload = b"FAKE_MP4_PAYLOAD_0123456789";
        fs::write(
            &vpkg,
            build_fake_pkg(&[("scene.json", b"{}"), ("media/loop.mp4", payload)]),
        )
        .unwrap();
        let extracted = extract_pkg_video_to(&vpkg, &dir.join("out")).unwrap();
        assert_eq!(fs::read(&extracted).unwrap(), payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_handles_web_subdir_and_workshop_video() {
        let dir = make_temp_dir("detect");
        fs::create_dir_all(dir.join("web")).unwrap();
        fs::write(
            dir.join("web/index.html"),
            "<html><head><title>Moon Scene</title></head><body></body></html>",
        )
        .unwrap();
        fs::write(dir.join("poster.png"), vec![0u8; 64]).unwrap();

        match detect_sideload_source(&dir).unwrap() {
            SideloadSource::WebScene {
                entry,
                name,
                preview_path,
                ..
            } => {
                assert_eq!(entry, "web/index.html");
                assert_eq!(name, "Moon Scene");
                assert!(preview_path.is_some());
            }
            other => panic!("Expected WebScene, got {other:?}"),
        }

        let vid_dir = make_temp_dir("wvid");
        fs::write(vid_dir.join("clip.mp4"), b"mp4").unwrap();
        fs::write(
            vid_dir.join("project.json"),
            r#"{"title":"Rain Loop","type":"video","file":"clip.mp4"}"#,
        )
        .unwrap();
        match detect_sideload_source(&vid_dir).unwrap() {
            SideloadSource::WorkshopVideo { video_path, name } => {
                assert_eq!(name, "Rain Loop");
                assert!(video_path.ends_with("clip.mp4"));
            }
            other => panic!("Expected WorkshopVideo, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&vid_dir);
    }

    #[test]
    fn byte_range_parser_handles_full_open_suffix_and_invalid() {
        assert_eq!(parse_byte_range("bytes=0-9", 100), Ok(Some((0, 9))));
        assert_eq!(parse_byte_range("bytes=50-", 100), Ok(Some((50, 99))));
        assert_eq!(parse_byte_range("bytes=-10", 100), Ok(Some((90, 99))));
        assert_eq!(parse_byte_range("bytes=95-500", 100), Ok(Some((95, 99))));
        assert_eq!(parse_byte_range("bytes=100-110", 100), Err(()));
        assert_eq!(parse_byte_range("bytes=10-5", 100), Err(()));
        assert_eq!(parse_byte_range("items=0-5", 100), Ok(None));
    }

    #[test]
    fn server_serves_200_206_and_blocks_traversal_and_bad_token() {
        let dir = make_temp_dir("srv");
        let outside = make_temp_dir("outside");
        fs::write(outside.join("secret.txt"), "top-secret").unwrap();
        fs::write(dir.join("index.html"), "0123456789abcdef").unwrap();

        let srv = SceneServer::start(&dir, "index.html").unwrap();
        let raw_get = |req: &str| -> String {
            let mut s = TcpStream::connect(srv.addr).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut buf = String::new();
            s.read_to_string(&mut buf).unwrap();
            buf
        };

        // 200 OK
        let r1 = raw_get(&format!(
            "GET /{}/index.html HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            srv.token()
        ));
        assert!(r1.starts_with("HTTP/1.1 200 OK"), "got: {r1}");
        assert!(r1.ends_with("0123456789abcdef"));

        // 206 Partial Content
        let r2 = raw_get(&format!(
            "GET /{}/index.html HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=4-9\r\n\r\n",
            srv.token()
        ));
        assert!(r2.starts_with("HTTP/1.1 206 Partial Content"), "got: {r2}");
        assert!(r2.contains("Content-Range: bytes 4-9/16"));
        assert!(r2.ends_with("456789"));

        // Wrong token blocked
        let r3 = raw_get("GET /deadbeef/index.html HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(r3.starts_with("HTTP/1.1 404 Not Found"), "got: {r3}");

        // Path traversal blocked
        let r4 = raw_get(&format!(
            "GET /{}/../{}/secret.txt HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            srv.token(),
            outside.file_name().unwrap().to_str().unwrap()
        ));
        assert!(r4.starts_with("HTTP/1.1 404 Not Found"), "got: {r4}");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }
}
