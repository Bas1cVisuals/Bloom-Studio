use crate::config::{AppConfig, FitMode, Settings, ThemeMode, WallpaperKind};
use crate::platform::{
    generate_icon_rgba, is_safe_external_https_url, open_external_url, platform_capabilities,
    set_window_titlebar_theme, MonitorInfo, PauseReason, PlatformCapabilities,
};
use crate::updater::manifest::ManifestEval;
use crate::updater::{UiUpdateInfo, UpdateCheckFailure, UpdateFrequency};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::path::{Component, Path, PathBuf};
use tao::dpi::LogicalSize;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
#[cfg(target_os = "windows")]
use tao::platform::windows::WindowExtWindows;
use tao::window::{Icon, Window, WindowBuilder};
use wry::http::{header::CONTENT_TYPE, Response, StatusCode};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;
use wry::{DragDropEvent, WebContext, WebView, WebViewBuilder};

#[derive(Debug, Clone)]
pub enum AppEvent {
    OpenUi,
    TogglePause,
    ToggleMute,
    ToggleStartup,
    Quit,
    FrameTick,
    WatcherTick,
    FullscreenChanged,
    PlaylistTick,
    NextWallpaper,
    ToggleEco,
    TogglePlaylist,
    ApplySceneIdx(usize),
    SaveScene(String),
    ApplyScene(String),
    DeleteScene(String),
    UpdatePlaylist(crate::config::PlaylistConfig),
    UpdateShaderParams(crate::config::ShaderParams),
    SessionLocked(bool),
    PowerSuspend,
    PowerResume,
    TaskbarCreated,
    DisplayChanged,
    VolumeSaveTick,
    UiReady,
    DragOverlay(bool),
    PickFiles,
    FilesPicked(Option<Vec<PathBuf>>),
    PickSceneFolder,
    SceneFolderPicked(Option<PathBuf>),
    PickPlaylistFolder,
    PlaylistFolderPicked(Option<PathBuf>),
    ClearPlaylistFolder,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    SyncPendingScenes,
    SceneControl {
        action: String,
        value: Option<f32>,
    },
    AddFiles(Vec<PathBuf>),
    RelocateFile(String),
    FileRelocated {
        id: String,
        path: Option<PathBuf>,
    },
    RescanMissing,
    DismissError,
    ThumbReady(String, PathBuf),
    ThumbFailed(String, String),
    ApplyWallpaper {
        id: String,
        monitor_id: Option<String>,
    },
    RemoveWallpaper(String),
    StopLive,
    UpdateSettings(SettingsPatch),
    CheckUpdates {
        manual: bool,
    },
    UpdateCheckCompleted {
        manual: bool,
        result: std::result::Result<ManifestEval, UpdateCheckFailure>,
    },
    DownloadUpdate,
    CancelUpdate,
    UpdateDownloadProgress {
        version: String,
        received_bytes: u64,
        total_bytes: u64,
    },
    UpdateDownloadCompleted {
        version: String,
        staged_path: Option<PathBuf>,
        expected_sha256: String,
        expected_size: u64,
        cancelled: bool,
        error: Option<String>,
    },
    InstallUpdate,
    SkipUpdateVersion,
    SetUpdateFrequency(UpdateFrequency),
    DownloadCosmicPack(crate::vault::CosmicTier),
    CancelCosmicDownload,
    OptimizeMemory,
    CosmicDownloadProgress {
        tier: crate::vault::CosmicTier,
        received_bytes: u64,
        total_bytes: u64,
    },
    CosmicDownloadCompleted {
        tier: crate::vault::CosmicTier,
        cancelled: bool,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsPatch {
    pub fit_mode: Option<FitMode>,
    pub theme: Option<ThemeMode>,
    pub accent: Option<crate::config::AccentMode>,
    pub muted: Option<bool>,
    pub volume: Option<f32>,
    pub pause_on_fullscreen: Option<bool>,
    pub per_monitor_fullscreen: Option<bool>,
    pub pause_on_battery: Option<bool>,
    pub eco_mode: Option<bool>,
    pub launch_on_startup: Option<bool>,
    pub start_minimized: Option<bool>,
    pub apply_to_all: Option<bool>,
    pub show_cosmic: Option<bool>,
    pub onboarding_completed: Option<bool>,
    pub global_hotkeys: Option<bool>,
    pub shader_params: Option<crate::config::ShaderParams>,
    pub clock: Option<crate::config::ClockConfig>,
    pub scene_interactive: Option<bool>,
    pub shader_audio_reactive: Option<bool>,
    pub enable_html_pages: Option<bool>,
    pub duck_on_media: Option<bool>,
    pub sync_windows_accent: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum UiCommand {
    Ready,
    PickFiles,
    PickSceneFolder,
    PickPlaylistFolder,
    ClearPlaylistFolder,
    Relocate {
        id: String,
    },
    RescanMissing,
    DismissError,
    Apply {
        id: String,
        monitor_id: Option<String>,
    },
    Remove {
        id: String,
    },
    TogglePause,
    StopLive,
    NextWallpaper,
    SaveScene {
        name: String,
    },
    ApplyScene {
        id: String,
    },
    DeleteScene {
        id: String,
    },
    UpdatePlaylist {
        playlist: crate::config::PlaylistConfig,
    },
    UpdateShaderParams {
        params: crate::config::ShaderParams,
    },
    SceneControl {
        action: String,
        value: Option<f32>,
    },
    UpdateSettings {
        #[serde(flatten)]
        patch: SettingsPatch,
    },
    CheckUpdates,
    DownloadUpdate,
    CancelUpdate,
    InstallUpdate,
    SkipUpdateVersion,
    SetUpdateFrequency {
        frequency: UpdateFrequency,
    },
    DownloadCosmicPack {
        tier: crate::vault::CosmicTier,
    },
    CancelCosmicDownload,
    OptimizeMemory,
}

#[derive(Serialize)]
struct UiWallpaperItem {
    id: String,
    name: String,
    kind: WallpaperKind,
    thumb_name: Option<String>,
    missing: bool,
    builtin: bool,
    shader: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct UiResourceStats {
    pub ram_mb: f32,
    pub vram_mb: f32,
    pub resolution_label: String,
    pub engine_label: String,
    pub browser_procs: u32,
    pub pkg_has_audio: bool,
    pub pkg_tracks: usize,
    pub pkg_properties: Vec<crate::pkg_engine::PkgProperty>,
}

#[derive(Serialize)]
pub struct UiStatePayload {
    app_version: &'static str,
    platform: PlatformCapabilities,
    wallpapers: Vec<UiWallpaperItem>,
    active_wallpaper_id: Option<String>,
    per_monitor: std::collections::HashMap<String, String>,
    monitors: Vec<MonitorInfo>,
    settings: Settings,
    pause_reason: PauseReason,
    paused_monitors: Vec<String>,
    has_live: bool,
    last_error: Option<String>,
    updater: UiUpdateInfo,
    cosmic: crate::vault::UiCosmicInfo,
    scenes: Vec<crate::config::SceneProfile>,
    active_scene_id: Option<String>,
    playlist: crate::config::PlaylistConfig,
    global_hotkeys_supported: bool,
    system_fonts: Vec<String>,
    resources: UiResourceStats,
}

impl UiStatePayload {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        config: &AppConfig,
        monitors: &[MonitorInfo],
        pause_reason: PauseReason,
        paused_monitors: Vec<String>,
        has_live: bool,
        last_error: Option<String>,
        updater: UiUpdateInfo,
        cosmic: crate::vault::UiCosmicInfo,
        resources: UiResourceStats,
    ) -> Self {
        let wallpapers = config
            .wallpapers
            .iter()
            .map(|w| {
                let vault = crate::vault::is_vault_path(&w.path);
                let builtin_shader = crate::config::is_shader_path(&w.path);
                let shader = builtin_shader || w.kind == WallpaperKind::Shader;
                let builtin = vault || builtin_shader || crate::config::is_protected_wallpaper(w);
                let thumb_name = if vault {
                    crate::vault::vault_id_from_path(&w.path).map(|id| format!("{id}.jpg"))
                } else {
                    w.thumb_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .map(|s| s.to_string())
                };
                UiWallpaperItem {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    kind: w.kind,
                    thumb_name,
                    missing: AppConfig::is_item_missing(w),
                    builtin,
                    shader,
                }
            })
            .collect();

        Self {
            app_version: env!("CARGO_PKG_VERSION"),
            platform: platform_capabilities(),
            wallpapers,
            active_wallpaper_id: config.active_wallpaper_id.clone(),
            per_monitor: config.per_monitor.clone(),
            monitors: monitors.to_vec(),
            settings: config.settings.clone(),
            pause_reason,
            paused_monitors,
            has_live,
            last_error,
            updater,
            cosmic,
            scenes: config.scenes.clone(),
            active_scene_id: config.active_scene_id.clone(),
            playlist: config.playlist.clone(),
            global_hotkeys_supported: cfg!(target_os = "windows"),
            system_fonts: crate::platform::enumerate_system_fonts(),
            resources,
        }
    }
}

pub struct UiWindow {
    pub window: Window,
    webview: WebView,
    _web_context: WebContext,
}

impl UiWindow {
    pub fn create(
        target: &EventLoopWindowTarget<AppEvent>,
        proxy: EventLoopProxy<AppEvent>,
        dark_theme: bool,
    ) -> Result<Self> {
        let icon = Icon::from_rgba(generate_icon_rgba(32), 32, 32).ok();
        let window = WindowBuilder::new()
            .with_title("Bloom Live Wallpaper Studio")
            .with_window_icon(icon)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(1080.0, 720.0))
            .with_min_inner_size(LogicalSize::new(780.0, 500.0))
            .build(target)?;

        apply_titlebar_theme(&window, dark_theme);

        let mut web_context = WebContext::new(Some(AppConfig::data_dir().join("webview")));

        let ipc_proxy = proxy.clone();
        let dnd_proxy = proxy.clone();
        let drag_proxy = proxy.clone();

        let bg = if dark_theme {
            (9, 9, 11, 255)
        } else {
            (250, 250, 250, 255)
        };

        let app_url = if cfg!(any(target_os = "windows", target_os = "android")) {
            concat!("https://bloom.localhost/index.html?v=", env!("CARGO_PKG_VERSION"))
        } else {
            concat!("bloom://localhost/index.html?v=", env!("CARGO_PKG_VERSION"))
        };

        let builder = WebViewBuilder::with_web_context(&mut web_context)
            .with_background_color(bg)
            .with_devtools(cfg!(debug_assertions))
            .with_custom_protocol("bloom".to_string(), |_id, req| {
                serve_asset(req.uri().path())
            })
            .with_navigation_handler(|url| handle_navigation_request(&url))
            .with_new_window_req_handler(|url| handle_new_window_request(&url))
            .with_ipc_handler(move |req| {
                let origin = req.uri().to_string();
                if !is_allowed_ipc_origin(&origin) {
                    return;
                }
                if let Ok(cmd) = serde_json::from_str::<UiCommand>(req.body()) {
                    match cmd {
                        UiCommand::Ready => {
                            let _ = ipc_proxy.send_event(AppEvent::UiReady);
                        }
                        UiCommand::PickFiles => {
                            let _ = ipc_proxy.send_event(AppEvent::PickFiles);
                        }
                        UiCommand::PickSceneFolder => {
                            let _ = ipc_proxy.send_event(AppEvent::PickSceneFolder);
                        }
                        UiCommand::PickPlaylistFolder => {
                            let _ = ipc_proxy.send_event(AppEvent::PickPlaylistFolder);
                        }
                        UiCommand::ClearPlaylistFolder => {
                            let _ = ipc_proxy.send_event(AppEvent::ClearPlaylistFolder);
                        }
                        UiCommand::Relocate { id } => {
                            let _ = ipc_proxy.send_event(AppEvent::RelocateFile(id));
                        }
                        UiCommand::RescanMissing => {
                            let _ = ipc_proxy.send_event(AppEvent::RescanMissing);
                        }
                        UiCommand::DismissError => {
                            let _ = ipc_proxy.send_event(AppEvent::DismissError);
                        }
                        UiCommand::Apply { id, monitor_id } => {
                            let _ =
                                ipc_proxy.send_event(AppEvent::ApplyWallpaper { id, monitor_id });
                        }
                        UiCommand::Remove { id } => {
                            let _ = ipc_proxy.send_event(AppEvent::RemoveWallpaper(id));
                        }
                        UiCommand::TogglePause => {
                            let _ = ipc_proxy.send_event(AppEvent::TogglePause);
                        }
                        UiCommand::StopLive => {
                            let _ = ipc_proxy.send_event(AppEvent::StopLive);
                        }
                        UiCommand::NextWallpaper => {
                            let _ = ipc_proxy.send_event(AppEvent::NextWallpaper);
                        }
                        UiCommand::SaveScene { name } => {
                            let _ = ipc_proxy.send_event(AppEvent::SaveScene(name));
                        }
                        UiCommand::ApplyScene { id } => {
                            let _ = ipc_proxy.send_event(AppEvent::ApplyScene(id));
                        }
                        UiCommand::DeleteScene { id } => {
                            let _ = ipc_proxy.send_event(AppEvent::DeleteScene(id));
                        }
                        UiCommand::UpdatePlaylist { playlist } => {
                            let _ = ipc_proxy.send_event(AppEvent::UpdatePlaylist(playlist));
                        }
                        UiCommand::UpdateShaderParams { params } => {
                            let _ = ipc_proxy.send_event(AppEvent::UpdateShaderParams(params));
                        }
                        UiCommand::SceneControl { action, value } => {
                            let _ =
                                ipc_proxy.send_event(AppEvent::SceneControl { action, value });
                        }
                        UiCommand::UpdateSettings { patch } => {
                            let _ = ipc_proxy.send_event(AppEvent::UpdateSettings(patch));
                        }
                        UiCommand::CheckUpdates => {
                            let _ = ipc_proxy.send_event(AppEvent::CheckUpdates { manual: true });
                        }
                        UiCommand::DownloadUpdate => {
                            let _ = ipc_proxy.send_event(AppEvent::DownloadUpdate);
                        }
                        UiCommand::CancelUpdate => {
                            let _ = ipc_proxy.send_event(AppEvent::CancelUpdate);
                        }
                        UiCommand::InstallUpdate => {
                            let _ = ipc_proxy.send_event(AppEvent::InstallUpdate);
                        }
                        UiCommand::SkipUpdateVersion => {
                            let _ = ipc_proxy.send_event(AppEvent::SkipUpdateVersion);
                        }
                        UiCommand::SetUpdateFrequency { frequency } => {
                            let _ = ipc_proxy.send_event(AppEvent::SetUpdateFrequency(frequency));
                        }
                        UiCommand::DownloadCosmicPack { tier } => {
                            let _ = ipc_proxy.send_event(AppEvent::DownloadCosmicPack(tier));
                        }
                        UiCommand::CancelCosmicDownload => {
                            let _ = ipc_proxy.send_event(AppEvent::CancelCosmicDownload);
                        }
                        UiCommand::OptimizeMemory => {
                            let _ = ipc_proxy.send_event(AppEvent::OptimizeMemory);
                        }
                    }
                }
            })
            .with_drag_drop_handler(move |ev| {
                match ev {
                    DragDropEvent::Enter { .. } => {
                        let _ = drag_proxy.send_event(AppEvent::DragOverlay(true));
                    }
                    DragDropEvent::Drop { paths, .. } => {
                        let _ = drag_proxy.send_event(AppEvent::DragOverlay(false));
                        let _ = dnd_proxy.send_event(AppEvent::AddFiles(paths));
                    }
                    DragDropEvent::Leave => {
                        let _ = drag_proxy.send_event(AppEvent::DragOverlay(false));
                    }
                    DragDropEvent::Over { .. } => {}
                    _ => {
                        let _ = drag_proxy.send_event(AppEvent::DragOverlay(false));
                    }
                }
                true
            })
            .with_url(app_url);

        #[cfg(target_os = "windows")]
        let builder = builder
            .with_https_scheme(true)
            .with_browser_accelerator_keys(false);

        let webview = builder.build(&window)?;

        Ok(Self {
            window,
            webview,
            _web_context: web_context,
        })
    }

    pub fn push_state(&self, payload: &UiStatePayload) {
        if let Ok(json) = serde_json::to_string(payload) {
            // Escape JS line separators U+2028 / U+2029 so evaluate_script never throws SyntaxError.
            let safe_json = json
                .replace('\u{2028}', "\\u2028")
                .replace('\u{2029}', "\\u2029");
            let script = format!(
                "window.__BLOOM_SYNC__ && window.__BLOOM_SYNC__({});",
                safe_json
            );
            let _ = self.webview.evaluate_script(&script);
        }
    }

    pub fn push_stats(&self, stats: &UiResourceStats) {
        if let Ok(json) = serde_json::to_string(stats) {
            let script = format!(
                "window.__BLOOM_STATS__ && window.__BLOOM_STATS__({});",
                json
            );
            let _ = self.webview.evaluate_script(&script);
        }
    }

    pub fn set_drag_overlay(&self, active: bool) {
        let script = format!(
            "window.__BLOOM_DRAG__ && window.__BLOOM_DRAG__({});",
            active
        );
        let _ = self.webview.evaluate_script(&script);
    }

    pub fn focus(&self) {
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    pub fn set_theme(&self, dark: bool) {
        apply_titlebar_theme(&self.window, dark);
    }
}

fn apply_titlebar_theme(window: &Window, dark: bool) {
    #[cfg(target_os = "windows")]
    set_window_titlebar_theme(window.hwnd(), dark);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, dark);
        set_window_titlebar_theme(0, dark);
    }
}

pub fn is_allowed_app_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => authority.eq_ignore_ascii_case("bloom.localhost"),
        "bloom" => authority.eq_ignore_ascii_case("localhost"),
        _ => false,
    }
}

