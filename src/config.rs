use crate::updater::UpdateConfig;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

enum ConfigWriteMsg {
    Write { path: PathBuf, json: String },
    Flush(mpsc::SyncSender<()>),
}

fn config_writer_tx() -> &'static mpsc::Sender<ConfigWriteMsg> {
    static TX: OnceLock<mpsc::Sender<ConfigWriteMsg>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<ConfigWriteMsg>();
        let _ = std::thread::Builder::new()
            .name("bloom-config-writer".into())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    let mut pending: HashMap<PathBuf, String> = HashMap::new();
                    let mut flush_waiters: Vec<mpsc::SyncSender<()>> = Vec::new();
                    match msg {
                        ConfigWriteMsg::Write { path, json } => {
                            pending.insert(path, json);
                        }
                        ConfigWriteMsg::Flush(done) => flush_waiters.push(done),
                    }
                    // Coalesce burst writes into one atomic write per target path.
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            ConfigWriteMsg::Write { path, json } => {
                                pending.insert(path, json);
                            }
                            ConfigWriteMsg::Flush(done) => flush_waiters.push(done),
                        }
                    }
                    for (path, json) in pending {
                        if let Err(e) = write_atomic_json(&path, &json) {
                            let log_dir = AppConfig::data_dir();
                            let _ = fs::create_dir_all(&log_dir);
                            let log_path = log_dir.join("bloom.log");
                            if let Ok(mut f) = fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(log_path)
                            {
                                use std::io::Write;
                                let _ = writeln!(f, "Async config save failed: {e:#}");
                            }
                        }
                    }
                    for waiter in flush_waiters {
                        let _ = waiter.send(());
                    }
                }
            });
        tx
    })
}

fn write_atomic_json(path: &Path, json: &str) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .context("Config path has no parent directory")?;
    fs::create_dir_all(dir).with_context(|| format!("create dir {}", dir.display()))?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = fs::File::create(&tmp).with_context(|| format!("write {}", tmp.display()))?;
        use std::io::Write;
        f.write_all(json.as_bytes())
            .with_context(|| format!("write {}", tmp.display()))?;
        let _ = f.sync_all();
    }
    fs::rename(&tmp, path)
        .with_context(|| format!("replace {} with {}", path.display(), tmp.display()))?;
    Ok(())
}

/// Blocks until all queued background config writes have been atomically persisted.
pub fn flush_async_saves() {
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    if config_writer_tx().send(ConfigWriteMsg::Flush(done_tx)).is_ok() {
        let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
    }
}

pub const CURRENT_SCHEMA_VERSION: u32 = 3;

fn default_legacy_schema_version() -> u32 {
    1
}

pub const SHADER_URI_PREFIX: &str = "bloom-shader://";

#[cfg(any(target_os = "windows", test))]
pub fn shader_uri(id: &str) -> PathBuf {
    PathBuf::from(format!("{SHADER_URI_PREFIX}{id}"))
}

