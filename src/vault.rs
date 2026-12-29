use crate::config::AppConfig;
use crate::ui::AppEvent;
use crate::updater::download::{build_agent, resolve_redirect_url, validate_release_url, EndpointRole, MAX_REDIRECTS};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;
use tao::event_loop::EventLoopProxy;

pub const VAULT_MAGIC: &[u8; 8] = b"BLMPAK01";
pub const VAULT_SCHEME: &str = "bloom-vault://";
pub const DEFAULT_VAULT_FILENAME: &str = "cosmic.bpk";
pub const COSMIC_RELEASE_TAG: &str = "cosmic-pack-v1";
const COSMIC_TIER_MARKER: &str = "cosmic.tier";
const MAX_VAULT_VIDEO_BYTES: u64 = 512 * 1024 * 1024;
const MAX_VAULT_THUMB_BYTES: u64 = 8 * 1024 * 1024;
const MAX_COSMIC_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone)]
struct CachedVault {
    path: PathBuf,
    len: u64,
    modified_ns: u128,
    vault: Vault,
}

fn vault_cache() -> &'static Mutex<Option<CachedVault>> {
    static CACHE: OnceLock<Mutex<Option<CachedVault>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn file_sig(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((meta.len(), modified_ns))
}

pub fn invalidate_vault_cache() {
    if let Ok(mut guard) = vault_cache().lock() {
        *guard = None;
    }
}

pub fn cleanup_partial_vault_downloads() {
    let dir = AppConfig::data_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if (name.starts_with("cosmic") && name.ends_with(".part")) || name.ends_with(".json.tmp") {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CosmicTier {
    #[serde(rename = "1k")]
    OneK,
    #[serde(rename = "2k")]
    TwoK,
    #[serde(rename = "4k")]
    FourK,
}

impl CosmicTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneK => "1k",
            Self::TwoK => "2k",
            Self::FourK => "4k",
        }
    }

    pub fn filename(self) -> &'static str {
        match self {
            Self::OneK => "cosmic-1k.bpk",
            Self::TwoK => "cosmic-2k.bpk",
            Self::FourK => "cosmic-4k.bpk",
        }
    }

    pub fn download_url(self) -> String {
        format!(
            "https://github.com/Bas1cVisuals/Bloom-Studio/releases/download/{COSMIC_RELEASE_TAG}/{}",
            self.filename()
        )
    }

    pub fn from_marker(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "1k" => Some(Self::OneK),
            "2k" => Some(Self::TwoK),
            "4k" => Some(Self::FourK),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CosmicPackState {
    Idle,
    Downloading {
        tier: CosmicTier,
        received_bytes: u64,
        total_bytes: u64,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct UiCosmicInfo {
    pub installed_tier: Option<CosmicTier>,
    pub cached_tiers: Vec<CosmicTier>,
    pub state: CosmicPackState,
}

pub fn tier_vault_path(tier: CosmicTier) -> PathBuf {
    AppConfig::data_dir().join(tier.filename())
}

pub fn cached_cosmic_tiers() -> Vec<CosmicTier> {
    let mut out = Vec::new();
    for t in [CosmicTier::OneK, CosmicTier::TwoK, CosmicTier::FourK] {
        if tier_vault_path(t).is_file() {
            out.push(t);
        }
    }
    // Also detect legacy single-file cosmic.bpk if present and not yet migrated
    if out.is_empty() {
        if let Some(t) = legacy_cosmic_tier() {
            out.push(t);
        }
    }
    out
}

pub fn is_tier_cached(tier: CosmicTier) -> bool {
    let p = tier_vault_path(tier);
    if p.is_file() {
        return Vault::open(&p).is_ok();
    }
    false
}

fn legacy_cosmic_tier() -> Option<CosmicTier> {
    let marker = AppConfig::data_dir().join(COSMIC_TIER_MARKER);
    if let Ok(s) = std::fs::read_to_string(&marker) {
        if let Some(t) = CosmicTier::from_marker(&s) {
            if legacy_candidate_paths().iter().any(|p| p.is_file()) {
                return Some(t);
            }
        }
    }
    for candidate in legacy_candidate_paths() {
        if let Ok(meta) = std::fs::metadata(&candidate) {
            let mb = meta.len() / (1024 * 1024);
            if mb > 0 {
                return Some(if mb < 45 {
                    CosmicTier::OneK
                } else if mb < 95 {
                    CosmicTier::TwoK
                } else {
                    CosmicTier::FourK
                });
            }
        }
    }
    None
}

fn legacy_candidate_paths() -> Vec<PathBuf> {
    let mut out = vec![AppConfig::data_dir().join(DEFAULT_VAULT_FILENAME)];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join(DEFAULT_VAULT_FILENAME));
        }
    }
    out
}