pub fn is_allowed_ipc_origin(origin_or_url: &str) -> bool {
    is_allowed_app_url(origin_or_url)
}

fn handle_navigation_request(url: &str) -> bool {
    if is_allowed_app_url(url) {
        return true;
    }
    if is_safe_external_https_url(url) {
        open_external_url(url);
    }
    false
}

fn handle_new_window_request(url: &str) -> bool {
    if is_safe_external_https_url(url) {
        open_external_url(url);
    }
    false
}

pub fn is_safe_thumb_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('.')
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return false;
    }
    let p = Path::new(name);
    let mut comps = p.components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    ) && (name.ends_with(".jpg") || name.ends_with(".jpeg") || name.ends_with(".png"))
}

fn serve_asset(raw_path: &str) -> Response<Cow<'static, [u8]>> {
    let path = raw_path.split(['?', '#']).next().unwrap_or(raw_path);
    match path {
        "/" | "/index.html" => Response::builder()
            .header(CONTENT_TYPE, "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .body(Cow::Borrowed(include_bytes!("ui/index.html") as &[u8]))
            .unwrap(),
        "/styles.css" => Response::builder()
            .header(CONTENT_TYPE, "text/css; charset=utf-8")
            .header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .body(Cow::Borrowed(include_bytes!("ui/styles.css") as &[u8]))
            .unwrap(),
        "/app.js" => Response::builder()
            .header(CONTENT_TYPE, "application/javascript; charset=utf-8")
            .header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .body(Cow::Borrowed(include_bytes!("ui/app.js") as &[u8]))
            .unwrap(),
        "/logo.png" => Response::builder()
            .header(CONTENT_TYPE, "image/png")
            .header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .body(Cow::Borrowed(include_bytes!("ui/logo.png") as &[u8]))
            .unwrap(),
        _ if path.starts_with("/vault-thumb/") => {
            let name = path.trim_start_matches("/vault-thumb/");
            if is_safe_thumb_name(name) && name.ends_with(".jpg") {
                let id = name.trim_end_matches(".jpg");
                if let Some(bytes) =
                    crate::vault::Vault::open_default().and_then(|v| v.read_thumb(id))
                {
                    return Response::builder()
                        .header(CONTENT_TYPE, "image/jpeg")
                        .header("Cache-Control", "private, max-age=3600")
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Cow::Owned(bytes))
                        .unwrap();
                }
            }
            Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(CONTENT_TYPE, "text/plain")
                .header("X-Content-Type-Options", "nosniff")
                .body(Cow::Borrowed(b"Not found" as &[u8]))
                .unwrap()
        }
        _ if path.starts_with("/thumb/") => {
            let name = path.trim_start_matches("/thumb/");
            if is_safe_thumb_name(name) {
                let full = AppConfig::thumbs_dir().join(name);
                if let Ok(bytes) = fs::read(&full) {
                    let mime = if name.ends_with(".jpg") || name.ends_with(".jpeg") {
                        "image/jpeg"
                    } else {
                        "image/png"
                    };
                    return Response::builder()
                        .header(CONTENT_TYPE, mime)
                        .header("Cache-Control", "private, max-age=3600")
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Cow::Owned(bytes))
                        .unwrap();
                }
            }
            Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header("X-Content-Type-Options", "nosniff")
                .body(Cow::Borrowed(b"Not found" as &[u8]))
                .unwrap()
        }
        _ => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header("X-Content-Type-Options", "nosniff")
            .body(Cow::Borrowed(b"Not found" as &[u8]))
            .unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn ui_payload_reports_missing_files_accurately() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("bloom_ui_test_{now}"));
        fs::create_dir_all(&dir).unwrap();

        let existing = dir.join("present.png");
        fs::write(&existing, b"ok").unwrap();
        let missing = dir.join("gone.mp4");

        let mut cfg = AppConfig::default();
        cfg.add_wallpaper(existing, None).unwrap();
        cfg.add_wallpaper(missing, None).unwrap();

        let updater = UiUpdateInfo {
            install_mode: crate::updater::install::InstallMode::WindowsPortable,
            install_mode_label: crate::updater::install::InstallMode::WindowsPortable.label(),
            config: cfg.updates.clone(),
            state: crate::updater::UpdateState::Idle,
        };
        let payload = UiStatePayload::build(
            &cfg,
            &[],
            PauseReason::None,
            Vec::new(),
            false,
            None,
            updater,
            crate::vault::UiCosmicInfo {
                installed_tier: None,
                cached_tiers: Vec::new(),
                state: crate::vault::CosmicPackState::Idle,
            },
            UiResourceStats::default(),
        );
        let json = serde_json::to_value(&payload).unwrap();
        let arr = json["wallpapers"].as_array().unwrap();
        assert_eq!(arr.len(), 2);

        let present_entry = arr.iter().find(|v| v["name"] == "present").unwrap();
        let missing_entry = arr.iter().find(|v| v["name"] == "gone").unwrap();
        assert_eq!(present_entry["missing"], false);
        assert_eq!(missing_entry["missing"], true);
        assert_eq!(json["app_version"], env!("CARGO_PKG_VERSION"));
        assert!(json["platform"]["os"].is_string());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn navigation_and_ipc_origin_validation_blocks_untrusted_origins() {
        assert!(is_allowed_app_url("https://bloom.localhost/index.html"));
        assert!(is_allowed_app_url("bloom://localhost/index.html"));

        assert!(!is_allowed_app_url("http://bloom.localhost/index.html"));
        assert!(!is_allowed_app_url(
            "https://bloom.localhost.evil.com/index.html"
        ));
        assert!(!is_allowed_app_url("https://user@bloom.localhost/"));
        assert!(!is_allowed_app_url("https://bloom.localhost:8080/"));
        assert!(!is_allowed_app_url("bloom://evil.com/index.html"));
        assert!(!is_allowed_app_url("https://example.com"));
        assert!(!is_allowed_app_url("file:///C:/Windows/win.ini"));
        assert!(!is_allowed_app_url("javascript:alert(1)"));
        assert!(!is_allowed_app_url("data:text/html,hi"));

        assert!(!handle_navigation_request("file:///etc/passwd"));
        assert!(!handle_navigation_request("javascript:alert(1)"));
        assert!(!handle_new_window_request("https://bloom.localhost/"));
    }

    #[test]
    fn thumb_protocol_rejects_traversal_and_non_image_names() {
        assert!(is_safe_thumb_name("thumb_1234abcd.jpg"));
        assert!(is_safe_thumb_name("preview.png"));
        assert!(!is_safe_thumb_name(""));
        assert!(!is_safe_thumb_name(".hidden.jpg"));
        assert!(!is_safe_thumb_name("..jpg"));
        assert!(!is_safe_thumb_name("../secret.jpg"));
        assert!(!is_safe_thumb_name("%2e%2e%2fsecret.jpg"));
        assert!(!is_safe_thumb_name("thumb.jpg:ads"));
        assert!(!is_safe_thumb_name("sub/thumb.jpg"));
        assert!(!is_safe_thumb_name("sub\\thumb.jpg"));
        assert!(!is_safe_thumb_name("thumb.exe"));

        let res = serve_asset("/thumb/../config.json");
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let ads = serve_asset("/thumb/thumb.jpg:secret");
        assert_eq!(ads.status(), StatusCode::NOT_FOUND);
        let asset = serve_asset("/index.html");
        assert_eq!(asset.status(), StatusCode::OK);
        assert_eq!(
            asset.headers().get("X-Content-Type-Options").unwrap(),
            "nosniff"
        );
    }

    #[test]
    fn ui_bundle_enforces_csp_clean_selectors_and_dynamic_os_labels() {
        let html = include_str!("ui/index.html");
        let js = include_str!("ui/app.js");

        assert!(html.contains("Content-Security-Policy"));
        assert!(html.contains("class=\"seg-btn fit-opt\""));
        assert!(!html.contains("Aura Paper v0.1"));
        assert!(!html.contains("Motion &amp; Stillness for Windows"));

        // Selector conflict guard: JS must target .fit-opt and .theme-opt independently, never .seg-btn
        assert!(!js.contains("\".seg-btn\""));
        assert!(js.contains("\".fit-opt\""));
        assert!(js.contains("\".theme-opt\""));
        // Avoid unsafe dynamic CSS url() string injection or innerHTML clears
        assert!(!js.contains("backgroundImage"));
        assert!(!js.contains("innerHTML"));
    }
}