pub fn shader_id_from_path(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let rest = s
        .strip_prefix(SHADER_URI_PREFIX)
        .or_else(|| s.strip_prefix("bloom-shader:\\\\"))?;
    let id = rest.trim_matches(['/', '\\']);
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

pub fn is_shader_path(path: &Path) -> bool {
    shader_id_from_path(path).is_some()
}

pub fn is_builtin_protected_path(path: &Path) -> bool {
    crate::vault::is_vault_path(path) || is_shader_path(path)
}

pub fn is_protected_wallpaper(item: &WallpaperItem) -> bool {
    is_builtin_protected_path(&item.path)
        || (item.kind == WallpaperKind::Shader && item.id.starts_with("ripple_"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperKind {
    Static,
    Video,
    Shader,
    Package,
    Scene,
}

impl WallpaperKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".ripple.json") {
            return Some(Self::Shader);
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => Some(Self::Static),
            "mp4" | "webm" | "mkv" | "mov" | "wmv" | "avi" | "m4v" => Some(Self::Video),
            "hlsl" => Some(Self::Shader),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FitMode {
    #[default]
    Fill,
    Fit,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccentMode {
    #[default]
    Teal,
    Mono,
    Indigo,
    Amber,
    Rose,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderParams {
    pub speed: f32,
    pub intensity: f32,
    pub hue_shift: f32,
    pub sync_accent: bool,
}

impl Default for ShaderParams {
    fn default() -> Self {
        Self {
            speed: 1.0,
            intensity: 1.0,
            hue_shift: 0.0,
            sync_accent: false,
        }
    }
}

impl ShaderParams {
    pub fn clamped(mut self) -> Self {
        self.speed = if self.speed.is_finite() {
            self.speed.clamp(0.2, 2.5)
        } else {
            1.0
        };
        self.intensity = if self.intensity.is_finite() {
            self.intensity.clamp(0.4, 1.6)
        } else {
            1.0
        };
        self.hue_shift = if self.hue_shift.is_finite() {
            self.hue_shift.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClockColorMode {
    #[default]
    White,
    Accent,
    Warm,
    Dark,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClockStyle {
    #[default]
    Quartz,
    Tube,
    Matrix,
    Analog,
    Font,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ColonMode {
    Off,
    Solid,
    #[default]
    Pulse,
    Tick,
}

fn default_clock_unit() -> f32 {
    1.0
}

fn default_clock_opacity() -> f32 {
    0.92
}

fn default_clock_glow() -> f32 {
    0.25
}

fn default_clock_pos() -> f32 {
    0.5
}

fn default_clock_ghost() -> f32 {
    0.0
}

fn default_clock_font_family() -> String {
    "Segoe UI Variable Display".to_string()
}

fn default_clock_font_weight() -> u16 {
    300
}

fn default_clock_custom_color() -> String {
    "#38bdf8".to_string()
}

/// Strictly validates and normalizes a `#rrggbb` (or `#rgb`) hex color string.
/// Falls back to `#38bdf8` on invalid input.
pub fn sanitize_hex_color(raw: &str) -> String {
    let s = raw.trim().trim_start_matches('#');
    if s.len() == 3 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut out = String::with_capacity(7);
        out.push('#');
        for b in s.bytes() {
            let ch = (b as char).to_ascii_lowercase();
            out.push(ch);
            out.push(ch);
        }
        return out;
    }
    if s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return format!("#{}", s.to_ascii_lowercase());
    }
    default_clock_custom_color()
}

/// Parses a `#rrggbb` hex string into normalized linear-ish `[r, g, b]` in `0.0..=1.0`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn parse_hex_rgb(raw: &str) -> [f32; 3] {
    let clean = sanitize_hex_color(raw);
    let h = &clean[1..];
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0x38) as f32 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0xbd) as f32 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0xf8) as f32 / 255.0;
    [r, g, b]
}

pub fn sanitize_font_family(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '<' && *c != '>')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        default_clock_font_family()
    } else {
        cleaned
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockConfig {
    pub enabled: bool,
    pub style: ClockStyle,
    #[serde(default = "default_true")]
    pub use_24h: bool,
    #[serde(default = "default_true")]
    pub show_seconds: bool,
    #[serde(default = "default_true")]
    pub leading_zero: bool,
    #[serde(default = "default_true")]
    pub blink_colon: bool,
    pub colon_mode: ColonMode,
    pub smooth_sweep: bool,
    pub backing_plate: bool,
    #[serde(default = "default_clock_unit")]
    pub size: f32,
    #[serde(default = "default_clock_pos")]
    pub pos_x: f32,
    #[serde(default = "default_clock_pos")]
    pub pos_y: f32,
    #[serde(default = "default_clock_opacity")]
    pub opacity: f32,
    #[serde(default = "default_clock_glow")]
    pub glow: f32,
    #[serde(default = "default_clock_unit")]
    pub thickness: f32,
    #[serde(default = "default_clock_unit")]
    pub spacing: f32,
    pub slant: f32,
    #[serde(default = "default_clock_ghost")]
    pub ghost: f32,
    pub color: ClockColorMode,
    #[serde(default = "default_clock_custom_color")]
    pub custom_color: String,
    #[serde(default = "default_clock_font_family")]
    pub font_family: String,
    #[serde(default = "default_clock_font_weight")]
    pub font_weight: u16,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            style: ClockStyle::Quartz,
            use_24h: true,
            show_seconds: true,
            leading_zero: true,
            blink_colon: true,
            colon_mode: ColonMode::Pulse,
            smooth_sweep: true,
            backing_plate: false,
            size: 1.0,
            pos_x: 0.5,
            pos_y: 0.5,
            opacity: 0.92,
            glow: 0.25,
            thickness: 1.0,
            spacing: 1.0,
            slant: 0.0,
            ghost: 0.0,
            color: ClockColorMode::White,
            custom_color: default_clock_custom_color(),
            font_family: default_clock_font_family(),
            font_weight: default_clock_font_weight(),
        }
    }
}

impl ClockConfig {
    pub fn clamped(mut self) -> Self {
        let clamp_finite = |v: f32, lo: f32, hi: f32, def: f32| -> f32 {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        };
        self.size = clamp_finite(self.size, 0.35, 2.4, 1.0);
        self.pos_x = clamp_finite(self.pos_x, 0.05, 0.95, 0.5);
        self.pos_y = clamp_finite(self.pos_y, 0.05, 0.95, 0.5);
        self.opacity = clamp_finite(self.opacity, 0.15, 1.0, 0.92);
        self.glow = clamp_finite(self.glow, 0.0, 1.0, 0.25);
        self.thickness = clamp_finite(self.thickness, 0.5, 1.6, 1.0);
        self.spacing = clamp_finite(self.spacing, 0.7, 1.5, 1.0);
        self.slant = clamp_finite(self.slant, 0.0, 0.32, 0.0);
        self.ghost = clamp_finite(self.ghost, 0.0, 0.35, 0.0);
        self.custom_color = sanitize_hex_color(&self.custom_color);
        self.font_family = sanitize_font_family(&self.font_family);
        self.font_weight = ((self.font_weight.clamp(100, 900) + 50) / 100) * 100;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneProfile {
    pub id: String,
    pub name: String,
    pub active_wallpaper_id: Option<String>,
    #[serde(default)]
    pub per_monitor: HashMap<String, String>,
    #[serde(default)]
    pub fit_mode: FitMode,
    #[serde(default = "default_true")]
    pub apply_to_all: bool,
    #[serde(default = "default_true")]
    pub muted: bool,
    #[serde(default)]
    pub eco_mode: bool,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub accent: AccentMode,
    #[serde(default)]
    pub shader_params: ShaderParams,
    #[serde(default)]
    pub clock: ClockConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaylistConfig {
    pub enabled: bool,
    pub interval_minutes: u32,
    pub shuffle: bool,
    pub on_wake: bool,
    pub item_ids: Vec<String>,
    pub folder_path: Option<PathBuf>,
    pub day_night_enabled: bool,
    pub day_start_hour: u8,
    pub night_start_hour: u8,
    pub day_wallpaper_id: Option<String>,
    pub night_wallpaper_id: Option<String>,
}

impl Default for PlaylistConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: 30,
            shuffle: false,
            on_wake: false,
            item_ids: Vec::new(),
            folder_path: None,
            day_night_enabled: false,
            day_start_hour: 7,
            night_start_hour: 19,
            day_wallpaper_id: None,
            night_wallpaper_id: None,
        }
    }
}

/// Scans a user-chosen rotation folder for supported wallpaper files (non-recursive, sorted, capped at 250).
pub fn scan_playlist_folder(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            if !p.is_file() {
                return false;
            }
            let Some(ext) = p.extension().and_then(|s| s.to_str()) else {
                return false;
            };
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "mp4" | "webm" | "mkv" | "mov" | "pkg"
            )
        })
        .collect();
    files.sort();
    files.truncate(250);
    files
}

impl PlaylistConfig {
    pub fn clamped_interval_minutes(&self) -> u32 {
        self.interval_minutes.clamp(1, 1440)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperItem {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub kind: WallpaperKind,
    pub thumb_path: Option<PathBuf>,
    pub added_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub fit_mode: FitMode,
    pub theme: ThemeMode,
    pub accent: AccentMode,
    pub muted: bool,
    pub volume: f32,
    pub pause_on_fullscreen: bool,
    #[serde(default = "default_true")]
    pub per_monitor_fullscreen: bool,
    pub pause_on_battery: bool,
    pub eco_mode: bool,
    pub launch_on_startup: bool,
    pub start_minimized: bool,
    pub apply_to_all: bool,
    #[serde(default = "default_true")]
    pub show_cosmic: bool,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub global_hotkeys: bool,
    #[serde(default)]
    pub shader_params: ShaderParams,
    #[serde(default)]
    pub clock: ClockConfig,
    #[serde(default = "default_true")]
    pub scene_interactive: bool,
    #[serde(default)]
    pub shader_audio_reactive: bool,
    #[serde(default)]
    pub enable_html_pages: bool,
    #[serde(default = "default_true")]
    pub duck_on_media: bool,
    #[serde(default)]
    pub sync_windows_accent: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fit_mode: FitMode::Fill,
            theme: ThemeMode::Dark,
            accent: AccentMode::Teal,
            muted: true,
            volume: 0.4,
            pause_on_fullscreen: true,
            per_monitor_fullscreen: true,
            pause_on_battery: true,
            eco_mode: false,
            launch_on_startup: false,
            start_minimized: true,
            apply_to_all: true,
            show_cosmic: true,
            onboarding_completed: false,
            global_hotkeys: false,
            shader_params: ShaderParams::default(),
            clock: ClockConfig::default(),
            scene_interactive: true,
            shader_audio_reactive: false,
            enable_html_pages: false,
            duck_on_media: true,
            sync_windows_accent: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default = "default_legacy_schema_version")]
    pub schema_version: u32,
    pub wallpapers: Vec<WallpaperItem>,
    pub active_wallpaper_id: Option<String>,
    pub per_monitor: HashMap<String, String>,
    pub settings: Settings,
    pub updates: UpdateConfig,
    #[serde(default)]
    pub scenes: Vec<SceneProfile>,
    #[serde(default)]
    pub active_scene_id: Option<String>,
    #[serde(default)]
    pub playlist: PlaylistConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            wallpapers: Vec::new(),
            active_wallpaper_id: None,
            per_monitor: HashMap::new(),
            settings: Settings::default(),
            updates: UpdateConfig::default(),
            scenes: Vec::new(),
            active_scene_id: None,
            playlist: PlaylistConfig::default(),
        }
    }
}