pub fn installed_cosmic_tier() -> Option<CosmicTier> {
    let marker = AppConfig::data_dir().join(COSMIC_TIER_MARKER);
    if let Ok(s) = std::fs::read_to_string(&marker) {
        if let Some(t) = CosmicTier::from_marker(&s) {
            if tier_vault_path(t).is_file()
                || legacy_candidate_paths().iter().any(|p| p.is_file())
            {
                return Some(t);
            }
        }
    }
    // Fall back to any cached tier (prefer highest quality present)
    for t in [CosmicTier::FourK, CosmicTier::TwoK, CosmicTier::OneK] {
        if tier_vault_path(t).is_file() {
            return Some(t);
        }
    }
    legacy_cosmic_tier()
}

pub fn write_installed_tier_marker(tier: CosmicTier) {
    let dir = AppConfig::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(COSMIC_TIER_MARKER), tier.as_str());
}

pub fn spawn_cosmic_download_worker(
    tier: CosmicTier,
    proxy: EventLoopProxy<AppEvent>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let res = download_cosmic_vault(tier, &proxy, &cancel);
        match res {
            Ok(()) => {
                let _ = proxy.send_event(AppEvent::CosmicDownloadCompleted {
                    tier,
                    cancelled: false,
                    error: None,
                });
            }
            Err(e) if cancel.load(Ordering::SeqCst) => {
                let _ = proxy.send_event(AppEvent::CosmicDownloadCompleted {
                    tier,
                    cancelled: true,
                    error: None,
                });
                let _ = e;
            }
            Err(e) => {
                let _ = proxy.send_event(AppEvent::CosmicDownloadCompleted {
                    tier,
                    cancelled: false,
                    error: Some(e),
                });
            }
        }
    });
}

fn download_cosmic_vault(
    tier: CosmicTier,
    proxy: &EventLoopProxy<AppEvent>,
    cancel: &Arc<AtomicBool>,
) -> std::result::Result<(), String> {
    let dest_dir = AppConfig::data_dir();
    std::fs::create_dir_all(&dest_dir).map_err(|e| format!("Failed to prepare app folder: {e}"))?;
    let final_path = tier_vault_path(tier);
    let part_path = dest_dir.join(format!("{}.part", tier.filename()));
    let _ = std::fs::remove_file(&part_path);

    let agent = build_agent()?;

    let mut current = tier.download_url();
    validate_release_url(&current, EndpointRole::Asset, false)?;

    let resp = {
        let mut out = None;
        for hop in 0..=MAX_REDIRECTS {
            let r = agent
                .get(&current)
                .set("User-Agent", concat!("BloomStudio/", env!("CARGO_PKG_VERSION")))
                .call()
                .map_err(|e| format!("Download failed: {e}"))?;
            let status = r.status();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if hop == MAX_REDIRECTS {
                    return Err("Too many redirects while downloading Cosmic Pack".to_string());
                }
                let loc = r
                    .header("Location")
                    .ok_or_else(|| "Missing redirect Location header".to_string())?;
                current = resolve_redirect_url(&current, loc, EndpointRole::Asset)?;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(format!("Server returned HTTP {status} for {}", tier.filename()));
            }
            out = Some(r);
            break;
        }
        out.ok_or_else(|| "No response received".to_string())?
    };

    let total_bytes = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if total_bytes > MAX_COSMIC_DOWNLOAD_BYTES {
        return Err("Cosmic Pack exceeds maximum allowed download size".to_string());
    }

    let mut reader = resp.into_reader();
    let mut file = File::create(&part_path).map_err(|e| format!("Failed to create temp file: {e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut received: u64 = 0;
    let mut last_reported: u64 = 0;

    loop {
        if cancel.load(Ordering::SeqCst) {
            drop(file);
            let _ = std::fs::remove_file(&part_path);
            return Err("Cancelled".to_string());
        }
        let n = reader.read(&mut buf).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("Network read error: {e}")
        })?;
        if n == 0 {
            break;
        }
        received = received
            .checked_add(n as u64)
            .ok_or_else(|| {
                let _ = std::fs::remove_file(&part_path);
                "Download size overflow".to_string()
            })?;
        if received > MAX_COSMIC_DOWNLOAD_BYTES {
            drop(file);
            let _ = std::fs::remove_file(&part_path);
            return Err("Cosmic Pack exceeded maximum allowed download size".to_string());
        }
        file.write_all(&buf[..n]).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("Disk write error: {e}")
        })?;
        if received.saturating_sub(last_reported) >= 512 * 1024 || received == total_bytes {
            last_reported = received;
            let _ = proxy.send_event(AppEvent::CosmicDownloadProgress {
                tier,
                received_bytes: received,
                total_bytes,
            });
        }
    }
    file.flush().map_err(|e| format!("Flush failed: {e}"))?;
    let _ = file.sync_all();
    drop(file);

    if total_bytes > 0 && received != total_bytes {
        let _ = std::fs::remove_file(&part_path);
        return Err("Downloaded Cosmic Pack was incomplete".to_string());
    }

    // Verify encrypted vault header & TOC before replacing existing pack
    Vault::open(&part_path).map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("Downloaded Cosmic Pack failed verification: {e}")
    })?;

    if final_path.exists() {
        let _ = std::fs::remove_file(&final_path);
    }
    std::fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("Failed to install Cosmic Pack: {e}")
    })?;
    write_installed_tier_marker(tier);
    invalidate_vault_cache();
    Ok(())
}

/// Build-time key derivation material for the protected Bloom Studio Cosmic Vault.
/// Combined with the per-vault 16-byte random nonce and block counter via SHA-256 CTR.
const VAULT_KEY_SEED: &[u8] = b"Bas1cVisuals::BloomStudio::SignatureCosmic::Vault::v1::Protected";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntry {
    pub id: String,
    pub name: String,
    pub video_offset: u64,
    pub video_len: u64,
    pub thumb_offset: u64,
    pub thumb_len: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VaultToc {
    version: u32,
    owner: String,
    entries: Vec<VaultEntry>,
}

#[derive(Debug, Clone)]
pub struct Vault {
    path: PathBuf,
    nonce: [u8; 16],
    entries: Vec<VaultEntry>,
}

pub fn is_vault_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with(VAULT_SCHEME)
}

pub fn vault_id_from_path(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    s.strip_prefix(VAULT_SCHEME)
        .filter(|id| !id.is_empty())
        .map(|s| s.to_string())
}

pub fn vault_uri(id: &str) -> PathBuf {
    PathBuf::from(format!("{VAULT_SCHEME}{id}"))
}

fn xor_stream_cipher(data: &mut [u8], nonce: &[u8; 16], stream_id: u64, base_offset: u64) {
    let mut pos = 0usize;
    while pos < data.len() {
        let abs_byte = base_offset + pos as u64;
        let block_idx = abs_byte / 32;
        let in_block = (abs_byte % 32) as usize;

        let mut hasher = Sha256::new();
        hasher.update(VAULT_KEY_SEED);
        hasher.update(nonce);
        hasher.update(stream_id.to_le_bytes());
        hasher.update(block_idx.to_le_bytes());
        let keystream = hasher.finalize();

        let take = (32 - in_block).min(data.len() - pos);
        for i in 0..take {
            data[pos + i] ^= keystream[in_block + i];
        }
        pos += take;
    }
}

fn stable_stream_id(id: &str, is_thumb: bool) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(id.as_bytes());
    hasher.update([if is_thumb { 0xA5 } else { 0x5A }]);
    let digest = hasher.finalize();
    u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ])
}