pub fn normalize_windows_path(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{}", stripped))
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

/// Canonicalizes a path string for deduplication.
/// When `case_insensitive` is true (Windows), normalizes slashes and ASCII casing
/// and strips extended-length `\\?\` prefixes.
fn dedup_key_with_mode(path: &Path, case_insensitive: bool) -> String {
    let normalized = normalize_windows_path(path.to_path_buf());
    let s = normalized.to_string_lossy();
    if case_insensitive {
        s.replace('/', "\\").to_ascii_lowercase()
    } else {
        s.into_owned()
    }
}

pub fn path_dedup_key(path: &Path) -> String {
    dedup_key_with_mode(path, cfg!(target_os = "windows"))
}

pub fn paths_equivalent(a: &Path, b: &Path) -> bool {
    path_dedup_key(a) == path_dedup_key(b)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadReport {
    pub migrated_from_version: Option<u32>,
    pub backup_path: Option<PathBuf>,
    pub load_warning: Option<String>,
}

impl AppConfig {
    pub fn data_dir() -> PathBuf {
        #[cfg(target_os = "windows")]
        {
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let new_dir = PathBuf::from(&local).join("BloomStudio");
                let old_dir = PathBuf::from(local).join("Aurapaper");
                if !new_dir.exists() && old_dir.exists() {
                    let _ = std::fs::rename(&old_dir, &new_dir);
                }
                if new_dir.exists() || !old_dir.exists() {
                    return new_dir;
                }
                return old_dir;
            }
            if let Some(home) = std::env::var_os("USERPROFILE") {
                return PathBuf::from(home).join(".bloom-studio");
            }
            PathBuf::from(".bloom-studio")
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
                return PathBuf::from(xdg).join("bloom-studio");
            }
            if let Some(home) = std::env::var_os("HOME") {
                return PathBuf::from(home).join(".local/share/bloom-studio");
            }
            PathBuf::from(".bloom-studio")
        }
    }

    pub fn thumbs_dir() -> PathBuf {
        Self::data_dir().join("thumbs")
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.json")
    }

    pub fn load() -> (Self, LoadReport) {
        Self::load_from_path(&Self::config_path())
    }

    pub fn load_from_path(path: &Path) -> (Self, LoadReport) {
        let mut report = LoadReport {
            migrated_from_version: None,
            backup_path: None,
            load_warning: None,
        };

        if !path.exists() {
            return (Self::default(), report);
        }

        let raw = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                report.load_warning =
                    Some(format!("Failed to read config {}: {e}", path.display()));
                return (Self::default(), report);
            }
        };
        // Strip UTF-8 BOM (PowerShell 5.1 / Notepad) so valid configs are never treated as corrupt.
        let clean_raw = raw.trim_start_matches('\u{feff}');

        let mut cfg = match serde_json::from_str::<Self>(clean_raw) {
            Ok(c) => c,
            Err(e) => {
                let bak = path.with_extension("json.corrupt.bak");
                let _ = fs::copy(path, &bak);
                report.backup_path = Some(bak.clone());
                report.load_warning = Some(format!(
                    "Config {} was invalid ({e}); backed up to {}",
                    path.display(),
                    bak.display()
                ));
                return (Self::default(), report);
            }
        };

        if let Some(from_ver) = cfg.migrate() {
            report.migrated_from_version = Some(from_ver);
        }
        (cfg, report)
    }

    /// Migrates older schema versions (e.g., v0.1.0 unversioned config) to `CURRENT_SCHEMA_VERSION`.
    /// Preserves existing settings, library items, and active/per-monitor wallpaper assignments.
    pub fn migrate(&mut self) -> Option<u32> {
        self.settings.volume = self.settings.volume.clamp(0.0, 1.0);
        if self.schema_version >= CURRENT_SCHEMA_VERSION {
            for w in &mut self.wallpapers {
                w.path = normalize_windows_path(w.path.clone());
            }
            return None;
        }

        let original_version = self.schema_version;

        // Normalize all paths and deduplicate any legacy case/UNC duplicates while remapping IDs.
        let mut seen_keys: HashMap<String, String> = HashMap::new();
        let mut id_remap: HashMap<String, String> = HashMap::new();
        let mut deduped = Vec::with_capacity(self.wallpapers.len());

        for mut w in std::mem::take(&mut self.wallpapers) {
            w.path = normalize_windows_path(w.path);
            let key = path_dedup_key(&w.path);
            if let Some(canonical_id) = seen_keys.get(&key) {
                id_remap.insert(w.id.clone(), canonical_id.clone());
            } else {
                seen_keys.insert(key, w.id.clone());
                deduped.push(w);
            }
        }
        self.wallpapers = deduped;

        if let Some(active) = &self.active_wallpaper_id {
            if let Some(mapped) = id_remap.get(active) {
                self.active_wallpaper_id = Some(mapped.clone());
            }
        }
        for val in self.per_monitor.values_mut() {
            if let Some(mapped) = id_remap.get(val) {
                *val = mapped.clone();
            }
        }

        self.schema_version = CURRENT_SCHEMA_VERSION;
        Some(original_version)
    }

    pub fn save(&self) -> Result<()> {
        Self::save_to_path(self, &Self::config_path())
    }

    /// Serializes on the caller thread and performs the atomic disk write + sync_all
    /// on a dedicated coalescing background thread so UI clicks never stall on NTFS.
    pub fn save_async(&self) -> Result<()> {
        let path = Self::config_path();
        let thumbs = Self::thumbs_dir();
        if !thumbs.exists() {
            let _ = fs::create_dir_all(&thumbs);
        }
        let json = serde_json::to_string_pretty(self)?;
        config_writer_tx()
            .send(ConfigWriteMsg::Write { path, json })
            .map_err(|_| anyhow::anyhow!("config writer thread unavailable"))?;
        Ok(())
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .context("Config path has no parent directory")?;
        fs::create_dir_all(dir).with_context(|| format!("create dir {}", dir.display()))?;
        if path == Self::config_path() {
            let thumbs = Self::thumbs_dir();
            fs::create_dir_all(&thumbs)
                .with_context(|| format!("create dir {}", thumbs.display()))?;
        }

        let json = serde_json::to_string_pretty(self)?;
        write_atomic_json(path, &json)
    }

    pub fn add_wallpaper(
        &mut self,
        path: PathBuf,
        thumb_path: Option<PathBuf>,
    ) -> Option<WallpaperItem> {
        let kind = WallpaperKind::from_path(&path)?;
        let canonical = normalize_windows_path(fs::canonicalize(&path).unwrap_or(path));

        if let Some(existing) = self
            .wallpapers
            .iter_mut()
            .find(|w| paths_equivalent(&w.path, &canonical))
        {
            if existing.thumb_path.is_none() && thumb_path.is_some() {
                existing.thumb_path = thumb_path;
            }
            return Some(existing.clone());
        }

        let name = canonical
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Wallpaper")
            .to_string();

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let existing_ids: HashSet<&str> = self.wallpapers.iter().map(|w| w.id.as_str()).collect();
        let mut id = make_id(&canonical, now);
        let mut suffix = 1u32;
        while existing_ids.contains(id.as_str()) {
            id = format!("{}_{}", make_id(&canonical, now), suffix);
            suffix += 1;
        }

        let item = WallpaperItem {
            id,
            name,
            path: canonical,
            kind,
            thumb_path,
            added_at: now,
        };
        self.wallpapers.insert(0, item.clone());
        Some(item)
    }

    pub fn add_package_wallpaper(
        &mut self,
        pkg_path: PathBuf,
        name: String,
        thumb_path: Option<PathBuf>,
    ) -> WallpaperItem {
        let canonical = normalize_windows_path(fs::canonicalize(&pkg_path).unwrap_or(pkg_path));
        let clean_name = {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                canonical
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("Scene Package")
                    .to_string()
            } else {
                trimmed.chars().take(64).collect()
            }
        };

        if let Some(existing) = self
            .wallpapers
            .iter_mut()
            .find(|w| w.kind == WallpaperKind::Package && paths_equivalent(&w.path, &canonical))
        {
            if existing.thumb_path.is_none() && thumb_path.is_some() {
                existing.thumb_path = thumb_path;
            }
            existing.name = clean_name;
            return existing.clone();
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let existing_ids: HashSet<&str> = self.wallpapers.iter().map(|w| w.id.as_str()).collect();
        let mut id = make_id(&canonical, now);
        let mut suffix = 1u32;
        while existing_ids.contains(id.as_str()) {
            id = format!("{}_{}", make_id(&canonical, now), suffix);
            suffix += 1;
        }

        let item = WallpaperItem {
            id,
            name: clean_name,
            path: canonical,
            kind: WallpaperKind::Package,
            thumb_path,
            added_at: now,
        };
        self.wallpapers.insert(0, item.clone());
        item
    }

    pub fn add_scene_wallpaper(
        &mut self,
        root_dir: PathBuf,
        name: String,
        thumb_path: Option<PathBuf>,
    ) -> WallpaperItem {
        let canonical = normalize_windows_path(fs::canonicalize(&root_dir).unwrap_or(root_dir));
        let clean_name = {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                canonical
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Interactive Scene")
                    .to_string()
            } else {
                trimmed.chars().take(64).collect()
            }
        };

        if let Some(existing) = self
            .wallpapers
            .iter_mut()
            .find(|w| w.kind == WallpaperKind::Scene && paths_equivalent(&w.path, &canonical))
        {
            if existing.thumb_path.is_none() && thumb_path.is_some() {
                existing.thumb_path = thumb_path;
            }
            existing.name = clean_name;
            return existing.clone();
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let existing_ids: HashSet<&str> = self.wallpapers.iter().map(|w| w.id.as_str()).collect();
        let mut id = make_id(&canonical, now);
        let mut suffix = 1u32;
        while existing_ids.contains(id.as_str()) {
            id = format!("{}_{}", make_id(&canonical, now), suffix);
            suffix += 1;
        }

        let item = WallpaperItem {
            id,
            name: clean_name,
            path: canonical,
            kind: WallpaperKind::Scene,
            thumb_path,
            added_at: now,
        };
        self.wallpapers.insert(0, item.clone());
        item
    }

    pub fn remove_wallpaper(&mut self, id: &str) -> bool {
        if let Some(item) = self.wallpapers.iter().find(|w| w.id == id) {
            // In-house vault, built-in shader & pinned ripple wallpapers are protected and cannot be removed.
            if is_protected_wallpaper(item) {
                return false;
            }
            if let Some(thumb) = &item.thumb_path {
                let _ = fs::remove_file(thumb);
            }
        }
        let before = self.wallpapers.len();
        self.wallpapers.retain(|w| w.id != id);
        if self.active_wallpaper_id.as_deref() == Some(id) {
            self.active_wallpaper_id = None;
        }
        self.per_monitor.retain(|_, v| v != id);
        self.playlist.item_ids.retain(|v| v != id);
        if self.playlist.day_wallpaper_id.as_deref() == Some(id) {
            self.playlist.day_wallpaper_id = None;
        }
        if self.playlist.night_wallpaper_id.as_deref() == Some(id) {
            self.playlist.night_wallpaper_id = None;
        }
        for s in &mut self.scenes {
            if s.active_wallpaper_id.as_deref() == Some(id) {
                s.active_wallpaper_id = None;
            }
            s.per_monitor.retain(|_, v| v != id);
        }
        self.wallpapers.len() != before
    }

    pub fn validate_import_path(path: &Path) -> std::result::Result<(), String> {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
        if path.is_dir() {
            return Err(format!(
                "\"{name}\" is a folder. Choose or drop individual image or video files."
            ));
        }
        if !path.is_file() {
            return Err(format!("\"{name}\" could not be found or opened."));
        }
        if WallpaperKind::from_path(path).is_none() {
            return Err(format!(
                "\"{name}\" is not a supported format (MP4, WebM, MKV, MOV, WMV, AVI, M4V, PNG, JPG, WebP, BMP, HLSL, PKG, .ripple.json)."
            ));
        }
        Ok(())
    }

    pub fn relocate_wallpaper(
        &mut self,
        id: &str,
        new_path: PathBuf,
    ) -> std::result::Result<(PathBuf, WallpaperKind), String> {
        if let Some(existing) = self.wallpapers.iter().find(|w| w.id == id) {
            if is_protected_wallpaper(existing) {
                return Err(
                    "Built-in wallpapers are protected and cannot be relocated.".to_string(),
                );
            }
        }
        Self::validate_import_path(&new_path)?;
        let kind = WallpaperKind::from_path(&new_path)
            .ok_or_else(|| "Unsupported wallpaper file type.".to_string())?;
        let canonical = normalize_windows_path(fs::canonicalize(&new_path).unwrap_or(new_path));

        if self
            .wallpapers
            .iter()
            .any(|w| w.id != id && paths_equivalent(&w.path, &canonical))
        {
            return Err("That file is already in your library.".to_string());
        }

        let item = self
            .wallpapers
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or_else(|| "Wallpaper entry no longer exists.".to_string())?;

        if let Some(old_thumb) = item.thumb_path.take() {
            let _ = fs::remove_file(old_thumb);
        }
        if let Some(stem) = canonical.file_stem().and_then(|s| s.to_str()) {
            item.name = stem.to_string();
        }
        item.path = canonical.clone();
        item.kind = kind;

        Ok((canonical, kind))
    }

    pub fn find_wallpaper(&self, id: &str) -> Option<&WallpaperItem> {
        self.wallpapers.iter().find(|w| w.id == id)
    }

    pub fn is_item_missing(item: &WallpaperItem) -> bool {
        if is_builtin_protected_path(&item.path) {
            return false;
        }
        !item.path.exists()
    }

    pub fn save_scene(&mut self, raw_name: &str) -> SceneProfile {
        let name = raw_name.trim();
        let clean_name = if name.is_empty() {
            format!("Scene {}", self.scenes.len() + 1)
        } else {
            name.chars().take(40).collect()
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut id = format!("scene_{now}");
        let existing_ids: HashSet<&str> = self.scenes.iter().map(|s| s.id.as_str()).collect();
        let mut n = 1u32;
        while existing_ids.contains(id.as_str()) {
            id = format!("scene_{now}_{n}");
            n += 1;
        }
        let profile = SceneProfile {
            id: id.clone(),
            name: clean_name,
            active_wallpaper_id: self.active_wallpaper_id.clone(),
            per_monitor: self.per_monitor.clone(),
            fit_mode: self.settings.fit_mode,
            apply_to_all: self.settings.apply_to_all,
            muted: self.settings.muted,
            eco_mode: self.settings.eco_mode,
            theme: self.settings.theme,
            accent: self.settings.accent,
            shader_params: self.settings.shader_params.clamped(),
            clock: self.settings.clock.clone().clamped(),
        };
        self.scenes.push(profile.clone());
        self.active_scene_id = Some(id);
        profile
    }

    pub fn apply_scene(&mut self, id: &str) -> bool {
        let Some(scene) = self.scenes.iter().find(|s| s.id == id).cloned() else {
            return false;
        };
        self.active_wallpaper_id = scene
            .active_wallpaper_id
            .filter(|wid| self.find_wallpaper(wid).is_some());
        self.per_monitor = scene
            .per_monitor
            .into_iter()
            .filter(|(_, wid)| self.find_wallpaper(wid).is_some())
            .collect();
        self.settings.fit_mode = scene.fit_mode;
        self.settings.apply_to_all = scene.apply_to_all;
        self.settings.muted = scene.muted;
        self.settings.eco_mode = scene.eco_mode;
        self.settings.theme = scene.theme;
        self.settings.accent = scene.accent;
        self.settings.shader_params = scene.shader_params.clamped();
        self.settings.clock = scene.clock.clone().clamped();
        self.active_scene_id = Some(scene.id);
        true
    }

    pub fn delete_scene(&mut self, id: &str) -> bool {
        let before = self.scenes.len();
        self.scenes.retain(|s| s.id != id);
        if self.active_scene_id.as_deref() == Some(id) {
            self.active_scene_id = None;
        }
        self.scenes.len() != before
    }

    pub fn playlist_pool(&self) -> Vec<String> {
        let source_ids: Vec<&str> = if self.playlist.item_ids.is_empty() {
            self.wallpapers
                .iter()
                .filter(|w| !Self::is_item_missing(w))
                .filter(|w| self.settings.show_cosmic || !crate::vault::is_vault_path(&w.path))
                .map(|w| w.id.as_str())
                .collect()
        } else {
            self.playlist
                .item_ids
                .iter()
                .map(|s| s.as_str())
                .filter(|id| {
                    self.find_wallpaper(id)
                        .is_some_and(|w| !Self::is_item_missing(w))
                })
                .collect()
        };
        source_ids.into_iter().map(str::to_string).collect()
    }

    pub fn next_wallpaper_id(&self, seed: u64) -> Option<String> {
        let pool = self.playlist_pool();
        if pool.is_empty() {
            return None;
        }
        if pool.len() == 1 {
            return Some(pool[0].clone());
        }
        let current = self.active_wallpaper_id.as_deref();
        if self.playlist.shuffle {
            let candidates: Vec<&String> = pool
                .iter()
                .filter(|id| Some(id.as_str()) != current)
                .collect();
            let idx = (seed as usize) % candidates.len();
            return Some(candidates[idx].clone());
        }
        if let Some(cur) = current {
            if let Some(pos) = pool.iter().position(|id| id == cur) {
                return Some(pool[(pos + 1) % pool.len()].clone());
            }
        }
        Some(pool[0].clone())
    }

    pub fn day_night_target_id(&self, local_hour: u8) -> Option<String> {
        if !self.playlist.day_night_enabled {
            return None;
        }
        let day_h = self.playlist.day_start_hour % 24;
        let night_h = self.playlist.night_start_hour % 24;
        let h = local_hour % 24;
        let is_day = if day_h == night_h {
            true
        } else if day_h < night_h {
            h >= day_h && h < night_h
        } else {
            h >= day_h || h < night_h
        };
        let target = if is_day {
            self.playlist.day_wallpaper_id.as_deref()
        } else {
            self.playlist.night_wallpaper_id.as_deref()
        }?;
        self.find_wallpaper(target)
            .filter(|w| !Self::is_item_missing(w))
            .map(|w| w.id.clone())
    }

    pub fn wallpaper_for_monitor(&self, monitor_id: &str) -> Option<&WallpaperItem> {
        if self.settings.apply_to_all {
            self.active_wallpaper_id
                .as_deref()
                .and_then(|id| self.find_wallpaper(id))
        } else {
            self.per_monitor
                .get(monitor_id)
                .or(self.active_wallpaper_id.as_ref())
                .and_then(|id| self.find_wallpaper(id))
        }
    }
}