fn display_name_from_id(id: &str) -> String {
    let stripped = id
        .split_once('_')
        .and_then(|(prefix, rest)| {
            if prefix.chars().all(|c| c.is_ascii_digit()) {
                Some(rest)
            } else {
                None
            }
        })
        .unwrap_or(id);

    stripped
        .split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Vault {
    pub fn default_candidate_paths() -> Vec<PathBuf> {
        let mut out = Vec::new();
        // 1. Prefer the active tier's cached file (cosmic-1k/2k/4k.bpk)
        let marker = AppConfig::data_dir().join(COSMIC_TIER_MARKER);
        if let Ok(s) = std::fs::read_to_string(&marker) {
            if let Some(t) = CosmicTier::from_marker(&s) {
                out.push(tier_vault_path(t));
            }
        }
        // 2. Any other cached tier (highest first)
        for t in [CosmicTier::FourK, CosmicTier::TwoK, CosmicTier::OneK] {
            let p = tier_vault_path(t);
            if !out.contains(&p) {
                out.push(p);
            }
        }
        // 3. Legacy single-file cosmic.bpk in AppData or beside executable
        out.extend(legacy_candidate_paths());
        out
    }

    pub fn open_default() -> Option<Self> {
        let candidates = Self::default_candidate_paths();
        for candidate in candidates {
            if !candidate.is_file() {
                continue;
            }
            let Some((len, modified_ns)) = file_sig(&candidate) else {
                continue;
            };
            if let Ok(guard) = vault_cache().lock() {
                if let Some(cached) = guard.as_ref() {
                    if cached.path == candidate
                        && cached.len == len
                        && cached.modified_ns == modified_ns
                    {
                        return Some(cached.vault.clone());
                    }
                }
            }
            if let Ok(vault) = Self::open(&candidate) {
                if let Ok(mut guard) = vault_cache().lock() {
                    *guard = Some(CachedVault {
                        path: candidate,
                        len,
                        modified_ns,
                        vault: vault.clone(),
                    });
                }
                return Some(vault);
            }
        }
        None
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file_len = std::fs::metadata(path)
            .with_context(|| format!("stat vault {}", path.display()))?
            .len();
        let mut file = File::open(path).with_context(|| format!("open vault {}", path.display()))?;
        let mut magic = [0u8; 8];
        file.read_exact(&mut magic)?;
        if &magic != VAULT_MAGIC {
            bail!("Invalid vault header");
        }

        let mut nonce = [0u8; 16];
        file.read_exact(&mut nonce)?;

        let mut len_buf = [0u8; 8];
        file.read_exact(&mut len_buf)?;
        let toc_len = u64::from_le_bytes(len_buf);
        if toc_len == 0 || toc_len > 2 * 1024 * 1024 || toc_len.saturating_add(32) > file_len {
            bail!("Invalid vault TOC length");
        }

        let mut toc_bytes = vec![0u8; toc_len as usize];
        file.read_exact(&mut toc_bytes)?;
        xor_stream_cipher(&mut toc_bytes, &nonce, 0, 0);

        let toc: VaultToc = serde_json::from_slice(&toc_bytes).context("parse vault TOC")?;
        if toc.version != 1 {
            bail!("Unsupported vault version: {}", toc.version);
        }

        // Strict bounds validation against file length prevents OOM/panic on tampered packs.
        for e in &toc.entries {
            let v_end = e
                .video_offset
                .checked_add(e.video_len)
                .context("vault video offset overflow")?;
            let t_end = e
                .thumb_offset
                .checked_add(e.thumb_len)
                .context("vault thumb offset overflow")?;
            if v_end > file_len || t_end > file_len {
                bail!("vault entry '{}' out of bounds", e.id);
            }
            if e.video_len > MAX_VAULT_VIDEO_BYTES || e.thumb_len > MAX_VAULT_THUMB_BYTES {
                bail!("vault entry '{}' exceeds safety size limit", e.id);
            }
        }

        Ok(Self {
            path: path.to_path_buf(),
            nonce,
            entries: toc.entries,
        })
    }

    pub fn entries(&self) -> &[VaultEntry] {
        &self.entries
    }

    pub fn entry(&self, id: &str) -> Option<&VaultEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn read_video(&self, id: &str) -> Result<Vec<u8>> {
        let entry = self
            .entry(id)
            .with_context(|| format!("vault entry not found: {id}"))?;
        if entry.video_len == 0 || entry.video_len > MAX_VAULT_VIDEO_BYTES {
            bail!("invalid vault video size");
        }
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(entry.video_offset))?;
        let mut buf = vec![0u8; entry.video_len as usize];
        file.read_exact(&mut buf)?;
        xor_stream_cipher(&mut buf, &self.nonce, stable_stream_id(id, false), 0);
        Ok(buf)
    }

    pub fn read_thumb(&self, id: &str) -> Option<Vec<u8>> {
        let entry = self.entry(id)?;
        if entry.thumb_len == 0 || entry.thumb_len > MAX_VAULT_THUMB_BYTES {
            return None;
        }
        let mut file = File::open(&self.path).ok()?;
        file.seek(SeekFrom::Start(entry.thumb_offset)).ok()?;
        let mut buf = vec![0u8; entry.thumb_len as usize];
        file.read_exact(&mut buf).ok()?;
        xor_stream_cipher(&mut buf, &self.nonce, stable_stream_id(id, true), 0);
        Some(buf)
    }
}

/// Packs `<src_dir>/videos/*.mp4` + `<src_dir>/thumbs/*.jpg` into a single encrypted `.bpk` vault.
pub fn pack_vault_from_dir(src_dir: &Path, out_path: &Path) -> Result<usize> {
    let videos_dir = src_dir.join("videos");
    let thumbs_dir = src_dir.join("thumbs");
    if !videos_dir.is_dir() {
        bail!("Missing videos directory: {}", videos_dir.display());
    }

    let mut video_files: Vec<PathBuf> = std::fs::read_dir(&videos_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("mp4"))
                .unwrap_or(false)
        })
        .collect();
    video_files.sort();
    if video_files.is_empty() {
        bail!("No MP4 files found in {}", videos_dir.display());
    }

    // Derive deterministic-free 16-byte nonce from SHA-256 of timestamp + first filename
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut nonce_hasher = Sha256::new();
    nonce_hasher.update(nanos.to_le_bytes());
    nonce_hasher.update(video_files[0].to_string_lossy().as_bytes());
    nonce_hasher.update(std::process::id().to_le_bytes());
    let nonce_digest = nonce_hasher.finalize();
    let mut nonce = [0u8; 16];
    nonce.copy_from_slice(&nonce_digest[..16]);

    let mut entries = Vec::with_capacity(video_files.len());
    let mut payloads: Vec<(String, Vec<u8>, Vec<u8>)> = Vec::with_capacity(video_files.len());

    for vf in video_files {
        let id = vf
            .file_stem()
            .and_then(|s| s.to_str())
            .context("invalid video stem")?
            .to_string();
        let name = display_name_from_id(&id);

        let mut video_bytes = std::fs::read(&vf)?;
        xor_stream_cipher(&mut video_bytes, &nonce, stable_stream_id(&id, false), 0);

        let thumb_path = thumbs_dir.join(format!("{id}.jpg"));
        let mut thumb_bytes = if thumb_path.is_file() {
            std::fs::read(&thumb_path)?
        } else {
            Vec::new()
        };
        if !thumb_bytes.is_empty() {
            xor_stream_cipher(&mut thumb_bytes, &nonce, stable_stream_id(&id, true), 0);
        }

        entries.push(VaultEntry {
            id: id.clone(),
            name,
            video_offset: 0,
            video_len: video_bytes.len() as u64,
            thumb_offset: 0,
            thumb_len: thumb_bytes.len() as u64,
        });
        payloads.push((id, video_bytes, thumb_bytes));
    }

    // Two-pass TOC offset calculation (byte length of JSON stays fixed when we zero-pad? No — iterate until fixed!)
    let mut toc_len = 0u64;
    let mut final_toc_bytes = Vec::new();
    for _ in 0..8 {
        let mut cursor = 8u64 + 16u64 + 8u64 + toc_len;
        for entry in &mut entries {
            entry.video_offset = cursor;
            cursor += entry.video_len;
            entry.thumb_offset = cursor;
            cursor += entry.thumb_len;
        }
        let toc = VaultToc {
            version: 1,
            owner: "Bas1c Visuals".to_string(),
            entries: entries.clone(),
        };
        let raw = serde_json::to_vec(&toc)?;
        if raw.len() as u64 == toc_len {
            final_toc_bytes = raw;
            break;
        }
        toc_len = raw.len() as u64;
    }
    if final_toc_bytes.is_empty() {
        bail!("Failed to converge vault TOC size");
    }

    xor_stream_cipher(&mut final_toc_bytes, &nonce, 0, 0);

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = File::create(out_path)?;
    out.write_all(VAULT_MAGIC)?;
    out.write_all(&nonce)?;
    out.write_all(&(final_toc_bytes.len() as u64).to_le_bytes())?;
    out.write_all(&final_toc_bytes)?;
    for (_, v_bytes, t_bytes) in payloads {
        out.write_all(&v_bytes)?;
        out.write_all(&t_bytes)?;
    }
    out.flush()?;
    Ok(entries.len())
}