fn make_id(path: &Path, ts: u64) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in path_dedup_key(path).as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("wp_{:016x}_{}", hash, ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_path(tag: &str) -> PathBuf {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!("bloom_test_{tag}_{now}_{}", std::process::id()))
            .join("config.json")
    }

    #[test]
    fn detects_supported_extensions() {
        assert_eq!(
            WallpaperKind::from_path(Path::new("forest.PNG")),
            Some(WallpaperKind::Static)
        );
        assert_eq!(
            WallpaperKind::from_path(Path::new("loop.mp4")),
            Some(WallpaperKind::Video)
        );
        assert_eq!(
            WallpaperKind::from_path(Path::new("clip.WebM")),
            Some(WallpaperKind::Video)
        );
        assert_eq!(WallpaperKind::from_path(Path::new("notes.txt")), None);
    }

    #[test]
    fn normalizes_extended_windows_paths() {
        assert_eq!(
            normalize_windows_path(PathBuf::from(r"\\?\C:\Users\Test\bg.mp4")),
            PathBuf::from(r"C:\Users\Test\bg.mp4")
        );
        assert_eq!(
            normalize_windows_path(PathBuf::from(r"\\?\UNC\server\share\bg.png")),
            PathBuf::from(r"\\server\share\bg.png")
        );
        assert_eq!(
            normalize_windows_path(PathBuf::from(r"C:\Users\Test\bg.mp4")),
            PathBuf::from(r"C:\Users\Test\bg.mp4")
        );
    }

    #[test]
    fn deduplicates_case_and_unc_variants() {
        assert_eq!(
            dedup_key_with_mode(Path::new(r"\\?\C:\Wallpapers\Aura.MP4"), true),
            dedup_key_with_mode(Path::new(r"c:/wallpapers/aura.mp4"), true)
        );

        #[cfg(target_os = "windows")]
        {
            let mut cfg = AppConfig::default();
            let first = cfg
                .add_wallpaper(PathBuf::from(r"\\?\C:\FakeDir\Aura.MP4"), None)
                .unwrap();
            let second = cfg
                .add_wallpaper(PathBuf::from(r"c:/fakedir/aura.mp4"), None)
                .unwrap();
            assert_eq!(first.id, second.id);
            assert_eq!(cfg.wallpapers.len(), 1);
            assert_eq!(first.path, PathBuf::from(r"C:\FakeDir\Aura.MP4"));
        }
    }

    #[test]
    fn builtin_vault_wallpapers_cannot_be_removed() {
        let mut cfg = AppConfig::default();
        cfg.wallpapers.push(WallpaperItem {
            id: "cosmic_01_crimson_supernova".into(),
            name: "Crimson Supernova".into(),
            path: crate::vault::vault_uri("01_crimson_supernova"),
            kind: WallpaperKind::Video,
            thumb_path: None,
            added_at: 0,
        });
        cfg.active_wallpaper_id = Some("cosmic_01_crimson_supernova".into());
        assert!(!cfg.remove_wallpaper("cosmic_01_crimson_supernova"));
        assert_eq!(cfg.wallpapers.len(), 1);
        assert_eq!(
            cfg.active_wallpaper_id.as_deref(),
            Some("cosmic_01_crimson_supernova")
        );
    }

    #[test]
    fn add_deduplicates_and_remove_cleans_active() {
        let mut cfg = AppConfig::default();
        let a = cfg
            .add_wallpaper(PathBuf::from("C:/nonexistent/alpha.mp4"), None)
            .unwrap();
        let b = cfg
            .add_wallpaper(PathBuf::from("C:/nonexistent/alpha.mp4"), None)
            .unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(cfg.wallpapers.len(), 1);

        cfg.active_wallpaper_id = Some(a.id.clone());
        cfg.per_monitor.insert("DISPLAY1".into(), a.id.clone());
        assert!(cfg.remove_wallpaper(&a.id));
        assert!(cfg.wallpapers.is_empty());
        assert!(cfg.active_wallpaper_id.is_none());
        assert!(cfg.per_monitor.is_empty());
    }

    #[test]
    fn shader_uri_protection_and_params_clamping() {
        let p = shader_uri("aurora_silk");
        assert_eq!(shader_id_from_path(&p).as_deref(), Some("aurora_silk"));
        assert!(is_shader_path(&p));
        assert!(is_builtin_protected_path(&p));

        let mut cfg = AppConfig::default();
        cfg.wallpapers.push(WallpaperItem {
            id: "shader_aurora_silk".into(),
            name: "Aurora Silk".into(),
            path: p,
            kind: WallpaperKind::Shader,
            thumb_path: None,
            added_at: 0,
        });
        assert!(!cfg.remove_wallpaper("shader_aurora_silk"));
        assert!(!AppConfig::is_item_missing(&cfg.wallpapers[0]));

        cfg.wallpapers.push(WallpaperItem {
            id: "ripple_sample_pond".into(),
            name: "Sample Pond".into(),
            path: PathBuf::from("sample.ripple.json"),
            kind: WallpaperKind::Shader,
            thumb_path: None,
            added_at: 0,
        });
        assert!(!cfg.remove_wallpaper("ripple_sample_pond"));

        let clamped = ShaderParams {
            speed: 99.0,
            intensity: -2.0,
            hue_shift: f32::NAN,
            sync_accent: true,
        }
        .clamped();
        assert_eq!(clamped.speed, 2.5);
        assert_eq!(clamped.intensity, 0.4);
        assert_eq!(clamped.hue_shift, 0.0);
        assert!(clamped.sync_accent);

        let clock = ClockConfig {
            enabled: true,
            style: ClockStyle::Matrix,
            use_24h: false,
            show_seconds: true,
            leading_zero: false,
            blink_colon: false,
            colon_mode: ColonMode::Tick,
            smooth_sweep: false,
            backing_plate: true,
            size: 9.0,
            pos_x: -1.0,
            pos_y: 2.5,
            opacity: f32::NAN,
            glow: 4.0,
            thickness: 9.0,
            spacing: 0.1,
            slant: 5.0,
            ghost: 2.0,
            color: ClockColorMode::Accent,
            custom_color: "#F0A".to_string(),
            font_family: "  Consolas \n ".to_string(),
            font_weight: 340,
        }
        .clamped();
        assert_eq!(clock.size, 2.4);
        assert_eq!(clock.pos_x, 0.05);
        assert_eq!(clock.pos_y, 0.95);
        assert_eq!(clock.opacity, 0.92);
        assert_eq!(clock.glow, 1.0);
        assert_eq!(clock.thickness, 1.6);
        assert_eq!(clock.spacing, 0.7);
        assert_eq!(clock.slant, 0.32);
        assert_eq!(clock.ghost, 0.35);
        assert_eq!(clock.custom_color, "#ff00aa");
        assert_eq!(sanitize_hex_color("bad-value"), "#38bdf8");
        let rgb = parse_hex_rgb("#ff8000");
        assert!((rgb[0] - 1.0).abs() < 1e-4 && (rgb[1] - 0.502).abs() < 1e-2 && rgb[2] < 1e-4);
        assert_eq!(clock.font_family, "Consolas");
        assert_eq!(clock.font_weight, 300);
    }

    #[test]
    fn scenes_save_apply_delete_roundtrip() {
        let mut cfg = AppConfig::default();
        let w1 = cfg
            .add_wallpaper(PathBuf::from("C:/nonexistent/day.png"), None)
            .unwrap();
        cfg.active_wallpaper_id = Some(w1.id.clone());
        cfg.settings.theme = ThemeMode::Light;
        cfg.settings.accent = AccentMode::Rose;
        cfg.settings.eco_mode = true;
        let scene = cfg.save_scene("Focus");

        cfg.settings.theme = ThemeMode::Dark;
        cfg.settings.accent = AccentMode::Teal;
        cfg.settings.eco_mode = false;
        cfg.active_wallpaper_id = None;

        assert!(cfg.apply_scene(&scene.id));
        assert_eq!(cfg.settings.theme, ThemeMode::Light);
        assert_eq!(cfg.settings.accent, AccentMode::Rose);
        assert!(cfg.settings.eco_mode);
        assert_eq!(cfg.active_wallpaper_id.as_deref(), Some(w1.id.as_str()));

        assert!(cfg.delete_scene(&scene.id));
        assert!(cfg.scenes.is_empty());
        assert!(cfg.active_scene_id.is_none());
    }

    #[test]
    fn playlist_next_and_day_night_rotation() {
        let mut cfg = AppConfig::default();
        cfg.wallpapers.push(WallpaperItem {
            id: "shader_a".into(),
            name: "A".into(),
            path: shader_uri("aurora_silk"),
            kind: WallpaperKind::Shader,
            thumb_path: None,
            added_at: 0,
        });
        cfg.wallpapers.push(WallpaperItem {
            id: "shader_b".into(),
            name: "B".into(),
            path: shader_uri("zen_ripples"),
            kind: WallpaperKind::Shader,
            thumb_path: None,
            added_at: 0,
        });
        cfg.active_wallpaper_id = Some("shader_a".into());
        assert_eq!(cfg.next_wallpaper_id(0).as_deref(), Some("shader_b"));
        cfg.active_wallpaper_id = Some("shader_b".into());
        assert_eq!(cfg.next_wallpaper_id(0).as_deref(), Some("shader_a"));

        cfg.playlist.day_night_enabled = true;
        cfg.playlist.day_start_hour = 7;
        cfg.playlist.night_start_hour = 19;
        cfg.playlist.day_wallpaper_id = Some("shader_a".into());
        cfg.playlist.night_wallpaper_id = Some("shader_b".into());
        assert_eq!(cfg.day_night_target_id(12).as_deref(), Some("shader_a"));
        assert_eq!(cfg.day_night_target_id(22).as_deref(), Some("shader_b"));
        assert_eq!(cfg.day_night_target_id(3).as_deref(), Some("shader_b"));
    }

    #[test]
    fn per_monitor_assignment_and_fallback() {
        let mut cfg = AppConfig::default();
        let a = cfg
            .add_wallpaper(PathBuf::from("C:/nonexistent/a.png"), None)
            .unwrap();
        let b = cfg
            .add_wallpaper(PathBuf::from("C:/nonexistent/b.mp4"), None)
            .unwrap();

        cfg.active_wallpaper_id = Some(a.id.clone());
        cfg.per_monitor.insert("DISPLAY2".into(), b.id.clone());

        assert_eq!(cfg.wallpaper_for_monitor("DISPLAY2").unwrap().id, a.id);

        cfg.settings.apply_to_all = false;
        assert_eq!(cfg.wallpaper_for_monitor("DISPLAY2").unwrap().id, b.id);
        assert_eq!(cfg.wallpaper_for_monitor("DISPLAY1").unwrap().id, a.id);
    }

    #[test]
    fn migrates_v010_config_and_preserves_assignments() {
        let cfg_path = temp_config_path("v010_mig");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        // v0.1.0 JSON has no schema_version, no eco_mode, and may contain \\?\ paths
        let v010_json = r#"{
          "wallpapers": [
            {
              "id": "wp_old_1",
              "name": "Cyber",
              "path": "\\\\?\\C:\\Media\\Cyber.mp4",
              "kind": "video",
              "thumb_path": null,
              "added_at": 1700000000
            },
            {
              "id": "wp_old_dup",
              "name": "Cyber",
              "path": "C:\\Media\\Cyber.mp4",
              "kind": "video",
              "thumb_path": null,
              "added_at": 1700000001
            }
          ],
          "active_wallpaper_id": "wp_old_dup",
          "per_monitor": {
            "DISPLAY1": "wp_old_dup"
          },
          "settings": {
            "fit_mode": "fit",
            "theme": "light",
            "muted": false,
            "volume": 1.8,
            "pause_on_fullscreen": true,
            "pause_on_battery": false,
            "launch_on_startup": true,
            "start_minimized": false,
            "apply_to_all": false
          }
        }"#;
        fs::write(&cfg_path, v010_json).unwrap();

        let (cfg, report) = AppConfig::load_from_path(&cfg_path);
        assert_eq!(report.migrated_from_version, Some(1));
        assert!(report.load_warning.is_none());
        assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(cfg.wallpapers.len(), 1);
        assert_eq!(cfg.wallpapers[0].id, "wp_old_1");
        assert_eq!(cfg.wallpapers[0].path, PathBuf::from(r"C:\Media\Cyber.mp4"));
        assert_eq!(cfg.active_wallpaper_id.as_deref(), Some("wp_old_1"));
        assert_eq!(
            cfg.per_monitor.get("DISPLAY1").map(String::as_str),
            Some("wp_old_1")
        );
        assert_eq!(cfg.settings.fit_mode, FitMode::Fit);
        assert_eq!(cfg.settings.theme, ThemeMode::Light);
        assert!(!cfg.settings.muted);
        assert!((cfg.settings.volume - 1.0).abs() < f32::EPSILON);
        assert!(!cfg.settings.eco_mode);
        assert!(!cfg.settings.apply_to_all);
        assert_eq!(
            cfg.updates.auto_check,
            crate::updater::UpdateFrequency::Daily
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn migrates_v2_config_to_v3_with_update_defaults() {
        let cfg_path = temp_config_path("v2_mig");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        let v2_json = r#"{
          "schema_version": 2,
          "wallpapers": [],
          "active_wallpaper_id": null,
          "per_monitor": {},
          "settings": { "fit_mode": "stretch", "theme": "light" }
        }"#;
        fs::write(&cfg_path, v2_json).unwrap();

        let (cfg, report) = AppConfig::load_from_path(&cfg_path);
        assert_eq!(report.migrated_from_version, Some(2));
        assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(cfg.settings.fit_mode, FitMode::Stretch);
        assert_eq!(cfg.settings.theme, ThemeMode::Light);
        assert_eq!(
            cfg.updates.auto_check,
            crate::updater::UpdateFrequency::Daily
        );
        assert_eq!(
            cfg.updates.channel,
            crate::updater::manifest::UpdateChannel::Stable
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_config_creates_backup_and_surfaces_warning() {
        let cfg_path = temp_config_path("corrupt");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        fs::write(&cfg_path, "{ not valid json").unwrap();

        let (cfg, report) = AppConfig::load_from_path(&cfg_path);
        assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(report.load_warning.is_some());
        assert!(report.backup_path.as_ref().is_some_and(|p| p.exists()));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn save_to_invalid_target_returns_explicit_error() {
        let cfg = AppConfig::default();
        let bad_path = PathBuf::from("");
        assert!(cfg.save_to_path(&bad_path).is_err());

        // Attempting to write config.json where config.json is a directory must fail explicitly
        let dir_as_file = temp_config_path("dir_conflict");
        fs::create_dir_all(&dir_as_file).unwrap();
        assert!(cfg.save_to_path(&dir_as_file).is_err());
        let _ = fs::remove_dir_all(dir_as_file.parent().unwrap());
    }

    #[test]
    fn detects_missing_vs_existing_source_file() {
        let cfg_path = temp_config_path("missing");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        let existing_file = dir.join("ok.png");
        fs::write(&existing_file, b"png").unwrap();

        let mut cfg = AppConfig::default();
        let ok_item = cfg.add_wallpaper(existing_file.clone(), None).unwrap();
        let missing_item = cfg.add_wallpaper(dir.join("deleted.mp4"), None).unwrap();

        assert!(!AppConfig::is_item_missing(&ok_item));
        assert!(AppConfig::is_item_missing(&missing_item));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn relocate_wallpaper_updates_path_preserves_assignments_and_blocks_duplicates() {
        let cfg_path = temp_config_path("relocate");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        let existing = dir.join("other.png");
        fs::write(&existing, b"png").unwrap();
        let moved_target = dir.join("moved_bg.mp4");
        fs::write(&moved_target, b"mp4").unwrap();
        let unsupported = dir.join("notes.txt");
        fs::write(&unsupported, b"txt").unwrap();

        let mut cfg = AppConfig::default();
        cfg.add_wallpaper(existing.clone(), None).unwrap();
        let old_missing = cfg.add_wallpaper(dir.join("missing.mp4"), None).unwrap();
        cfg.active_wallpaper_id = Some(old_missing.id.clone());

        assert!(cfg
            .relocate_wallpaper(&old_missing.id, unsupported)
            .is_err());
        assert!(cfg.relocate_wallpaper(&old_missing.id, existing).is_err());

        let (new_path, new_kind) = cfg
            .relocate_wallpaper(&old_missing.id, moved_target)
            .expect("relocate should succeed");
        assert_eq!(new_kind, WallpaperKind::Video);
        let updated = cfg.find_wallpaper(&old_missing.id).unwrap();
        assert_eq!(updated.path, new_path);
        assert_eq!(updated.name, "moved_bg");
        assert!(!AppConfig::is_item_missing(updated));
        assert_eq!(
            cfg.active_wallpaper_id.as_deref(),
            Some(old_missing.id.as_str())
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn validate_import_path_rejects_directories_missing_and_unsupported() {
        let cfg_path = temp_config_path("import_check");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        let txt = dir.join("readme.txt");
        fs::write(&txt, b"hello").unwrap();
        let png = dir.join("wall.png");
        fs::write(&png, b"png").unwrap();

        assert!(AppConfig::validate_import_path(dir).is_err());
        assert!(AppConfig::validate_import_path(&dir.join("nope.mp4")).is_err());
        assert!(AppConfig::validate_import_path(&txt).is_err());
        assert!(AppConfig::validate_import_path(&png).is_ok());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_wallpaper_persists_across_restart_and_recovers_on_reappearance() {
        let cfg_path = temp_config_path("missing_persist");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        let drive_file = dir.join("external_drive_clip.mp4");
        let mut cfg = AppConfig::default();
        let item = cfg.add_wallpaper(drive_file.clone(), None).unwrap();
        cfg.active_wallpaper_id = Some(item.id.clone());
        cfg.save_to_path(&cfg_path).unwrap();

        // Reload simulates app restart while external drive is still disconnected
        let (reloaded, report) = AppConfig::load_from_path(&cfg_path);
        assert!(report.load_warning.is_none());
        assert_eq!(reloaded.wallpapers.len(), 1);
        assert_eq!(
            reloaded.active_wallpaper_id.as_deref(),
            Some(item.id.as_str())
        );
        assert!(AppConfig::is_item_missing(&reloaded.wallpapers[0]));

        // Simulate drive reconnection: source file reappears without losing config entry
        fs::write(&drive_file, b"mp4").unwrap();
        assert!(!AppConfig::is_item_missing(&reloaded.wallpapers[0]));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn load_strips_utf8_bom_and_defaults_new_settings_cleanly() {
        let cfg_path = temp_config_path("bom_test");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();

        let bom_json = "\u{feff}{\"schema_version\":3,\"wallpapers\":[],\"settings\":{\"theme\":\"light\",\"volume\":0.5}}";
        fs::write(&cfg_path, bom_json).unwrap();

        let (cfg, report) = AppConfig::load_from_path(&cfg_path);
        assert!(report.load_warning.is_none());
        assert_eq!(cfg.settings.theme, ThemeMode::Light);
        assert_eq!(cfg.settings.accent, AccentMode::Teal);
        assert!(cfg.settings.show_cosmic);
        assert!(!cfg.settings.onboarding_completed);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn builtin_vault_wallpapers_cannot_be_relocated() {
        let cfg_path = temp_config_path("vault_reloc_lock");
        let dir = cfg_path.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        let replacement = dir.join("other.mp4");
        fs::write(&replacement, b"mp4").unwrap();

        let mut cfg = AppConfig::default();
        cfg.wallpapers.push(WallpaperItem {
            id: "cosmic_01_test".to_string(),
            name: "Test Cosmic".to_string(),
            path: crate::vault::vault_uri("01_test"),
            kind: WallpaperKind::Video,
            thumb_path: None,
            added_at: 0,
        });
        let err = cfg
            .relocate_wallpaper("cosmic_01_test", replacement)
            .unwrap_err();
        assert!(err.contains("protected"));

        let _ = fs::remove_dir_all(dir);
    }
}