/// Handles `--pack-vault <src_dir> <out_path>` CLI mode before starting any GUI.
pub fn run_pack_cli_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) != Some("--pack-vault") {
        return None;
    }
    let (Some(src), Some(dst)) = (args.get(2), args.get(3)) else {
        eprintln!("Usage: --pack-vault <src_dir> <out_bpk>");
        return Some(2);
    };
    match pack_vault_from_dir(Path::new(src), Path::new(dst)) {
        Ok(count) => {
            println!("Packed {count} encrypted wallpaper(s) into {dst}");
            Some(0)
        }
        Err(e) => {
            eprintln!("Vault pack failed: {e:#}");
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_roundtrip_encrypts_and_decrypts_without_plaintext_leak() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("bloom_vault_test_{now}"));
        std::fs::create_dir_all(dir.join("videos")).unwrap();
        std::fs::create_dir_all(dir.join("thumbs")).unwrap();

        let fake_mp4 = b"\x00\x00\x00\x18ftypmp42SUPER_SECRET_VIDEO_PAYLOAD_1234567890";
        let fake_jpg = b"\xff\xd8\xff\xe0JFIF_SECRET_THUMB_98765";
        std::fs::write(dir.join("videos/01_crimson_supernova.mp4"), fake_mp4).unwrap();
        std::fs::write(dir.join("thumbs/01_crimson_supernova.jpg"), fake_jpg).unwrap();

        let vault_path = dir.join("cosmic.bpk");
        let count = pack_vault_from_dir(&dir, &vault_path).unwrap();
        assert_eq!(count, 1);

        let raw_vault = std::fs::read(&vault_path).unwrap();
        assert!(raw_vault.starts_with(VAULT_MAGIC));
        // Neither video magic nor thumbnail magic nor secret text may appear in plaintext
        assert!(!raw_vault.windows(4).any(|w| w == b"ftyp"));
        assert!(!raw_vault.windows(12).any(|w| w == b"SUPER_SECRET"));
        assert!(!raw_vault.windows(4).any(|w| w == b"JFIF"));

        let vault = Vault::open(&vault_path).unwrap();
        assert_eq!(vault.entries().len(), 1);
        assert_eq!(vault.entries()[0].name, "Crimson Supernova");
        assert_eq!(vault.read_video("01_crimson_supernova").unwrap(), fake_mp4);
        assert_eq!(vault.read_thumb("01_crimson_supernova").unwrap(), fake_jpg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_vault_uris_cleanly() {
        let p = vault_uri("03_gargantua_horizon");
        assert!(is_vault_path(&p));
        assert_eq!(vault_id_from_path(&p).as_deref(), Some("03_gargantua_horizon"));
        assert!(!is_vault_path(Path::new(r"C:\Videos\test.mp4")));
    }
}
