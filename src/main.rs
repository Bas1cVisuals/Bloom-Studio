#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod pkg_engine;
mod pkg_shader;
mod platform;
mod scene_server;
mod ui;
mod updater;
mod vault;

#[cfg(target_os = "windows")]
use crate::config::shader_uri;
use crate::config::{
    is_protected_wallpaper, normalize_windows_path, shader_id_from_path, AppConfig, FitMode,
    ShaderParams, ThemeMode, WallpaperItem, WallpaperKind,
};
use crate::platform::{
    enumerate_monitors, find_wallpaper_host, fullscreen_state, generate_thumbnail, init_platform,
    init_worker_thread, is_on_battery, is_startup_enabled, local_hour, platform_capabilities,
    set_startup_enabled, set_static_wallpaper, shutdown_worker_thread, trim_memory, DesktopHost,
    MonitorInfo, PauseReason, PlatformEvent, TickOutcome, TrayHost, TraySceneItem,
    TrayStateSnapshot, VideoWallpaperPlayer,
};
use crate::ui::{AppEvent, SettingsPatch, UiStatePayload, UiWindow};
use crate::updater::install::{
    cleanup_stale_update_artifacts, detect_install_mode, prepare_and_launch_verified_update,
    run_update_helper_cli_if_requested, InstallActionOutcome, InstallMode,
};
use crate::updater::manifest::ManifestEval;
use crate::updater::{
    filename_from_url, now_epoch_secs, should_auto_check, spawn_update_check_worker,
    spawn_update_download_worker, ActiveOffer, StagedUpdate, UiUpdateInfo, UpdateCheckFailure,
    UpdateState,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};

const MAX_RECOVERY_ATTEMPTS: u32 = 3;
const RECOVERY_WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct VolumeDebounce {
    dirty: bool,
    last_saved_at: Option<Instant>,
}

impl VolumeDebounce {
    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn mark_saved(&mut self, now: Instant) {
        self.dirty = false;
        self.last_saved_at = Some(now);
    }

    #[cfg(any(not(target_os = "windows"), test))]
    fn should_flush_immediately(&self, now: Instant, min_interval: Duration) -> bool {
        self.dirty
            && self
                .last_saved_at
                .map(|prev| now.duration_since(prev) >= min_interval)
                .unwrap_or(false)
    }
}

#[derive(Debug, Default)]
struct RecoveryTracker {
    attempts_in_window: u32,
    window_started_at: Option<Instant>,
    exhausted: bool,
}

impl RecoveryTracker {
    fn record_attempt(&mut self, now: Instant) -> bool {
        if let Some(started) = self.window_started_at {
            if now.duration_since(started) > RECOVERY_WINDOW {
                self.attempts_in_window = 0;
                self.window_started_at = Some(now);
                self.exhausted = false;
            }
        } else {
            self.window_started_at = Some(now);
        }

        if self.attempts_in_window >= MAX_RECOVERY_ATTEMPTS {
            self.exhausted = true;
            return false;
        }
        self.attempts_in_window += 1;
        true
    }

    fn reset(&mut self) {
        self.attempts_in_window = 0;
        self.window_started_at = None;
        self.exhausted = false;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TimerSchedule {
    frame_active: bool,
    frame_interval_ms: u32,
    watcher_active: bool,
}

fn compute_timer_schedule(
    paused: bool,
    playable_live_count: usize,
    pause_on_fullscreen: bool,
    pause_on_battery: bool,
    eco_mode: bool,
) -> TimerSchedule {
    let has_playable = playable_live_count > 0;
    TimerSchedule {
        frame_active: !paused && has_playable,
        frame_interval_ms: if eco_mode { 33 } else { 16 },
        watcher_active: has_playable && (pause_on_fullscreen || pause_on_battery),
    }
}

#[derive(Debug, Clone)]
struct PlayerSnapshot {
    bounds: (i32, i32, i32, i32),
    path: PathBuf,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ReconcilePlan {
    remove_ids: Vec<String>,
    keep_ids: Vec<String>,
    create_targets: Vec<(String, PathBuf)>,
    static_targets: Vec<(Option<String>, PathBuf)>,
}

fn compute_reconcile_plan(
    existing: &HashMap<String, PlayerSnapshot>,
    desired: &[(MonitorInfo, Option<WallpaperItem>)],
    apply_to_all: bool,
    force_recreate_all: bool,
) -> ReconcilePlan {
    let mut plan = ReconcilePlan::default();
    let mut seen_desired_videos: HashSet<String> = HashSet::new();
    let mut applied_global_static = false;

    for (mon, item_opt) in desired {
        if let Some(item) = item_opt {
            if AppConfig::is_item_missing(item) {
                continue;
            }
            match item.kind {
                WallpaperKind::Static => {
                    if apply_to_all {
                        if !applied_global_static {
                            plan.static_targets.push((None, item.path.clone()));
                            applied_global_static = true;
                        }
                    } else {
                        plan.static_targets
                            .push((Some(mon.id.clone()), item.path.clone()));
                    }
                }
                WallpaperKind::Video
                | WallpaperKind::Shader
                | WallpaperKind::Package
                | WallpaperKind::Scene => {
                    seen_desired_videos.insert(mon.id.clone());
                    let bounds = (mon.left, mon.top, mon.width, mon.height);
                    let target_path = normalize_windows_path(item.path.clone());
                    let unchanged = !force_recreate_all
                        && existing.get(&mon.id).is_some_and(|snap| {
                            snap.bounds == bounds
                                && normalize_windows_path(snap.path.clone()) == target_path
                        });

                    if unchanged {
                        plan.keep_ids.push(mon.id.clone());
                    } else {
                        if existing.contains_key(&mon.id) {
                            plan.remove_ids.push(mon.id.clone());
                        }
                        plan.create_targets.push((mon.id.clone(), target_path));
                    }
                }
            }
        }
    }

    for existing_id in existing.keys() {
        if !seen_desired_videos.contains(existing_id) && !plan.remove_ids.contains(existing_id) {
            plan.remove_ids.push(existing_id.clone());
        }
    }

    plan
}

fn is_clock_only_patch(patch: &SettingsPatch) -> bool {
    patch.clock.is_some()
        && patch.fit_mode.is_none()
        && patch.theme.is_none()
        && patch.accent.is_none()
        && patch.muted.is_none()
        && patch.volume.is_none()
        && patch.pause_on_fullscreen.is_none()
        && patch.per_monitor_fullscreen.is_none()
        && patch.pause_on_battery.is_none()
        && patch.eco_mode.is_none()
        && patch.launch_on_startup.is_none()
        && patch.start_minimized.is_none()
        && patch.apply_to_all.is_none()
        && patch.show_cosmic.is_none()
        && patch.onboarding_completed.is_none()
        && patch.global_hotkeys.is_none()
        && patch.shader_params.is_none()
        && patch.scene_interactive.is_none()
        && patch.shader_audio_reactive.is_none()
        && patch.enable_html_pages.is_none()
        && patch.duck_on_media.is_none()
        && patch.sync_windows_accent.is_none()
}

fn is_volume_only_patch(patch: &SettingsPatch) -> bool {
    patch.volume.is_some()
        && patch.fit_mode.is_none()
        && patch.theme.is_none()
        && patch.accent.is_none()
        && patch.muted.is_none()
        && patch.pause_on_fullscreen.is_none()
        && patch.per_monitor_fullscreen.is_none()
        && patch.pause_on_battery.is_none()
        && patch.eco_mode.is_none()
        && patch.launch_on_startup.is_none()
        && patch.start_minimized.is_none()
        && patch.apply_to_all.is_none()
        && patch.show_cosmic.is_none()
        && patch.onboarding_completed.is_none()
        && patch.global_hotkeys.is_none()
        && patch.shader_params.is_none()
        && patch.clock.is_none()
        && patch.scene_interactive.is_none()
        && patch.shader_audio_reactive.is_none()
        && patch.enable_html_pages.is_none()
        && patch.duck_on_media.is_none()
        && patch.sync_windows_accent.is_none()
}

fn should_start_minimized(
    start_minimized_arg: bool,
    start_minimized_setting: bool,
    has_configured_wallpaper: bool,
    supports_tray: bool,
    onboarding_completed: bool,
) -> bool {
    supports_tray
        && onboarding_completed
        && has_configured_wallpaper
        && (start_minimized_arg || start_minimized_setting)
}

enum ActivePlayer {
    Video(VideoWallpaperPlayer),
    #[cfg(target_os = "windows")]
    Shader(Box<crate::platform::ShaderWallpaperPlayer>),
    #[cfg(target_os = "windows")]
    Ripple(Box<crate::platform::RippleWallpaperPlayer>),
    #[cfg(target_os = "windows")]
    Package(Box<crate::platform::PkgWallpaperPlayer>),
    #[cfg(target_os = "windows")]
    Scene(Box<crate::platform::SceneWallpaperPlayer>),
}

impl ActivePlayer {
    fn monitor_bounds(&self) -> (i32, i32, i32, i32) {
        match self {
            Self::Video(v) => v.monitor_bounds(),
            #[cfg(target_os = "windows")]
            Self::Shader(s) => s.monitor_bounds(),
            #[cfg(target_os = "windows")]
            Self::Ripple(r) => r.monitor_bounds(),
            #[cfg(target_os = "windows")]
            Self::Package(pk) => pk.monitor_bounds(),
            #[cfg(target_os = "windows")]
            Self::Scene(sc) => sc.monitor_bounds(),
        }
    }

    fn source_path(&self) -> PathBuf {
        match self {
            Self::Video(v) => v.source_path().to_path_buf(),
            #[cfg(target_os = "windows")]
            Self::Shader(s) => s.source_path(),
            #[cfg(target_os = "windows")]
            Self::Ripple(r) => r.source_path(),
            #[cfg(target_os = "windows")]
            Self::Package(pk) => pk.source_path(),
            #[cfg(target_os = "windows")]
            Self::Scene(sc) => sc.source_path(),
        }
    }

    fn is_errored(&self) -> bool {
        match self {
            Self::Video(v) => v.is_errored(),
            #[cfg(target_os = "windows")]
            Self::Shader(_) | Self::Ripple(_) | Self::Package(_) | Self::Scene(_) => false,
        }
    }

    fn is_shared(&self) -> bool {
        match self {
            Self::Video(v) => {
                #[cfg(target_os = "windows")]
                {
                    v.is_shared()
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = v;
                    false
                }
            }
            #[cfg(target_os = "windows")]
            Self::Shader(_) | Self::Ripple(_) | Self::Package(_) | Self::Scene(_) => false,
        }
    }

    #[cfg(target_os = "windows")]
    fn matches_source(&self, path: &std::path::Path) -> bool {
        match self {
            Self::Video(v) => v.matches_source(path),
            Self::Shader(_) | Self::Ripple(_) | Self::Package(_) | Self::Scene(_) => false,
        }
    }

    #[cfg(target_os = "windows")]
    fn as_video(&self) -> Option<&VideoWallpaperPlayer> {
        match self {
            Self::Video(v) => Some(v),
            Self::Shader(_) | Self::Ripple(_) | Self::Package(_) | Self::Scene(_) => None,
        }
    }

    #[cfg(target_os = "windows")]
    fn is_scene_window(&self, id: tao::window::WindowId) -> bool {
        match self {
            Self::Scene(sc) => sc.window_id() == id,
            _ => false,
        }
    }

    fn set_fit_mode(&mut self, fit_mode: FitMode) {
        match self {
            Self::Video(v) => v.set_fit_mode(fit_mode),
            #[cfg(target_os = "windows")]
            Self::Shader(_) => {}
            #[cfg(target_os = "windows")]
            Self::Ripple(r) => r.set_fit_mode(fit_mode),
            #[cfg(target_os = "windows")]
            Self::Package(pk) => pk.set_fit_mode(fit_mode),
            #[cfg(target_os = "windows")]
            Self::Scene(sc) => sc.set_fit_mode(fit_mode),
        }
    }

    fn set_audio(&mut self, muted: bool, volume: f32) {
        match self {
            Self::Video(v) => v.set_audio(muted, volume),
            #[cfg(target_os = "windows")]
            Self::Shader(_) | Self::Ripple(_) => {}
            #[cfg(target_os = "windows")]
            Self::Package(pk) => pk.set_audio(muted, volume),
            #[cfg(target_os = "windows")]
            Self::Scene(sc) => sc.set_audio(muted, volume),
        }
    }

    fn set_scene_interactive(&mut self, interactive: bool) {
        #[cfg(target_os = "windows")]
        match self {
            Self::Scene(sc) => sc.set_interactive(interactive),
            Self::Package(pk) => pk.set_interactive(interactive),
            Self::Ripple(r) => r.set_interactive(interactive),
            Self::Shader(s) => s.set_interactive(interactive),
            Self::Video(_) => {}
        }
        #[cfg(not(target_os = "windows"))]
        let _ = interactive;
    }

    fn set_audio_reactive(&mut self, enabled: bool) {
        #[cfg(target_os = "windows")]
        match self {
            Self::Shader(s) => s.set_audio_reactive(enabled),
            Self::Ripple(r) => r.set_audio_reactive(enabled),
            Self::Package(pk) => pk.set_audio_reactive(enabled),
            Self::Scene(sc) => sc.set_audio_reactive(enabled),
            Self::Video(_) => {}
        }
        #[cfg(not(target_os = "windows"))]
        let _ = enabled;
    }

    fn run_scene_control(&mut self, action: &str, value: Option<f32>) {
        #[cfg(target_os = "windows")]
        match self {
            Self::Scene(sc) => sc.run_control(action, value),
            Self::Package(pk) if action == "cycle_track" => {
                let _ = pk.cycle_track();
            }
            _ => {}
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (action, value);
    }

    fn set_shader_params(
        &mut self,
        params: ShaderParams,
        accent: crate::config::AccentMode,
        clock: &crate::config::ClockConfig,
    ) {
        #[cfg(target_os = "windows")]
        match self {
            Self::Shader(s) => s.set_params(params, accent, clock),
            Self::Ripple(r) => r.set_params(params),
            _ => {}
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (params, accent, clock);
    }

    fn set_paused(&mut self, paused: bool) {
        match self {
            Self::Video(v) => v.set_paused(paused),
            #[cfg(target_os = "windows")]
            Self::Shader(s) => s.set_paused(paused),
            #[cfg(target_os = "windows")]
            Self::Ripple(r) => r.set_paused(paused),
            #[cfg(target_os = "windows")]
            Self::Package(pk) => pk.set_paused(paused),
            #[cfg(target_os = "windows")]
            Self::Scene(sc) => sc.set_paused(paused),
        }
    }

    fn tick_frame(&mut self) -> TickOutcome {
        match self {
            Self::Video(v) => v.tick_frame(),
            #[cfg(target_os = "windows")]
            Self::Shader(s) => s.tick_frame(),
            #[cfg(target_os = "windows")]
            Self::Ripple(r) => r.tick_frame(),
            #[cfg(target_os = "windows")]
            Self::Package(pk) => pk.tick_frame(),
            #[cfg(target_os = "windows")]
            Self::Scene(sc) => sc.tick_frame(),
        }
    }
}

struct EngineState {
    config: AppConfig,
    monitors: Vec<MonitorInfo>,
    host: Option<DesktopHost>,
    players: HashMap<String, ActivePlayer>,
    #[cfg(target_os = "windows")]
    clock_overlays: HashMap<String, crate::platform::ClockOverlayPlayer>,
    #[cfg(target_os = "windows")]
    last_player_tick: HashMap<String, Instant>,
    #[cfg(target_os = "windows")]
    last_clock_tick: Instant,
    #[cfg(target_os = "windows")]
    monitor_hz_cache: HashMap<String, u32>,
    logged_first_frame: HashSet<String>,
    last_stats_push: Instant,
    duck_gain: f32,
    other_media_playing: bool,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    last_duck_poll: Instant,
    manual_paused: bool,
    fullscreen_paused: bool,
    paused_fullscreen_monitors: HashSet<String>,
    battery_paused: bool,
    session_locked: bool,
    system_suspended: bool,
    last_resume_at: Option<Instant>,
    last_playlist_rotate_at: Instant,
    last_day_night_id: Option<String>,
    last_error: Option<String>,
    volume_debounce: VolumeDebounce,
    recovery_tracker: RecoveryTracker,
    file_dialog_open: bool,
    install_mode: InstallMode,
    update_state: UpdateState,
    active_offer: Option<ActiveOffer>,
    staged_update: Option<StagedUpdate>,
    update_cancel: Arc<AtomicBool>,
    cosmic_state: crate::vault::CosmicPackState,
    cosmic_cancel: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    pending_scenes: Vec<(String, PathBuf)>,
    #[cfg(target_os = "windows")]
    event_proxy: Option<EventLoopProxy<AppEvent>>,
}

fn log_line(msg: &str) {
    let dir = AppConfig::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("bloom.log");
    // Cap log file at ~128 KB to avoid unbounded growth
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 128 * 1024 {
            let _ = std::fs::remove_file(&path);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let _ = writeln!(f, "{}", msg);
    }
}

fn format_media_error_message(code: u32) -> &'static str {
    match code {
        1 => "Video playback was aborted while loading.",
        2 => "Could not read the video stream from disk.",
        3 => "Could not decode this video. Try re-encoding as MP4 (H.264).",
        4 => "Unsupported or corrupted video format. Try MP4, WebM, MKV, or MOV.",
        _ => "Live video playback encountered an error. Check bloom.log for details.",
    }
}

fn summarize_skipped_imports(skipped: &[(String, String)]) -> String {
    if skipped.len() == 1 {
        return skipped[0].1.clone();
    }
    format!(
        "Skipped {} unsupported or unreadable files (including \"{}\"). Supported: MP4, WebM, MKV, MOV, WMV, AVI, M4V, PNG, JPG, WebP, BMP.",
        skipped.len(),
        skipped[0].0
    )
}

impl EngineState {
    fn new() -> Self {
        let (mut config, report) = AppConfig::load();
        config.settings.launch_on_startup = is_startup_enabled();
        let mut initial_error = None;

        if let Some(warn) = report.load_warning {
            log_line(&warn);
            initial_error = Some(warn);
        }

        if let Some(prev_ver) = report.migrated_from_version {
            log_line(&format!(
                "Migrated config schema from v{} to v{}",
                prev_ver, config.schema_version
            ));
            if let Err(e) = config.save() {
                let msg = format!("Failed to save migrated config: {e:#}");
                log_line(&msg);
                initial_error = Some(msg);
            }
        }

        let monitors = enumerate_monitors();
        let host = find_wallpaper_host();
        let install_mode = detect_install_mode();
        let update_state = UpdateState::Idle;
        Self {
            config,
            monitors,
            host,
            players: HashMap::new(),
            #[cfg(target_os = "windows")]
            clock_overlays: HashMap::new(),
            #[cfg(target_os = "windows")]
            last_player_tick: HashMap::new(),
            #[cfg(target_os = "windows")]
            last_clock_tick: Instant::now(),
            #[cfg(target_os = "windows")]
            monitor_hz_cache: HashMap::new(),
            logged_first_frame: HashSet::new(),
            last_stats_push: Instant::now(),
            duck_gain: 1.0,
            other_media_playing: false,
            last_duck_poll: Instant::now(),
            manual_paused: false,
            fullscreen_paused: false,
            paused_fullscreen_monitors: HashSet::new(),
            battery_paused: false,
            session_locked: false,
            system_suspended: false,
            last_resume_at: None,
            last_playlist_rotate_at: Instant::now(),
            last_day_night_id: None,
            last_error: initial_error,
            volume_debounce: VolumeDebounce::default(),
            recovery_tracker: RecoveryTracker::default(),
            file_dialog_open: false,
            install_mode,
            update_state,
            active_offer: None,
            staged_update: None,
            update_cancel: Arc::new(AtomicBool::new(false)),
            cosmic_state: crate::vault::CosmicPackState::Idle,
            cosmic_cancel: Arc::new(AtomicBool::new(false)),
            #[cfg(target_os = "windows")]
            pending_scenes: Vec::new(),
            #[cfg(target_os = "windows")]
            event_proxy: None,
        }
    }

    fn persist_config(&mut self) {
        match self.config.save_async() {
            Ok(()) => {
                self.volume_debounce.mark_saved(Instant::now());
                if self
                    .last_error
                    .as_deref()
                    .is_some_and(|e| e.starts_with("Could not save "))
                {
                    self.last_error = None;
                }
            }
            Err(e) => {
                log_line(&format!("Failed to queue config save: {e:#}"));
                self.last_error = Some(
                    "Could not save your settings or library. Check disk space and folder permissions."
                        .to_string(),
                );
            }
        }
    }

    fn flush_pending_volume(&mut self, tray: &TrayHost) {
        if self.volume_debounce.dirty {
            tray.set_volume_save_timer(false);
            self.persist_config();
        }
    }

    fn effective_pause_reason(&self) -> PauseReason {
        if self.system_suspended {
            PauseReason::Suspended
        } else if self.session_locked {
            PauseReason::SessionLocked
        } else if self.manual_paused {
            PauseReason::Manual
        } else if self.config.settings.pause_on_fullscreen && self.fullscreen_paused {
            PauseReason::Fullscreen
        } else if self.config.settings.pause_on_battery && self.battery_paused {
            PauseReason::Battery
        } else {
            PauseReason::None
        }
    }

    fn has_live(&self) -> bool {
        !self.players.is_empty()
    }

    fn playable_live_count(&self) -> usize {
        self.players.values().filter(|p| !p.is_errored()).count()
    }

    fn has_active_vault_wallpaper(&self) -> bool {
        if self
            .config
            .active_wallpaper_id
            .as_deref()
            .and_then(|id| self.config.find_wallpaper(id))
            .is_some_and(|w| crate::vault::is_vault_path(&w.path))
        {
            return true;
        }
        self.config.per_monitor.values().any(|id| {
            self.config
                .find_wallpaper(id)
                .is_some_and(|w| crate::vault::is_vault_path(&w.path))
        })
    }

    fn reload_active_vault_players(&mut self, tray: &TrayHost, trim_after: bool) {
        if self.has_active_vault_wallpaper() {
            self.players.clear();
            self.logged_first_frame.clear();
            self.apply_all_configured(tray);
            if trim_after {
                trim_memory();
            }
        }
    }

    fn reconcile_wallpapers(&mut self, tray: &TrayHost, force_recreate_all: bool) {
        let prev_host = self.host;
        self.monitors = enumerate_monitors();
        self.host = find_wallpaper_host();
        let host_changed = prev_host != self.host;
        self.last_error = None;

        let desired: Vec<(MonitorInfo, Option<WallpaperItem>)> = self
            .monitors
            .iter()
            .map(|mon| {
                let item = self.config.wallpaper_for_monitor(&mon.id).cloned();
                if let Some(ref it) = item {
                    if AppConfig::is_item_missing(it) {
                        log_line(&format!("Source file missing: {}", it.path.display()));
                        self.last_error = Some(format!(
                            "Source file missing for \"{}\". Reconnect the drive or click Locate.",
                            it.name
                        ));
                    }
                }
                (mon.clone(), item)
            })
            .collect();

        let existing_meta: HashMap<String, PlayerSnapshot> = self
            .players
            .iter()
            .map(|(k, p)| {
                (
                    k.clone(),
                    PlayerSnapshot {
                        bounds: p.monitor_bounds(),
                        path: p.source_path().to_path_buf(),
                    },
                )
            })
            .collect();

        let plan = compute_reconcile_plan(
            &existing_meta,
            &desired,
            self.config.settings.apply_to_all,
            force_recreate_all || host_changed,
        );

        // Release removed/replaced GPU players BEFORE creating replacements.
        for id in &plan.remove_ids {
            self.players.remove(id);
            self.logged_first_frame.remove(id);
        }

        // Update unchanged live players in place (zero flicker on unaffected monitors).
        let paused = self.effective_pause_reason() != PauseReason::None;
        let eff_vol = self.effective_volume();
        for id in &plan.keep_ids {
            if let Some(p) = self.players.get_mut(id) {
                p.set_fit_mode(self.config.settings.fit_mode);
                p.set_audio(self.config.settings.muted, eff_vol);
                p.set_scene_interactive(self.config.settings.scene_interactive);
                p.set_audio_reactive(self.config.settings.shader_audio_reactive);
                p.set_shader_params(
                    self.config.settings.shader_params,
                    self.config.settings.accent,
                    &self.config.settings.clock,
                );
                p.set_paused(paused);
            }
        }

        #[cfg(target_os = "windows")]
        self.pending_scenes.clear();

        // Apply static targets.
        let mon_lookup: HashMap<String, &MonitorInfo> =
            self.monitors.iter().map(|m| (m.id.clone(), m)).collect();
        for (mon_id_opt, path) in &plan.static_targets {
            let target = mon_id_opt
                .as_deref()
                .and_then(|id| mon_lookup.get(id).copied());
            if let Err(e) = set_static_wallpaper(path, self.config.settings.fit_mode, target) {
                log_line(&format!("Static wallpaper error: {e:#}"));
                #[cfg(target_os = "windows")]
                let msg =
                    "Could not apply the selected image wallpaper. Verify the image file is intact."
                        .to_string();
                #[cfg(not(target_os = "windows"))]
                let msg = format!("{e}");
                self.last_error = Some(msg);
            }
        }

        // Create live players (video or HLSL shader) only for new/changed monitors.
        // Sideloaded WebGL2/HTML5 Scene players require the UI event loop target and are spawned via SyncPendingScenes.
        for (mon_id, path) in &plan.create_targets {
            if path.is_dir() {
                if !self.config.settings.enable_html_pages {
                    self.last_error = Some(
                        "HTML Pages is turned off in Settings to keep memory usage low."
                            .to_string(),
                    );
                    continue;
                }
                #[cfg(target_os = "windows")]
                {
                    self.pending_scenes.push((mon_id.clone(), path.clone()));
                }
                #[cfg(not(target_os = "windows"))]
                {
                    log_line(&format!("HTML page wallpaper unsupported on this OS: {}", path.display()));
                    self.last_error = Some(
                        "Optional HTML Pages currently require Windows WebView2.".to_string(),
                    );
                }
                continue;
            }
            if let Some(mon) = mon_lookup.get(mon_id) {
                if let Some(host) = self.host {
                    let is_pkg = crate::scene_server::is_pkg_path(path);
                    #[cfg(target_os = "windows")]
                    let is_ripple = crate::platform::is_ripple_path(path)
                        || (is_pkg && crate::platform::pkg_has_ripple_json(path));
                    #[cfg(not(target_os = "windows"))]
                    let is_ripple = path
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with(".ripple.json");
                    let is_custom_hlsl = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("hlsl"));
                    let player_res: anyhow::Result<ActivePlayer> = if is_ripple {
                        #[cfg(target_os = "windows")]
                        {
                            crate::platform::RippleWallpaperPlayer::new(
                                host,
                                mon,
                                path,
                                self.config.settings.fit_mode,
                                self.config.settings.shader_params,
                                self.config.settings.scene_interactive,
                                self.config.settings.shader_audio_reactive,
                            )
                            .map(|r| ActivePlayer::Ripple(Box::new(r)))
                        }
                        #[cfg(not(target_os = "windows"))]
                        {
                            Err(anyhow::anyhow!(
                                "Interactive ripple wallpapers require Windows Direct3D 11."
                            ))
                        }
                    } else if is_pkg {
                        #[cfg(target_os = "windows")]
                        {
                            crate::platform::PkgWallpaperPlayer::new(
                                host,
                                mon,
                                path,
                                self.config.settings.fit_mode,
                                self.config.settings.eco_mode,
                                self.config.settings.muted,
                                self.config.settings.volume,
                                self.config.settings.scene_interactive,
                                self.config.settings.shader_audio_reactive,
                            )
                            .map(|pk| ActivePlayer::Package(Box::new(pk)))
                        }
                        #[cfg(not(target_os = "windows"))]
                        {
                            Err(anyhow::anyhow!(
                                "Native .pkg scene rendering requires Windows Direct3D 11."
                            ))
                        }
                    } else if let Some(shader_id) = shader_id_from_path(path).or_else(|| {
                            if is_custom_hlsl {
                                Some(String::new())
                            } else {
                                None
                            }
                        }) {
                            #[cfg(target_os = "windows")]
                            {
                                crate::platform::ShaderWallpaperPlayer::new(
                                    host,
                                    mon,
                                    path,
                                    &shader_id,
                                    crate::platform::ShaderOptions {
                                        params: self.config.settings.shader_params,
                                        accent: self.config.settings.accent,
                                        clock: &self.config.settings.clock,
                                        interactive: self.config.settings.scene_interactive,
                                        audio_reactive: self.config.settings.shader_audio_reactive,
                                    },
                                )
                                .map(|s| ActivePlayer::Shader(Box::new(s)))
                            }
                            #[cfg(not(target_os = "windows"))]
                            {
                                let _ = shader_id;
                                Err(anyhow::anyhow!(
                                    "Native HLSL shader wallpapers require Windows Direct3D 11."
                                ))
                            }
                        } else {
                            #[cfg(target_os = "windows")]
                            {
                                let existing = self
                                    .players
                                    .values()
                                    .find(|p| p.matches_source(path))
                                    .and_then(|p| p.as_video());
                                VideoWallpaperPlayer::new_or_share(
                                    host,
                                    mon,
                                    path,
                                    self.config.settings.fit_mode,
                                    self.config.settings.muted,
                                    self.config.settings.volume,
                                    existing,
                                )
                                .map(ActivePlayer::Video)
                            }
                            #[cfg(not(target_os = "windows"))]
                            {
                                VideoWallpaperPlayer::new(
                                    host,
                                    mon,
                                    path,
                                    self.config.settings.fit_mode,
                                    self.config.settings.muted,
                                    self.config.settings.volume,
                                )
                                .map(ActivePlayer::Video)
                            }
                        };
                    match player_res {
                        Ok(mut player) => {
                            #[cfg(target_os = "windows")]
                            let mode_desc = match &player {
                                ActivePlayer::Video(v) => format!(
                                    "video mode={}, shared={}",
                                    v.render_mode(),
                                    v.is_shared()
                                ),
                                ActivePlayer::Shader(s) => format!(
                                    "shader={}, mode={}",
                                    s.shader_id(),
                                    s.render_mode()
                                ),
                                ActivePlayer::Ripple(r) => format!(
                                    "ripple native d3d11, mode={}",
                                    r.render_mode()
                                ),
                                ActivePlayer::Package(pk) => format!(
                                    "pkg native d3d11, layers={}, vram={:.1}MB, tex_cap={}x{}, plucks={}, mode={}",
                                    pk.layer_count(),
                                    pk.vram_mb(),
                                    pk.tex_cap().0,
                                    pk.tex_cap().1,
                                    pk.has_plucks(),
                                    pk.render_mode()
                                ),
                                ActivePlayer::Scene(_) => "html page webview2".to_string(),
                            };
                            #[cfg(target_os = "windows")]
                            log_line(&format!(
                                "live started on {} ({}x{}, raised={}, {}): {}",
                                mon.id,
                                mon.width,
                                mon.height,
                                host.is_raised_desktop,
                                mode_desc,
                                path.display()
                            ));
                            player.set_paused(paused);
                            self.logged_first_frame.remove(mon_id);
                            self.players.insert(mon_id.clone(), player);
                        }
                        Err(e) => {
                            log_line(&format!("Live player init failed on {}: {e:#}", mon_id));
                            #[cfg(target_os = "windows")]
                            let msg = "Could not start live wallpaper playback on a display. Check codec or GPU support in bloom.log.".to_string();
                            #[cfg(not(target_os = "windows"))]
                            let msg = format!("{e}");
                            self.last_error = Some(msg);
                        }
                    }
                } else {
                    log_line("Desktop host unavailable during reconcile");
                    self.last_error = Some(
                        "Desktop background layer is unavailable right now. Re-apply once the desktop finishes loading."
                            .to_string(),
                    );
                }
            }
        }

        #[cfg(target_os = "windows")]
        if !self.pending_scenes.is_empty() {
            if let Some(proxy) = &self.event_proxy {
                let _ = proxy.send_event(AppEvent::SyncPendingScenes);
            }
        }

        self.sync_clock_overlays();
        self.sync_playback_timer(tray);
    }

    fn sync_clock_overlays(&mut self) {
        #[cfg(target_os = "windows")]
        {
            let clock = self.config.settings.clock.clone().clamped();
            if !clock.enabled || self.system_suspended || self.host.is_none() {
                self.clock_overlays.clear();
                return;
            }
            let Some(host) = self.host else {
                return;
            };
            let accent = self.config.settings.accent;
            let active_mon_ids: HashSet<String> = self
                .monitors
                .iter()
                .filter(|m| !matches!(self.players.get(&m.id), Some(ActivePlayer::Shader(_))))
                .map(|m| m.id.clone())
                .collect();
            self.clock_overlays
                .retain(|id, _| active_mon_ids.contains(id));

            for mon in &self.monitors {
                if !active_mon_ids.contains(&mon.id) {
                    continue;
                }
                let bounds = (mon.left, mon.top, mon.width, mon.height);
                let recreate = self
                    .clock_overlays
                    .get(&mon.id)
                    .is_some_and(|ov| ov.monitor_bounds() != bounds);
                if recreate {
                    self.clock_overlays.remove(&mon.id);
                }
                if let Some(ov) = self.clock_overlays.get_mut(&mon.id) {
                    ov.set_state(accent, &clock);
                    ov.raise_to_top();
                } else if let Ok(mut ov) =
                    crate::platform::ClockOverlayPlayer::new(host, mon, accent, &clock)
                {
                    ov.raise_to_top();
                    let _ = ov.tick_frame();
                    self.clock_overlays.insert(mon.id.clone(), ov);
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn flush_pending_scenes(
        &mut self,
        target: &tao::event_loop::EventLoopWindowTarget<AppEvent>,
        tray: &TrayHost,
    ) {
        if self.pending_scenes.is_empty() {
            return;
        }
        let queued = std::mem::take(&mut self.pending_scenes);
        let Some(host) = self.host else {
            self.last_error = Some(
                "Desktop background layer is unavailable right now. Re-apply once the desktop finishes loading."
                    .to_string(),
            );
            return;
        };
        let paused = self.effective_pause_reason() != PauseReason::None;
        let mon_lookup: HashMap<String, MonitorInfo> = self
            .monitors
            .iter()
            .map(|m| (m.id.clone(), m.clone()))
            .collect();
        for (mon_id, path) in queued {
            let Some(mon) = mon_lookup.get(&mon_id) else {
                continue;
            };
            self.players.remove(&mon_id);
            match crate::platform::SceneWallpaperPlayer::new(
                target,
                host,
                mon,
                &path,
                crate::platform::SceneOptions {
                    fit_mode: self.config.settings.fit_mode,
                    muted: self.config.settings.muted,
                    volume: self.config.settings.volume,
                    interactive: self.config.settings.scene_interactive,
                    audio_reactive: self.config.settings.shader_audio_reactive,
                },
            ) {
                Ok(mut scene) => {
                    log_line(&format!(
                        "scene started on {} ({}x{}, raised={}): {}",
                        mon.id,
                        mon.width,
                        mon.height,
                        host.is_raised_desktop,
                        path.display()
                    ));
                    scene.set_paused(paused);
                    self.logged_first_frame.remove(&mon_id);
                    self.players
                        .insert(mon_id, ActivePlayer::Scene(Box::new(scene)));
                }
                Err(e) => {
                    log_line(&format!("Scene init failed on {}: {e:#}", mon_id));
                    self.last_error = Some(format!("Could not start interactive scene: {e}"));
                }
            }
        }
        self.sync_clock_overlays();
        self.sync_playback_timer(tray);
    }

    fn apply_all_configured(&mut self, tray: &TrayHost) {
        self.reconcile_wallpapers(tray, false);
        self.sync_active_windows_accent();
    }

    fn sync_active_windows_accent(&self) {
        #[cfg(target_os = "windows")]
        {
            if !self.config.settings.sync_windows_accent {
                return;
            }
            let Some(active) = self
                .config
                .active_wallpaper_id
                .as_deref()
                .and_then(|id| self.config.find_wallpaper(id))
            else {
                return;
            };
            let source = active
                .thumb_path
                .clone()
                .filter(|p| p.exists())
                .or_else(|| {
                    (active.kind == WallpaperKind::Static && active.path.exists())
                        .then(|| active.path.clone())
                });
            if let Some(img_path) = source {
                std::thread::spawn(move || {
                    if let Some((r, g, b)) =
                        crate::platform::accent::sample_dominant_rgb(&img_path)
                    {
                        if let Err(err) =
                            crate::platform::accent::apply_windows_accent_rgb(
                                r, g, b,
                            )
                        {
                            eprintln!("[accent] sync failed: {err:#}");
                        }
                    }
                });
            }
        }
    }

    fn refresh_fullscreen_state(&mut self, tray: &TrayHost) -> bool {
        let prev_global = self.fullscreen_paused;
        let prev_mons = self.paused_fullscreen_monitors.clone();

        if !self.config.settings.pause_on_fullscreen || !self.has_live() {
            self.fullscreen_paused = false;
            self.paused_fullscreen_monitors.clear();
        } else {
            let fs = fullscreen_state();
            if fs.global_busy {
                self.fullscreen_paused = true;
                self.paused_fullscreen_monitors = self.players.keys().cloned().collect();
            } else if !self.config.settings.per_monitor_fullscreen {
                let any_fs = !fs.monitor_ids.is_empty();
                self.fullscreen_paused = any_fs;
                self.paused_fullscreen_monitors = if any_fs {
                    self.players.keys().cloned().collect()
                } else {
                    HashSet::new()
                };
            } else {
                self.paused_fullscreen_monitors = fs
                    .monitor_ids
                    .into_iter()
                    .filter(|id| self.players.contains_key(id))
                    .collect();
                self.fullscreen_paused = !self.players.is_empty()
                    && self
                        .players
                        .keys()
                        .all(|id| self.paused_fullscreen_monitors.contains(id));
            }
        }

        let changed =
            prev_global != self.fullscreen_paused || prev_mons != self.paused_fullscreen_monitors;
        if changed {
            self.sync_playback_timer(tray);
        }
        changed
    }

    fn sync_playback_timer(&mut self, tray: &TrayHost) {
        let global_reason = if self.system_suspended {
            PauseReason::Suspended
        } else if self.session_locked {
            PauseReason::SessionLocked
        } else if self.manual_paused {
            PauseReason::Manual
        } else if self.config.settings.pause_on_battery && self.battery_paused {
            PauseReason::Battery
        } else {
            PauseReason::None
        };
        let global_pause = global_reason != PauseReason::None;
        let per_mon_fs = self.config.settings.pause_on_fullscreen;

        let mut want_paused: HashMap<String, bool> = HashMap::new();
        let mut active_video_paths: HashSet<String> = HashSet::new();
        for (mon_id, player) in &self.players {
            let mon_fs = per_mon_fs
                && (self.fullscreen_paused || self.paused_fullscreen_monitors.contains(mon_id));
            let p = global_pause || mon_fs;
            want_paused.insert(mon_id.clone(), p);
            if !p && player.is_shared() {
                active_video_paths.insert(crate::config::path_dedup_key(&player.source_path()));
            }
        }

        let mut any_running = false;
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut any_audio_target_running = false;
        for (mon_id, player) in self.players.iter_mut() {
            let mut p = want_paused.get(mon_id).copied().unwrap_or(global_pause);
            // Keep a shared MediaEngine ticking if at least one sibling monitor is unpaused.
            if p && !global_pause && player.is_shared() {
                let key = crate::config::path_dedup_key(&player.source_path());
                if active_video_paths.contains(&key) {
                    p = false;
                }
            }
            player.set_paused(p);
            if !p && !player.is_errored() {
                any_running = true;
                #[cfg(target_os = "windows")]
                if matches!(
                    player,
                    ActivePlayer::Shader(_)
                    | ActivePlayer::Ripple(_)
                    | ActivePlayer::Package(_)
                    | ActivePlayer::Scene(_)
                ) {
                    any_audio_target_running = true;
                }
            }
        }

        #[cfg(target_os = "windows")]
        crate::platform::set_audio_reactive_active(
            self.config.settings.shader_audio_reactive && any_audio_target_running,
        );
        #[cfg(not(target_os = "windows"))]
        let _ = any_audio_target_running;

        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut sched = compute_timer_schedule(
            !any_running,
            self.playable_live_count(),
            self.config.settings.pause_on_fullscreen,
            self.config.settings.pause_on_battery,
            self.config.settings.eco_mode,
        );
        #[cfg(target_os = "windows")]
        {
            for (mon_id, ov) in self.clock_overlays.iter_mut() {
                let mon_fs = per_mon_fs
                    && (self.fullscreen_paused || self.paused_fullscreen_monitors.contains(mon_id));
                ov.set_paused(global_pause || mon_fs);
            }
            if !self.clock_overlays.is_empty() && !global_pause {
                let ck = &self.config.settings.clock;
                let clock_ms = if ck.style == crate::config::ClockStyle::Analog && ck.smooth_sweep {
                    33
                } else if ck.colon_mode == crate::config::ColonMode::Pulse && ck.blink_colon {
                    83
                } else {
                    250
                };
                if !sched.frame_active || clock_ms < sched.frame_interval_ms {
                    sched.frame_active = true;
                    sched.frame_interval_ms = clock_ms;
                }
            }
        }
        #[cfg(target_os = "windows")]
        let target_hz = if !sched.frame_active {
            0
        } else if self.config.settings.eco_mode {
            30
        } else if any_audio_target_running {
            let mut max_hz = 60u32;
            self.monitor_hz_cache.clear();
            for id in self.players.keys() {
                let hz = crate::platform::monitor_refresh_hz(id).clamp(30, 120);
                self.monitor_hz_cache.insert(id.clone(), hz);
                if !want_paused.get(id).copied().unwrap_or(global_pause)
                    && matches!(
                        self.players.get(id),
                        Some(
                            ActivePlayer::Shader(_)
                                | ActivePlayer::Ripple(_)
                                | ActivePlayer::Package(_)
                                | ActivePlayer::Scene(_)
                        )
                    )
                {
                    max_hz = max_hz.max(hz);
                }
            }
            max_hz
        } else {
            (1000 / sched.frame_interval_ms.max(4)).clamp(1, 60)
        };
        #[cfg(not(target_os = "windows"))]
        let target_hz = if !sched.frame_active {
            0
        } else {
            (1000 / sched.frame_interval_ms.max(4)).clamp(1, 60)
        };
        tray.set_frame_hz(sched.frame_active, target_hz);
        tray.set_watcher_timer(
            sched.watcher_active
                || ({
                    #[cfg(target_os = "windows")]
                    {
                        !self.clock_overlays.is_empty()
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        false
                    }
                } && (self.config.settings.pause_on_fullscreen
                    || self.config.settings.pause_on_battery)),
        );
        tray.set_playlist_timer(
            self.config.playlist.enabled || self.config.playlist.day_night_enabled,
        );

        let all_paused = !any_running && self.has_live();
        let tip = if !self.has_live() {
            "Bloom Live Wallpaper Studio — Static / Idle"
        } else if all_paused {
            "Bloom Live Wallpaper Studio — Live Paused"
        } else {
            "Bloom Live Wallpaper Studio — Live Playing"
        };
        tray.update_tooltip(tip);
    }

    fn handle_device_lost(&mut self, hr: i32, tray: &TrayHost) {
        let now = Instant::now();
        log_line(&format!(
            "DXGI device lost (0x{:08X}); attempting recovery",
            hr
        ));

        // Release all old GPU/COM/HWND objects before attempting recreation.
        self.players.clear();
        #[cfg(target_os = "windows")]
        self.clock_overlays.clear();
        self.logged_first_frame.clear();

        if self.recovery_tracker.record_attempt(now) {
            self.reconcile_wallpapers(tray, true);
            if self.has_live() && self.last_error.is_none() {
                log_line("GPU device-loss recovery succeeded");
            }
        } else {
            self.sync_playback_timer(tray);
            log_line(&format!(
                "GPU device reset recovery paused after {} attempts (0x{:08X})",
                MAX_RECOVERY_ATTEMPTS, hr
            ));
            self.last_error = Some(
                "Graphics driver reset repeatedly and live playback paused. Re-apply a wallpaper to retry."
                    .to_string(),
            );
        }
    }

    fn apply_settings_patch(&mut self, patch: SettingsPatch, tray: &TrayHost) {
        let volume_only = is_volume_only_patch(&patch);
        let mut reapply_static_fit = false;
        let mut reapply_monitors = false;

        if let Some(fit) = patch.fit_mode {
            self.config.settings.fit_mode = fit;
            for p in self.players.values_mut() {
                p.set_fit_mode(fit);
            }
            reapply_static_fit = true;
        }
        if let Some(theme) = patch.theme {
            self.config.settings.theme = theme;
        }
        if let Some(accent) = patch.accent {
            self.config.settings.accent = accent;
            let sp = self.config.settings.shader_params;
            let ck = self.config.settings.clock.clone();
            for p in self.players.values_mut() {
                p.set_shader_params(sp, accent, &ck);
            }
        }
        if let Some(sp) = patch.shader_params {
            let clean = sp.clamped();
            self.config.settings.shader_params = clean;
            let accent = self.config.settings.accent;
            let ck = self.config.settings.clock.clone();
            for p in self.players.values_mut() {
                p.set_shader_params(clean, accent, &ck);
            }
        }
        let mut clock_changed = false;
        let mut clock_toggled = false;
        let mut clock_cadence_changed = false;
        if let Some(ck) = patch.clock.clone() {
            let clean_ck = ck.clamped();
            let prev = &self.config.settings.clock;
            clock_toggled = clean_ck.enabled != prev.enabled;
            clock_cadence_changed = clean_ck.style != prev.style
                || clean_ck.colon_mode != prev.colon_mode
                || clean_ck.blink_colon != prev.blink_colon
                || clean_ck.smooth_sweep != prev.smooth_sweep;
            let sp = self.config.settings.shader_params;
            let accent = self.config.settings.accent;
            for p in self.players.values_mut() {
                p.set_shader_params(sp, accent, &clean_ck);
            }
            #[cfg(target_os = "windows")]
            if !clock_toggled && clean_ck.enabled {
                for ov in self.clock_overlays.values_mut() {
                    ov.set_state(accent, &clean_ck);
                }
            }
            self.config.settings.clock = clean_ck;
            clock_changed = true;
        }
        if let Some(si) = patch.scene_interactive {
            self.config.settings.scene_interactive = si;
            for p in self.players.values_mut() {
                p.set_scene_interactive(si);
            }
        }
        if let Some(hp) = patch.enable_html_pages {
            self.config.settings.enable_html_pages = hp;
            if !hp {
                reapply_monitors = true;
            }
        }
        if let Some(ar) = patch.shader_audio_reactive {
            self.config.settings.shader_audio_reactive = ar;
            for p in self.players.values_mut() {
                p.set_audio_reactive(ar);
            }
        }
        if let Some(dm) = patch.duck_on_media {
            self.config.settings.duck_on_media = dm;
            if !dm {
                self.other_media_playing = false;
                self.duck_gain = 1.0;
            }
        }
        if let Some(sync_acc) = patch.sync_windows_accent {
            if self.config.settings.sync_windows_accent != sync_acc {
                self.config.settings.sync_windows_accent = sync_acc;
                #[cfg(target_os = "windows")]
                if sync_acc {
                    self.sync_active_windows_accent();
                } else {
                    crate::platform::accent::restore_windows_accent();
                }
            }
        }
        if let Some(show_cosmic) = patch.show_cosmic {
            self.config.settings.show_cosmic = show_cosmic;
        }
        if let Some(onboarded) = patch.onboarding_completed {
            self.config.settings.onboarding_completed = onboarded;
        }
        if let Some(muted) = patch.muted {
            self.config.settings.muted = muted;
        }
        if let Some(vol) = patch.volume {
            self.config.settings.volume = if vol.is_finite() {
                vol.clamp(0.0, 1.0)
            } else {
                0.4
            };
        }
        let eff_vol = self.effective_volume();
        for p in self.players.values_mut() {
            p.set_audio(self.config.settings.muted, eff_vol);
        }

        if let Some(pf) = patch.pause_on_fullscreen {
            self.config.settings.pause_on_fullscreen = pf;
            if !pf {
                self.fullscreen_paused = false;
                self.paused_fullscreen_monitors.clear();
            }
        }
        if let Some(pmf) = patch.per_monitor_fullscreen {
            self.config.settings.per_monitor_fullscreen = pmf;
        }
        if let Some(pb) = patch.pause_on_battery {
            self.config.settings.pause_on_battery = pb;
            if !pb {
                self.battery_paused = false;
            }
        }
        if let Some(eco) = patch.eco_mode {
            if self.config.settings.eco_mode != eco {
                self.config.settings.eco_mode = eco;
                #[cfg(target_os = "windows")]
                if self
                    .players
                    .values()
                    .any(|p| matches!(p, ActivePlayer::Package(_)))
                {
                    reapply_monitors = true;
                }
            }
        }
        if let Some(sm) = patch.start_minimized {
            self.config.settings.start_minimized = sm;
        }
        if let Some(all) = patch.apply_to_all {
            if self.config.settings.apply_to_all != all {
                self.config.settings.apply_to_all = all;
                reapply_monitors = true;
            }
        }
        if let Some(hk) = patch.global_hotkeys {
            self.config.settings.global_hotkeys = hk;
        }
        if let Some(startup_flag) = patch.launch_on_startup {
            match set_startup_enabled(startup_flag) {
                Ok(()) => self.config.settings.launch_on_startup = startup_flag,
                Err(e) => {
                    let msg = format!("Startup setting failed: {e:#}");
                    log_line(&msg);
                    self.last_error = Some(msg);
                }
            }
        }

        if volume_only || (is_clock_only_patch(&patch) && !clock_toggled) {
            if clock_cadence_changed {
                self.sync_playback_timer(tray);
            }
            self.volume_debounce.mark_dirty();
            #[cfg(target_os = "windows")]
            {
                tray.set_volume_save_timer(true);
            }
            #[cfg(not(target_os = "windows"))]
            {
                if self
                    .volume_debounce
                    .should_flush_immediately(Instant::now(), Duration::from_millis(350))
                {
                    self.persist_config();
                }
            }
            if clock_changed && self.effective_pause_reason() != PauseReason::None {
                #[cfg(target_os = "windows")]
                {
                    for p in self.players.values_mut() {
                        if matches!(p, ActivePlayer::Shader(_)) {
                            let _ = p.tick_frame();
                        }
                    }
                    for ov in self.clock_overlays.values_mut() {
                        let _ = ov.tick_frame();
                    }
                }
            }
            return;
        }

        tray.set_volume_save_timer(false);
        self.persist_config();

        if reapply_monitors || (reapply_static_fit && self.players.is_empty()) {
            self.apply_all_configured(tray);
        } else {
            if clock_toggled || patch.accent.is_some() {
                self.sync_clock_overlays();
            }
            self.sync_playback_timer(tray);
        }
        if clock_changed && self.effective_pause_reason() != PauseReason::None {
            #[cfg(target_os = "windows")]
            {
                for p in self.players.values_mut() {
                    if matches!(p, ActivePlayer::Shader(_)) {
                        let _ = p.tick_frame();
                    }
                }
                for ov in self.clock_overlays.values_mut() {
                    let _ = ov.tick_frame();
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = clock_changed;
    }

    fn add_files(
        &mut self,
        paths: Vec<PathBuf>,
        tray: &TrayHost,
    ) -> Vec<(String, PathBuf, WallpaperKind)> {
        let mut to_thumb = Vec::new();
        let mut first_added_id: Option<String> = None;
        let mut skipped: Vec<(String, String)> = Vec::new();

        for path in paths {
            let display_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file")
                .to_string();
            if path.is_dir() || crate::scene_server::is_pkg_path(&path) {
                match crate::scene_server::detect_sideload_source(&path) {
                    Ok(crate::scene_server::SideloadSource::WebScene { root, name, .. }) => {
                        if !self.config.settings.enable_html_pages {
                            skipped.push((
                                display_name,
                                "HTML/WebGL folder detected. Turn on Settings → HTML Pages (optional WebView2) to add it, or drop a native scene.pkg instead.".to_string(),
                            ));
                        } else {
                            let item = self.config.add_scene_wallpaper(root, name, None);
                            if first_added_id.is_none() {
                                first_added_id = Some(item.id.clone());
                            }
                            to_thumb.push((item.id, item.path, item.kind));
                        }
                    }
                    Ok(crate::scene_server::SideloadSource::WorkshopVideo {
                        video_path, ..
                    }) => {
                        if let Some(item) = self.config.add_wallpaper(video_path, None) {
                            if first_added_id.is_none() {
                                first_added_id = Some(item.id.clone());
                            }
                            to_thumb.push((item.id, item.path, item.kind));
                        }
                    }
                    Ok(crate::scene_server::SideloadSource::WallpaperEnginePkg(info)) => {
                        if info.embedded_video.is_some() {
                            let out_dir = AppConfig::data_dir().join("sideloaded_videos");
                            match crate::scene_server::extract_pkg_video_to(&path, &out_dir) {
                                Ok(video_path) => {
                                    if let Some(item) = self.config.add_wallpaper(video_path, None)
                                    {
                                        if first_added_id.is_none() {
                                            first_added_id = Some(item.id.clone());
                                        }
                                        to_thumb.push((item.id, item.path, item.kind));
                                    }
                                }
                                Err(e) => {
                                    let notice = format!(
                                        "{} (Extraction failed: {e})",
                                        crate::scene_server::format_pkg_notice(&info)
                                    );
                                    log_line(&format!(
                                        "Failed extracting .pkg {}: {e:#}",
                                        path.display()
                                    ));
                                    skipped.push((display_name, notice));
                                }
                            }
                        } else if info.has_scene_json || info.has_ripple_json {
                            let pkg_file = if path.is_dir() {
                                path.join("scene.pkg")
                            } else {
                                path.clone()
                            };
                            let item = self.config.add_package_wallpaper(pkg_file, info.title, None);
                            if first_added_id.is_none() {
                                first_added_id = Some(item.id.clone());
                            }
                            to_thumb.push((item.id, item.path, item.kind));
                        } else {
                            let notice = crate::scene_server::format_pkg_notice(&info);
                            log_line(&format!("Inspected .pkg {}: {}", path.display(), notice));
                            skipped.push((display_name, notice));
                        }
                    }
                    Err(e) => {
                        let reason = format!("{e}");
                        log_line(&format!("Skipped scene import {}: {}", path.display(), reason));
                        skipped.push((display_name, reason));
                    }
                }
                continue;
            }
            if let Err(reason) = AppConfig::validate_import_path(&path) {
                log_line(&format!("Skipped import {}: {}", path.display(), reason));
                skipped.push((display_name, reason));
                continue;
            }
            if let Some(item) = self.config.add_wallpaper(path, None) {
                if first_added_id.is_none() {
                    first_added_id = Some(item.id.clone());
                }
                to_thumb.push((item.id, item.path, item.kind));
            }
        }

        if !skipped.is_empty() {
            self.last_error = Some(summarize_skipped_imports(&skipped));
        }

        if self.config.active_wallpaper_id.is_none() {
            if let Some(id) = first_added_id {
                self.config.active_wallpaper_id = Some(id);
                self.apply_all_configured(tray);
                if !skipped.is_empty() && self.last_error.is_none() {
                    self.last_error = Some(summarize_skipped_imports(&skipped));
                }
            }
        }
        self.persist_config();
        to_thumb
    }

    fn missing_thumbs_for_present_files(&self) -> Vec<(String, PathBuf, WallpaperKind)> {
        self.config
            .wallpapers
            .iter()
            .filter(|w| !AppConfig::is_item_missing(w))
            .filter(|w| w.thumb_path.as_ref().map(|p| !p.exists()).unwrap_or(true))
            .map(|w| (w.id.clone(), w.path.clone(), w.kind))
            .collect()
    }

    fn apply_next_wallpaper(&mut self, tray: &TrayHost) -> bool {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let next_id = if let Some(folder) = self.config.playlist.folder_path.clone() {
            let files = crate::config::scan_playlist_folder(&folder);
            if files.is_empty() {
                None
            } else {
                let current_path = self
                    .config
                    .active_wallpaper_id
                    .as_deref()
                    .and_then(|id| self.config.find_wallpaper(id))
                    .map(|w| w.path.clone());
                let target_path = if files.len() == 1 {
                    files[0].clone()
                } else if self.config.playlist.shuffle {
                    let candidates: Vec<&PathBuf> = files
                        .iter()
                        .filter(|p| {
                            current_path
                                .as_ref()
                                .is_none_or(|cur| !crate::config::paths_equivalent(p, cur))
                        })
                        .collect();
                    let list = if candidates.is_empty() {
                        files.iter().collect()
                    } else {
                        candidates
                    };
                    list[(seed as usize) % list.len()].clone()
                } else if let Some(cur) = current_path.as_ref() {
                    if let Some(pos) = files
                        .iter()
                        .position(|p| crate::config::paths_equivalent(p, cur))
                    {
                        files[(pos + 1) % files.len()].clone()
                    } else {
                        files[0].clone()
                    }
                } else {
                    files[0].clone()
                };
                if let Some(existing) = self
                    .config
                    .wallpapers
                    .iter()
                    .find(|w| crate::config::paths_equivalent(&w.path, &target_path))
                {
                    Some(existing.id.clone())
                } else {
                    let _ = self.add_files(vec![target_path.clone()], tray);
                    self.config
                        .wallpapers
                        .iter()
                        .find(|w| crate::config::paths_equivalent(&w.path, &target_path))
                        .map(|w| w.id.clone())
                }
            }
        } else {
            self.config.next_wallpaper_id(seed)
        };
        let Some(next_id) = next_id else {
            return false;
        };
        self.manual_paused = false;
        self.recovery_tracker.reset();
        self.config.active_wallpaper_id = Some(next_id.clone());
        if !self.config.settings.apply_to_all {
            let mon_ids: Vec<String> = self.monitors.iter().map(|m| m.id.clone()).collect();
            for mid in mon_ids {
                self.config.per_monitor.insert(mid, next_id.clone());
            }
        }
        self.last_playlist_rotate_at = Instant::now();
        self.persist_config();
        self.apply_all_configured(tray);
        true
    }

    fn check_playlist_tick(&mut self, tray: &TrayHost) -> bool {
        if self.config.playlist.day_night_enabled {
            let hour = local_hour();
            if let Some(target_id) = self.config.day_night_target_id(hour) {
                if self.last_day_night_id.as_deref() != Some(target_id.as_str())
                    || self.config.active_wallpaper_id.as_deref() != Some(target_id.as_str())
                {
                    self.last_day_night_id = Some(target_id.clone());
                    self.config.active_wallpaper_id = Some(target_id);
                    self.persist_config();
                    self.apply_all_configured(tray);
                    return true;
                }
            }
        }
        if self.config.playlist.enabled {
            let interval =
                Duration::from_secs(self.config.playlist.clamped_interval_minutes() as u64 * 60);
            if self.last_playlist_rotate_at.elapsed() >= interval {
                return self.apply_next_wallpaper(tray);
            }
        }
        false
    }

    fn effective_volume(&self) -> f32 {
        let base = if self.config.settings.volume.is_finite() {
            self.config.settings.volume.clamp(0.0, 1.0)
        } else {
            0.4
        };
        if self.config.settings.duck_on_media {
            (base * self.duck_gain).clamp(0.0, 1.0)
        } else {
            base
        }
    }

    fn update_media_ducking(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if !self.config.settings.duck_on_media
                || self.config.settings.muted
                || self.config.settings.volume <= 0.001
                || self.players.is_empty()
                || self.effective_pause_reason() != PauseReason::None
            {
                if self.duck_gain < 0.999 {
                    self.duck_gain = 1.0;
                    self.other_media_playing = false;
                    let eff = self.effective_volume();
                    for p in self.players.values_mut() {
                        p.set_audio(self.config.settings.muted, eff);
                    }
                }
                return;
            }
            let now = Instant::now();
            let dt = now.saturating_duration_since(self.last_duck_poll).as_secs_f32();
            if dt < 0.25 {
                return;
            }
            self.last_duck_poll = now;
            self.other_media_playing = crate::platform::is_other_app_playing_audio();
            let next =
                crate::platform::step_duck_gain(self.duck_gain, self.other_media_playing, dt);
            if (next - self.duck_gain).abs() > 0.005 {
                self.duck_gain = next;
                let eff = self.effective_volume();
                for p in self.players.values_mut() {
                    p.set_audio(false, eff);
                }
            }
        }
    }

    fn resource_stats(&self) -> crate::ui::UiResourceStats {
        let ram_mb = crate::platform::current_process_ram_mb();
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut vram_mb = 0.0f32;
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut browser_procs = 0u32;
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut pkg_has_audio = false;
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut pkg_tracks = 0usize;
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut pkg_properties = Vec::new();
        let mut engine_label = "Static · 0% GPU".to_string();

        #[cfg(target_os = "windows")]
        {
            for p in self.players.values() {
                match p {
                    ActivePlayer::Video(_) => {
                        if engine_label == "Static · 0% GPU" {
                            engine_label = "D3D11 Video".to_string();
                        }
                    }
                    ActivePlayer::Shader(_) => {
                        if engine_label == "Static · 0% GPU" {
                            engine_label = "D3D11 Shader".to_string();
                        }
                    }
                    ActivePlayer::Ripple(r) => {
                        vram_mb += r.vram_mb();
                        if engine_label == "Static · 0% GPU" {
                            engine_label = "D3D11 Ripple".to_string();
                        }
                    }
                    ActivePlayer::Package(pk) => {
                        vram_mb += pk.vram_mb();
                        if pk.has_audio() {
                            pkg_has_audio = true;
                            pkg_tracks = pkg_tracks.max(pk.track_count());
                        }
                        if pkg_properties.is_empty() {
                            pkg_properties = pk.properties().to_vec();
                        }
                        engine_label = "Native .pkg".to_string();
                    }
                    ActivePlayer::Scene(_) => {
                        browser_procs += 1;
                        engine_label = "HTML (WebView2)".to_string();
                    }
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        if !self.players.is_empty() {
            engine_label = "Native Live".to_string();
        }

        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut pkg_eco_capped = false;
        #[cfg(target_os = "windows")]
        for p in self.players.values() {
            if let ActivePlayer::Package(pk) = p {
                if pk.is_eco_capped() {
                    pkg_eco_capped = true;
                }
            }
        }
        let mut resolution_label = self
            .monitors
            .iter()
            .filter(|m| {
                self.players.contains_key(&m.id)
            })
            .max_by_key(|m| (m.width as u64) * (m.height as u64))
            .or_else(|| {
                self.monitors
                    .iter()
                    .max_by_key(|m| (m.width as u64) * (m.height as u64))
            })
            .or_else(|| self.monitors.iter().find(|m| m.is_primary))
            .or_else(|| self.monitors.first())
            .map(|m| format!("{}×{}", m.width, m.height))
            .unwrap_or_default();
        if pkg_eco_capped && !resolution_label.is_empty() {
            resolution_label.push_str(" (Eco 1080p)");
        }

        crate::ui::UiResourceStats {
            ram_mb,
            vram_mb,
            resolution_label,
            engine_label,
            browser_procs,
            pkg_has_audio,
            pkg_tracks,
            pkg_properties,
        }
    }

    fn ui_payload(&self) -> UiStatePayload {
        UiStatePayload::build(
            &self.config,
            &self.monitors,
            self.effective_pause_reason(),
            self.paused_fullscreen_monitors.iter().cloned().collect(),
            self.has_live(),
            self.last_error.clone(),
            UiUpdateInfo {
                install_mode: self.install_mode,
                install_mode_label: self.install_mode.label(),
                config: self.config.updates.clone(),
                state: self.update_state.clone(),
            },
            crate::vault::UiCosmicInfo {
                installed_tier: crate::vault::installed_cosmic_tier(),
                cached_tiers: crate::vault::cached_cosmic_tiers(),
                state: self.cosmic_state.clone(),
            },
            self.resource_stats(),
        )
    }
}

fn spawn_thumb_worker(
    items: Vec<(String, PathBuf, WallpaperKind)>,
    proxy: EventLoopProxy<AppEvent>,
) {
    if items.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        init_worker_thread();
        for (id, path, kind) in items {
            if let Some(thumb) = generate_thumbnail(&path, kind) {
                let _ = proxy.send_event(AppEvent::ThumbReady(id, thumb));
            } else if path.exists() {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("wallpaper")
                    .to_string();
                let _ = proxy.send_event(AppEvent::ThumbFailed(id, name));
            }
        }
        shutdown_worker_thread();
        trim_memory();
    });
}

fn spawn_relocate_picker_worker(id: String, proxy: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        init_worker_thread();
        let file = rfd::FileDialog::new()
            .set_title("Locate Moved or Replacement Wallpaper")
            .add_filter(
                "Wallpapers & Videos",
                &[
                    "mp4", "webm", "mkv", "mov", "wmv", "avi", "m4v", "png", "jpg", "jpeg", "webp",
                    "bmp",
                ],
            )
            .pick_file();
        shutdown_worker_thread();
        let _ = proxy.send_event(AppEvent::FileRelocated { id, path: file });
    });
}

fn spawn_file_picker_worker(proxy: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        init_worker_thread();
        let files = rfd::FileDialog::new()
            .set_title("Choose Wallpapers, Videos, or .pkg")
            .add_filter(
                "Wallpapers, Videos & Packages",
                &[
                    "mp4", "webm", "mkv", "mov", "wmv", "avi", "m4v", "png", "jpg", "jpeg", "webp",
                    "bmp", "hlsl", "pkg", "json",
                ],
            )
            .pick_files();
        shutdown_worker_thread();
        let _ = proxy.send_event(AppEvent::FilesPicked(files));
    });
}

fn spawn_scene_folder_picker_worker(proxy: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        init_worker_thread();
        let folder = rfd::FileDialog::new()
            .set_title("Choose Interactive Scene or Workshop Folder")
            .pick_folder();
        shutdown_worker_thread();
        let _ = proxy.send_event(AppEvent::SceneFolderPicked(folder));
    });
}

fn spawn_playlist_folder_picker_worker(proxy: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        init_worker_thread();
        let folder = rfd::FileDialog::new()
            .set_title("Choose Auto-Rotate Wallpaper Folder")
            .pick_folder();
        shutdown_worker_thread();
        let _ = proxy.send_event(AppEvent::PlaylistFolderPicked(folder));
    });
}

fn main() {
    if let Some(exit_code) = vault::run_pack_cli_if_requested() {
        std::process::exit(exit_code);
    }
    if let Some(exit_code) = run_update_helper_cli_if_requested() {
        std::process::exit(exit_code);
    }

    let _platform_runtime = match init_platform() {
        Some(rt) => rt,
        None => return,
    };
    cleanup_stale_update_artifacts();
    crate::vault::cleanup_partial_vault_downloads();

    let start_minimized_arg = std::env::args().any(|a| a == "--minimized");

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let state = Rc::new(RefCell::new(EngineState::new()));
    #[cfg(target_os = "windows")]
    {
        state.borrow_mut().event_proxy = Some(proxy.clone());
    }

    let tray_proxy = proxy.clone();
    let tray_state = state.clone();
    let mut tray = TrayHost::new(
        move |action| {
            let ev = match action {
                PlatformEvent::OpenUi => AppEvent::OpenUi,
                PlatformEvent::TogglePause => AppEvent::TogglePause,
                PlatformEvent::ToggleMute => AppEvent::ToggleMute,
                PlatformEvent::ToggleEco => AppEvent::ToggleEco,
                PlatformEvent::TogglePlaylist => AppEvent::TogglePlaylist,
                PlatformEvent::NextWallpaper => AppEvent::NextWallpaper,
                PlatformEvent::ApplySceneIdx(idx) => AppEvent::ApplySceneIdx(idx),
                PlatformEvent::ToggleStartup => AppEvent::ToggleStartup,
                PlatformEvent::Quit => AppEvent::Quit,
                PlatformEvent::FrameTick => AppEvent::FrameTick,
                PlatformEvent::WatcherTick => AppEvent::WatcherTick,
                PlatformEvent::FullscreenChanged => AppEvent::FullscreenChanged,
                PlatformEvent::PlaylistTick => AppEvent::PlaylistTick,
                PlatformEvent::SessionLocked(locked) => AppEvent::SessionLocked(locked),
                PlatformEvent::PowerSuspend => AppEvent::PowerSuspend,
                PlatformEvent::PowerResume => AppEvent::PowerResume,
                PlatformEvent::TaskbarCreated => AppEvent::TaskbarCreated,
                PlatformEvent::DisplayChanged => AppEvent::DisplayChanged,
                PlatformEvent::VolumeSaveTick => AppEvent::VolumeSaveTick,
            };
            let _ = tray_proxy.send_event(ev);
        },
        move || {
            if let Ok(st) = tray_state.try_borrow() {
                let scenes = st
                    .config
                    .scenes
                    .iter()
                    .map(|s| TraySceneItem {
                        name: s.name.clone(),
                        active: st.config.active_scene_id.as_deref() == Some(s.id.as_str()),
                    })
                    .collect();
                TrayStateSnapshot {
                    paused: st.effective_pause_reason() != PauseReason::None,
                    muted: st.config.settings.muted,
                    eco: st.config.settings.eco_mode,
                    playlist_enabled: st.config.playlist.enabled,
                    startup: st.config.settings.launch_on_startup,
                    has_live: st.has_live(),
                    scenes,
                }
            } else {
                TrayStateSnapshot {
                    paused: false,
                    muted: true,
                    eco: false,
                    playlist_enabled: false,
                    startup: false,
                    has_live: false,
                    scenes: Vec::new(),
                }
            }
        },
    )
    .expect("Failed to initialize system tray");

    let caps = platform_capabilities();
    let mut initial_open = true;
    let mut missing_thumbs = Vec::new();
    {
        let mut st = state.borrow_mut();

        // Register encrypted built-in Signature Cosmic Collection wallpapers from cosmic.bpk.
        if let Some(vault) = crate::vault::Vault::open_default() {
            log_line(&format!(
                "cosmic vault loaded: {} protected wallpaper(s)",
                vault.entries().len()
            ));
            let mut added_builtin = false;
            for entry in vault.entries() {
                let builtin_id = format!("cosmic_{}", entry.id);
                if !st.config.wallpapers.iter().any(|w| w.id == builtin_id) {
                    st.config.wallpapers.push(WallpaperItem {
                        id: builtin_id,
                        name: entry.name.clone(),
                        path: crate::vault::vault_uri(&entry.id),
                        kind: WallpaperKind::Video,
                        thumb_path: None,
                        added_at: 0,
                    });
                    added_builtin = true;
                }
            }
            if added_builtin {
                st.persist_config();
            }
        }

        // Register built-in offline procedural HLSL shaders (Windows D3D11) and prune removed ones.
        #[cfg(target_os = "windows")]
        {
            let valid_shader_ids: HashSet<String> = crate::platform::BUILTIN_SHADERS
                .iter()
                .map(|sh| format!("shader_{}", sh.id))
                .collect();
            let before_len = st.config.wallpapers.len();
            let stale_ids: HashSet<String> = st
                .config
                .wallpapers
                .iter()
                .filter(|w| crate::config::is_shader_path(&w.path) && !valid_shader_ids.contains(&w.id))
                .map(|w| w.id.clone())
                .collect();
            let mut shader_changed = false;
            if !stale_ids.is_empty() {
                for w in &st.config.wallpapers {
                    if stale_ids.contains(&w.id) {
                        if let Some(tp) = &w.thumb_path {
                            let _ = std::fs::remove_file(tp);
                        }
                    }
                }
                st.config.wallpapers.retain(|w| !stale_ids.contains(&w.id));
                if st
                    .config
                    .active_wallpaper_id
                    .as_deref()
                    .is_some_and(|id| stale_ids.contains(id))
                {
                    st.config.active_wallpaper_id = None;
                }
                st.config.per_monitor.retain(|_, v| !stale_ids.contains(v));
                st.config
                    .playlist
                    .item_ids
                    .retain(|v| !stale_ids.contains(v));
                if st
                    .config
                    .playlist
                    .day_wallpaper_id
                    .as_deref()
                    .is_some_and(|id| stale_ids.contains(id))
                {
                    st.config.playlist.day_wallpaper_id = None;
                }
                if st
                    .config
                    .playlist
                    .night_wallpaper_id
                    .as_deref()
                    .is_some_and(|id| stale_ids.contains(id))
                {
                    st.config.playlist.night_wallpaper_id = None;
                }
                for sc in &mut st.config.scenes {
                    if sc
                        .active_wallpaper_id
                        .as_deref()
                        .is_some_and(|id| stale_ids.contains(id))
                    {
                        sc.active_wallpaper_id = None;
                    }
                    sc.per_monitor.retain(|_, v| !stale_ids.contains(v));
                }
                shader_changed = st.config.wallpapers.len() != before_len;
            }
            for sh in crate::platform::BUILTIN_SHADERS {
                let sid = format!("shader_{}", sh.id);
                if !st.config.wallpapers.iter().any(|w| w.id == sid) {
                    st.config.wallpapers.push(WallpaperItem {
                        id: sid,
                        name: sh.name.to_string(),
                        path: shader_uri(sh.id),
                        kind: WallpaperKind::Shader,
                        thumb_path: None,
                        added_at: 0,
                    });
                    shader_changed = true;
                }
            }
            if shader_changed {
                st.persist_config();
            }
        }

        tray.set_global_hotkeys(st.config.settings.global_hotkeys);

        let has_configured =
            st.config.active_wallpaper_id.is_some() || !st.config.per_monitor.is_empty();
        if should_start_minimized(
            start_minimized_arg,
            st.config.settings.start_minimized,
            has_configured,
            caps.supports_tray,
            st.config.settings.onboarding_completed,
        ) {
            initial_open = false;
        }
        st.apply_all_configured(&tray);
        trim_memory();
        for w in &st.config.wallpapers {
            if !crate::vault::is_vault_path(&w.path)
                && w.thumb_path.as_ref().map(|p| !p.exists()).unwrap_or(true)
                && (crate::config::is_shader_path(&w.path) || w.path.exists())
            {
                missing_thumbs.push((w.id.clone(), w.path.clone(), w.kind));
            }
        }
    }
    spawn_thumb_worker(missing_thumbs, proxy.clone());

    {
        let st = state.borrow();
        if should_auto_check(
            st.config.updates.auto_check,
            st.config.updates.last_checked_at,
            now_epoch_secs(),
        ) {
            let _ = proxy.send_event(AppEvent::CheckUpdates { manual: false });
        }
    }

    let mut ui_window: Option<UiWindow> = None;
    if initial_open {
        let _ = proxy.send_event(AppEvent::OpenUi);
    }

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                #[cfg(target_os = "windows")]
                if state
                    .borrow()
                    .players
                    .values()
                    .any(|p| p.is_scene_window(window_id))
                {
                    return;
                }
                if ui_window.as_ref().is_some_and(|u| u.window.id() != window_id) {
                    return;
                }
                // Hide immediately for 0ms perceived close latency before tearing down WebView2.
                if let Some(ui) = &ui_window {
                    ui.hide();
                }
                state.borrow_mut().flush_pending_volume(&tray);
                crate::config::flush_async_saves();
                ui_window = None;
                trim_memory();
                #[cfg(not(target_os = "windows"))]
                {
                    state.borrow_mut().players.clear();
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Focused(false),
                ..
            } => {
                if let Some(ui) = &ui_window {
                    if ui.window.id() == window_id {
                        ui.set_drag_overlay(false);
                    }
                }
            }
            Event::UserEvent(ev) => match ev {
                AppEvent::OpenUi => {
                    if let Some(ui) = &ui_window {
                        ui.focus();
                    } else {
                        let dark = state.borrow().config.settings.theme == ThemeMode::Dark;
                        if let Ok(ui) = UiWindow::create(target, proxy.clone(), dark) {
                            // Window starts hidden and is revealed inside UiReady once painted.
                            ui_window = Some(ui);
                        }
                    }
                }
                AppEvent::UiReady => {
                    if let Some(ui) = &ui_window {
                        let st = state.borrow();
                        ui.push_state(&st.ui_payload());
                        ui.focus();
                    }
                }
                AppEvent::ThumbReady(id, thumb) => {
                    let mut st = state.borrow_mut();
                    if let Some(w) = st.config.wallpapers.iter_mut().find(|w| w.id == id) {
                        w.thumb_path = Some(thumb);
                        st.persist_config();
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::ThumbFailed(id, file_name) => {
                    log_line(&format!(
                        "Thumbnail generation failed for {} ({})",
                        id, file_name
                    ));
                    let mut st = state.borrow_mut();
                    if st.last_error.is_none() {
                        st.last_error = Some(format!(
                            "Could not generate preview thumbnail for \"{}\". It may use an unsupported codec.",
                            file_name
                        ));
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::RelocateFile(id) => {
                    let mut st = state.borrow_mut();
                    let is_builtin = st
                        .config
                        .find_wallpaper(&id)
                        .is_some_and(is_protected_wallpaper);
                    if is_builtin {
                        return;
                    }
                    if !st.file_dialog_open {
                        st.file_dialog_open = true;
                        spawn_relocate_picker_worker(id, proxy.clone());
                    }
                }
                AppEvent::FileRelocated { id, path } => {
                    let mut thumb_item = None;
                    {
                        let mut st = state.borrow_mut();
                        st.file_dialog_open = false;
                        if let Some(new_path) = path {
                            match st.config.relocate_wallpaper(&id, new_path) {
                                Ok((resolved, kind)) => {
                                    st.last_error = None;
                                    thumb_item = Some((id.clone(), resolved, kind));
                                    let is_assigned = st.config.active_wallpaper_id.as_deref()
                                        == Some(&id)
                                        || st.config.per_monitor.values().any(|v| v == &id);
                                    if is_assigned {
                                        st.recovery_tracker.reset();
                                        st.reconcile_wallpapers(&tray, false);
                                    }
                                    st.persist_config();
                                }
                                Err(msg) => {
                                    log_line(&format!("Locate file rejected for {}: {}", id, msg));
                                    st.last_error = Some(msg);
                                }
                            }
                        }
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                    if let Some(item) = thumb_item {
                        spawn_thumb_worker(vec![item], proxy.clone());
                    }
                }
                AppEvent::RescanMissing => {
                    let to_thumb = {
                        let mut st = state.borrow_mut();
                        st.reconcile_wallpapers(&tray, false);
                        let res = st.missing_thumbs_for_present_files();
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                        res
                    };
                    spawn_thumb_worker(to_thumb, proxy.clone());
                }
                AppEvent::DismissError => {
                    let mut st = state.borrow_mut();
                    st.last_error = None;
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::DragOverlay(active) => {
                    if let Some(ui) = &ui_window {
                        ui.set_drag_overlay(active);
                    }
                }
                AppEvent::FrameTick => {
                    if let Ok(mut st) = state.try_borrow_mut() {
                        let had_err = st.last_error.is_some();
                        let mut device_lost_hr: Option<i32> = None;
                        let mut new_media_err: Option<(String, u32)> = None;

                        {
                            let EngineState {
                                players,
                                logged_first_frame,
                                #[cfg(target_os = "windows")]
                                last_player_tick,
                                #[cfg(target_os = "windows")]
                                monitor_hz_cache,
                                ..
                            } = &mut *st;
                            #[cfg(target_os = "windows")]
                            let tick_now = Instant::now();
                            for (mon_id, player) in players.iter_mut() {
                                #[cfg(target_os = "windows")]
                                {
                                    let mon_hz = monitor_hz_cache.get(mon_id).copied().unwrap_or(60);
                                    if mon_hz < 120 {
                                        let min_gap = Duration::from_micros(
                                            (1_000_000u64 / mon_hz.max(30) as u64).saturating_sub(1500),
                                        );
                                        if last_player_tick
                                            .get(mon_id)
                                            .is_some_and(|t| tick_now.duration_since(*t) < min_gap)
                                        {
                                            continue;
                                        }
                                    }
                                    last_player_tick.insert(mon_id.clone(), tick_now);
                                }
                                match player.tick_frame() {
                                    TickOutcome::DeviceLost(hr) => {
                                        device_lost_hr = Some(hr);
                                        break;
                                    }
                                    TickOutcome::MediaError(code) => {
                                        if new_media_err.is_none() {
                                            new_media_err = Some((mon_id.clone(), code));
                                        }
                                    }
                                    TickOutcome::Presented => {
                                        if !logged_first_frame.contains(mon_id) {
                                            logged_first_frame.insert(mon_id.clone());
                                            log_line(&format!(
                                                "first video frame presented on {}",
                                                mon_id
                                            ));
                                        }
                                    }
                                    TickOutcome::Idle | TickOutcome::Skipped => {}
                                }
                            }
                            #[cfg(target_os = "windows")]
                            if !st.clock_overlays.is_empty()
                                && tick_now.duration_since(st.last_clock_tick)
                                    >= Duration::from_millis(32)
                            {
                                st.last_clock_tick = tick_now;
                                for ov in st.clock_overlays.values_mut() {
                                    if let TickOutcome::DeviceLost(hr) = ov.tick_frame() {
                                        device_lost_hr = Some(hr);
                                        break;
                                    }
                                }
                            }
                        }

                        if ui_window.is_some()
                            && st.last_stats_push.elapsed() >= Duration::from_secs(2)
                        {
                            st.last_stats_push = Instant::now();
                            if let Some(ui) = &ui_window {
                                ui.push_stats(&st.resource_stats());
                            }
                        }
                        st.update_media_ducking();

                        if let Some(hr) = device_lost_hr {
                            st.handle_device_lost(hr, &tray);
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                        } else if let Some((mon_id, code)) = new_media_err {
                            if !had_err {
                                log_line(&format!(
                                    "MediaEngine playback error on {} (code 0x{:08X})",
                                    mon_id, code
                                ));
                                st.last_error =
                                    Some(format_media_error_message(code).to_string());
                            }
                            st.sync_playback_timer(&tray);
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                        }
                    }
                }
                AppEvent::FullscreenChanged => {
                    if let Ok(mut st) = state.try_borrow_mut() {
                        if st.refresh_fullscreen_state(&tray) {
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                        }
                    }
                }
                AppEvent::WatcherTick => {
                    if let Ok(mut st) = state.try_borrow_mut() {
                        let mut changed = false;
                        if st.has_live() {
                            changed |= st.refresh_fullscreen_state(&tray);
                            let bat = if st.config.settings.pause_on_battery {
                                is_on_battery()
                            } else {
                                false
                            };
                            if st.battery_paused != bat {
                                st.battery_paused = bat;
                                st.sync_playback_timer(&tray);
                                changed = true;
                            }
                        }
                        if changed {
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                        }
                    }
                }
                AppEvent::PlaylistTick => {
                    let mut st = state.borrow_mut();
                    if st.check_playlist_tick(&tray) {
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::NextWallpaper => {
                    let mut st = state.borrow_mut();
                    if st.apply_next_wallpaper(&tray) {
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::ToggleEco => {
                    let mut st = state.borrow_mut();
                    let next = !st.config.settings.eco_mode;
                    st.apply_settings_patch(
                        SettingsPatch {
                            eco_mode: Some(next),
                            ..Default::default()
                        },
                        &tray,
                    );
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::TogglePlaylist => {
                    let mut st = state.borrow_mut();
                    st.config.playlist.enabled = !st.config.playlist.enabled;
                    st.last_playlist_rotate_at = Instant::now();
                    st.persist_config();
                    st.sync_playback_timer(&tray);
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::ApplySceneIdx(idx) => {
                    let mut st = state.borrow_mut();
                    if let Some(id) = st.config.scenes.get(idx).map(|s| s.id.clone()) {
                        if st.config.apply_scene(&id) {
                            st.manual_paused = false;
                            st.persist_config();
                            st.apply_all_configured(&tray);
                            if let Some(ui) = &ui_window {
                                ui.set_theme(st.config.settings.theme == ThemeMode::Dark);
                                ui.push_state(&st.ui_payload());
                            }
                        }
                    }
                }
                AppEvent::SaveScene(name) => {
                    let mut st = state.borrow_mut();
                    st.config.save_scene(&name);
                    st.persist_config();
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::ApplyScene(id) => {
                    let mut st = state.borrow_mut();
                    if st.config.apply_scene(&id) {
                        st.manual_paused = false;
                        st.persist_config();
                        st.apply_all_configured(&tray);
                        if let Some(ui) = &ui_window {
                            ui.set_theme(st.config.settings.theme == ThemeMode::Dark);
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::DeleteScene(id) => {
                    let mut st = state.borrow_mut();
                    if st.config.delete_scene(&id) {
                        st.persist_config();
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::UpdatePlaylist(playlist) => {
                    let mut st = state.borrow_mut();
                    st.config.playlist = playlist;
                    st.last_playlist_rotate_at = Instant::now();
                    st.last_day_night_id = None;
                    st.persist_config();
                    let _ = st.check_playlist_tick(&tray);
                    st.sync_playback_timer(&tray);
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::UpdateShaderParams(params) => {
                    let mut st = state.borrow_mut();
                    let clean = params.clamped();
                    st.config.settings.shader_params = clean;
                    let accent = st.config.settings.accent;
                    let ck = st.config.settings.clock.clone();
                    for p in st.players.values_mut() {
                        p.set_shader_params(clean, accent, &ck);
                    }
                    st.volume_debounce.mark_dirty();
                    #[cfg(target_os = "windows")]
                    tray.set_volume_save_timer(true);
                    // Only force an immediate redraw when paused so active FrameTick stays smooth.
                    if st.effective_pause_reason() != PauseReason::None {
                        #[cfg(target_os = "windows")]
                        for p in st.players.values_mut() {
                            if matches!(p, ActivePlayer::Shader(_)) {
                                let _ = p.tick_frame();
                            }
                        }
                    }
                }
                AppEvent::VolumeSaveTick => {
                    let mut st = state.borrow_mut();
                    if st.volume_debounce.dirty {
                        st.persist_config();
                        if st.last_error.is_some() {
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                        }
                    }
                }
                AppEvent::SessionLocked(locked) => {
                    let mut st = state.borrow_mut();
                    st.session_locked = locked;
                    st.sync_playback_timer(&tray);
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::PowerSuspend => {
                    let mut st = state.borrow_mut();
                    if !st.system_suspended {
                        st.system_suspended = true;
                        log_line("Power suspend: pausing live wallpaper timers and players");
                        st.sync_playback_timer(&tray);
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::PowerResume => {
                    let mut st = state.borrow_mut();
                    let now = Instant::now();
                    let duplicate_resume = !st.system_suspended
                        && st
                            .last_resume_at
                            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2));
                    if duplicate_resume {
                        return;
                    }
                    st.system_suspended = false;
                    st.last_resume_at = Some(now);
                    st.recovery_tracker.reset();
                    log_line("Power resume: restoring display host and wallpaper playback");
                    if st.config.playlist.on_wake {
                        let _ = st.apply_next_wallpaper(&tray);
                    } else {
                        st.reconcile_wallpapers(&tray, true);
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::TaskbarCreated => {
                    let mut st = state.borrow_mut();
                    st.recovery_tracker.reset();
                    st.reconcile_wallpapers(&tray, true);
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::DisplayChanged => {
                    let mut st = state.borrow_mut();
                    st.recovery_tracker.reset();
                    st.apply_all_configured(&tray);
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::TogglePause => {
                    let mut st = state.borrow_mut();
                    st.manual_paused = !st.manual_paused;
                    st.sync_playback_timer(&tray);
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::ToggleMute => {
                    let mut st = state.borrow_mut();
                    let next = !st.config.settings.muted;
                    st.apply_settings_patch(
                        SettingsPatch {
                            muted: Some(next),
                            ..Default::default()
                        },
                        &tray,
                    );
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::ToggleStartup => {
                    let mut st = state.borrow_mut();
                    let next = !st.config.settings.launch_on_startup;
                    st.apply_settings_patch(
                        SettingsPatch {
                            launch_on_startup: Some(next),
                            ..Default::default()
                        },
                        &tray,
                    );
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::PickFiles => {
                    let mut st = state.borrow_mut();
                    if !st.file_dialog_open {
                        st.file_dialog_open = true;
                        spawn_file_picker_worker(proxy.clone());
                    }
                }
                AppEvent::PickSceneFolder => {
                    let mut st = state.borrow_mut();
                    if !st.file_dialog_open {
                        st.file_dialog_open = true;
                        spawn_scene_folder_picker_worker(proxy.clone());
                    }
                }
                AppEvent::PickPlaylistFolder => {
                    let mut st = state.borrow_mut();
                    if !st.file_dialog_open {
                        st.file_dialog_open = true;
                        spawn_playlist_folder_picker_worker(proxy.clone());
                    }
                }
                AppEvent::PlaylistFolderPicked(folder) => {
                    let mut st = state.borrow_mut();
                    st.file_dialog_open = false;
                    if let Some(dir) = folder {
                        st.config.playlist.folder_path = Some(dir);
                        st.config.playlist.enabled = true;
                        st.last_playlist_rotate_at = Instant::now();
                        st.persist_config();
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::ClearPlaylistFolder => {
                    let mut st = state.borrow_mut();
                    st.config.playlist.folder_path = None;
                    st.persist_config();
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::SceneFolderPicked(folder) => {
                    let to_thumb = {
                        let mut st = state.borrow_mut();
                        st.file_dialog_open = false;
                        if let Some(dir) = folder {
                            let res = st.add_files(vec![dir], &tray);
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                            res
                        } else {
                            Vec::new()
                        }
                    };
                    spawn_thumb_worker(to_thumb, proxy.clone());
                }
                AppEvent::SyncPendingScenes => {
                    #[cfg(target_os = "windows")]
                    {
                        let mut st = state.borrow_mut();
                        st.flush_pending_scenes(target, &tray);
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::SceneControl { action, value } => {
                    let mut st = state.borrow_mut();
                    for p in st.players.values_mut() {
                        p.run_scene_control(&action, value);
                    }
                }
                AppEvent::FilesPicked(files) => {
                    let to_thumb = {
                        let mut st = state.borrow_mut();
                        st.file_dialog_open = false;
                        if let Some(paths) = files {
                            let res = st.add_files(paths, &tray);
                            if let Some(ui) = &ui_window {
                                ui.push_state(&st.ui_payload());
                            }
                            res
                        } else {
                            Vec::new()
                        }
                    };
                    spawn_thumb_worker(to_thumb, proxy.clone());
                }
                AppEvent::AddFiles(paths) => {
                    let to_thumb = {
                        let mut st = state.borrow_mut();
                        let res = st.add_files(paths, &tray);
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                        res
                    };
                    spawn_thumb_worker(to_thumb, proxy.clone());
                }
                AppEvent::ApplyWallpaper { id, monitor_id } => {
                    let mut st = state.borrow_mut();
                    let caps = platform_capabilities();
                    let is_live_kind = st.config.find_wallpaper(&id).is_some_and(|w| {
                        matches!(
                            w.kind,
                            WallpaperKind::Video
                                | WallpaperKind::Shader
                                | WallpaperKind::Package
                                | WallpaperKind::Scene
                        )
                    });
                    if is_live_kind && !caps.supports_live {
                        st.last_error = Some(format!(
                            "Live wallpapers are not supported on {}. Static image wallpapers work normally.",
                            caps.os_label
                        ));
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    } else {
                        st.manual_paused = false;
                        st.recovery_tracker.reset();
                        if st.config.settings.apply_to_all
                            || !caps.supports_per_monitor
                            || monitor_id.is_none()
                        {
                            st.config.active_wallpaper_id = Some(id);
                        } else if let Some(mid) = monitor_id {
                            st.config.per_monitor.insert(mid, id);
                        }
                        // Push selection immediately before D3D11/Media Foundation player setup.
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                        st.persist_config();
                        st.apply_all_configured(&tray);
                        if ui_window.is_none() {
                            trim_memory();
                        }
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::RemoveWallpaper(id) => {
                    let mut st = state.borrow_mut();
                    let is_builtin = st
                        .config
                        .find_wallpaper(&id)
                        .is_some_and(is_protected_wallpaper);
                    if is_builtin {
                        return;
                    }
                    let was_active = st.config.active_wallpaper_id.as_deref() == Some(&id)
                        || st.config.per_monitor.values().any(|v| v == &id);
                    st.config.remove_wallpaper(&id);
                    if was_active {
                        st.apply_all_configured(&tray);
                        if ui_window.is_none() {
                            trim_memory();
                        }
                    }
                    st.persist_config();
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::StopLive => {
                    let mut st = state.borrow_mut();
                    st.players.clear();
                    st.config.active_wallpaper_id = None;
                    st.config.per_monitor.clear();
                    st.sync_clock_overlays();
                    st.sync_playback_timer(&tray);
                    st.persist_config();
                    if ui_window.is_none() {
                        trim_memory();
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::UpdateSettings(patch) => {
                    let mut st = state.borrow_mut();
                    let vol_only = is_volume_only_patch(&patch);
                    let clock_quiet = is_clock_only_patch(&patch)
                        && patch.clock.as_ref().map(|c| c.enabled)
                            == Some(st.config.settings.clock.enabled);
                    let theme_changed = patch.theme.is_some();
                    let hk_changed = patch.global_hotkeys;
                    st.apply_settings_patch(patch, &tray);
                    if let Some(hk) = hk_changed {
                        tray.set_global_hotkeys(hk);
                    }
                    if !vol_only && !clock_quiet {
                        if let Some(ui) = &ui_window {
                            if theme_changed {
                                ui.set_theme(st.config.settings.theme == ThemeMode::Dark);
                            }
                            ui.push_state(&st.ui_payload());
                        }
                    }
                }
                AppEvent::CheckUpdates { manual } => {
                    let mut st = state.borrow_mut();
                    if matches!(
                        st.update_state,
                        UpdateState::Checking
                            | UpdateState::Downloading { .. }
                            | UpdateState::Verifying { .. }
                    ) {
                        return;
                    }
                    st.update_state = UpdateState::Checking;
                    let channel = st.config.updates.channel;
                    if manual {
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                    }
                    spawn_update_check_worker(channel, manual, proxy.clone());
                }
                AppEvent::UpdateCheckCompleted { manual, result } => {
                    let mut st = state.borrow_mut();
                    let now = now_epoch_secs();
                    match result {
                        Ok(ManifestEval::UpToDate) => {
                            st.config.updates.last_checked_at = now;
                            st.active_offer = None;
                            st.staged_update = None;
                            st.update_state = UpdateState::UpToDate { checked_at: now };
                            st.persist_config();
                        }
                        Ok(ManifestEval::UpdateAvailable(rel)) => {
                            st.config.updates.last_checked_at = now;
                            let version_str = rel.version.to_string();
                            let asset_name = filename_from_url(&rel.asset.url, &rel.asset_key);
                            let skipped = st
                                .config
                                .updates
                                .skipped_version
                                .as_deref()
                                .is_some_and(|v| v == version_str);
                            st.active_offer = Some(ActiveOffer {
                                release: rel.clone(),
                                asset_name: asset_name.clone(),
                            });
                            st.staged_update = None;
                            if skipped && !manual {
                                st.update_state = UpdateState::UpToDate { checked_at: now };
                            } else {
                                st.update_state = UpdateState::Available {
                                    version: version_str,
                                    published_at: rel.published_at,
                                    release_notes: rel.release_notes,
                                    asset_key: rel.asset_key,
                                    asset_name,
                                    asset_size: rel.asset.size,
                                };
                            }
                            st.persist_config();
                        }
                        Err(UpdateCheckFailure::NotConfigured(reason)) => {
                            st.update_state = UpdateState::NotConfigured { reason };
                        }
                        Err(UpdateCheckFailure::Failed(err)) => {
                            log_line(&format!("Update check failed: {err}"));
                            if manual {
                                st.update_state = UpdateState::Error { message: err };
                            } else {
                                st.update_state = UpdateState::Idle;
                            }
                        }
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::DownloadUpdate => {
                    let mut st = state.borrow_mut();
                    let Some(offer) = st.active_offer.clone() else {
                        return;
                    };
                    if matches!(
                        st.update_state,
                        UpdateState::Downloading { .. } | UpdateState::Verifying { .. }
                    ) {
                        return;
                    }
                    st.update_cancel.store(false, Ordering::SeqCst);
                    st.update_state = UpdateState::Downloading {
                        version: offer.release.version.to_string(),
                        received_bytes: 0,
                        total_bytes: offer.release.asset.size,
                    };
                    let cancel_flag = st.update_cancel.clone();
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                    spawn_update_download_worker(offer, cancel_flag, proxy.clone());
                }
                AppEvent::CancelUpdate => {
                    let mut st = state.borrow_mut();
                    st.update_cancel.store(true, Ordering::SeqCst);
                    st.update_state = UpdateState::Cancelled;
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::UpdateDownloadProgress {
                    version,
                    received_bytes,
                    total_bytes,
                } => {
                    let mut st = state.borrow_mut();
                    if st.update_cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    st.update_state = if received_bytes >= total_bytes && total_bytes > 0 {
                        UpdateState::Verifying { version }
                    } else {
                        UpdateState::Downloading {
                            version,
                            received_bytes,
                            total_bytes,
                        }
                    };
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::UpdateDownloadCompleted {
                    version,
                    staged_path,
                    expected_sha256,
                    expected_size,
                    cancelled,
                    error,
                } => {
                    let mut st = state.borrow_mut();
                    if cancelled || st.update_cancel.load(Ordering::Relaxed) {
                        st.staged_update = None;
                        st.update_state = UpdateState::Cancelled;
                    } else if let Some(err) = error {
                        log_line(&format!("Update download/verify failed: {err}"));
                        st.staged_update = None;
                        st.update_state = UpdateState::Error { message: err };
                    } else if let Some(path) = staged_path {
                        let can_auto = st.install_mode.can_auto_install()
                            && !path
                                .extension()
                                .and_then(|s| s.to_str())
                                .is_some_and(|e| {
                                    e.eq_ignore_ascii_case("gz")
                                        || e.eq_ignore_ascii_case("deb")
                                        || e.eq_ignore_ascii_case("dmg")
                                });
                        let action_hint = if can_auto {
                            "Verified signature and SHA-256 checksum. Ready to install and restart."
                                .to_string()
                        } else {
                            "Verified signature and SHA-256 checksum. Click Open Verified Download to install manually."
                                .to_string()
                        };
                        st.update_state = UpdateState::ReadyToInstall {
                            version: version.clone(),
                            staged_path: path.to_string_lossy().into_owned(),
                            can_auto_install: can_auto,
                            action_hint,
                        };
                        st.staged_update = Some(StagedUpdate {
                            version,
                            staged_path: path,
                            expected_sha256,
                            expected_size,
                        });
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::InstallUpdate => {
                    let outcome = {
                        let mut st = state.borrow_mut();
                        let Some(staged) = st.staged_update.clone() else {
                            return;
                        };
                        match prepare_and_launch_verified_update(
                            st.install_mode,
                            &staged.staged_path,
                            &staged.expected_sha256,
                            staged.expected_size,
                        ) {
                            Ok(InstallActionOutcome::ExitForRestart) => {
                                st.flush_pending_volume(&tray);
                                Some(true)
                            }
                            Ok(InstallActionOutcome::ManualActionOpened(msg)) => {
                                st.update_state = UpdateState::ReadyToInstall {
                                    version: staged.version,
                                    staged_path: staged.staged_path.to_string_lossy().into_owned(),
                                    can_auto_install: false,
                                    action_hint: msg,
                                };
                                None
                            }
                            Err(err) => {
                                log_line(&format!("Update install handoff failed: {err}"));
                                st.update_state = UpdateState::Error { message: err };
                                None
                            }
                        }
                    };
                    if outcome == Some(true) {
                        crate::config::flush_async_saves();
                        ui_window = None;
                        state.borrow_mut().players.clear();
                        *control_flow = ControlFlow::Exit;
                    } else if let Some(ui) = &ui_window {
                        ui.push_state(&state.borrow().ui_payload());
                    }
                }
                AppEvent::SkipUpdateVersion => {
                    let mut st = state.borrow_mut();
                    if let Some(offer) = &st.active_offer {
                        st.config.updates.skipped_version = Some(offer.release.version.to_string());
                        st.persist_config();
                    }
                    st.update_state = UpdateState::UpToDate {
                        checked_at: st.config.updates.last_checked_at,
                    };
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::DownloadCosmicPack(tier) => {
                    let mut st = state.borrow_mut();
                    if matches!(st.cosmic_state, crate::vault::CosmicPackState::Downloading { .. }) {
                        return;
                    }
                    if crate::vault::installed_cosmic_tier() == Some(tier) {
                        return;
                    }
                    // Instant offline switch when this tier is already cached locally
                    if crate::vault::is_tier_cached(tier) {
                        crate::vault::write_installed_tier_marker(tier);
                        crate::vault::invalidate_vault_cache();
                        st.cosmic_state = crate::vault::CosmicPackState::Idle;
                        log_line(&format!(
                            "cosmic vault switched offline to cached tier: {}",
                            tier.as_str()
                        ));
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                        st.reload_active_vault_players(&tray, ui_window.is_none());
                        if let Some(ui) = &ui_window {
                            ui.push_state(&st.ui_payload());
                        }
                        return;
                    }
                    let cancel = Arc::new(AtomicBool::new(false));
                    st.cosmic_cancel = cancel.clone();
                    st.cosmic_state = crate::vault::CosmicPackState::Downloading {
                        tier,
                        received_bytes: 0,
                        total_bytes: 0,
                    };
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                    crate::vault::spawn_cosmic_download_worker(tier, proxy.clone(), cancel);
                }
                AppEvent::CancelCosmicDownload => {
                    let st = state.borrow();
                    st.cosmic_cancel.store(true, Ordering::SeqCst);
                }
                AppEvent::OptimizeMemory => {
                    crate::vault::cleanup_partial_vault_downloads();
                    cleanup_stale_update_artifacts();
                    crate::vault::invalidate_vault_cache();
                    trim_memory();
                    log_line("manual memory trim & temp cleanup completed");
                    if let Some(ui) = &ui_window {
                        ui.push_state(&state.borrow().ui_payload());
                    }
                }
                AppEvent::CosmicDownloadProgress {
                    tier,
                    received_bytes,
                    total_bytes,
                } => {
                    let mut st = state.borrow_mut();
                    st.cosmic_state = crate::vault::CosmicPackState::Downloading {
                        tier,
                        received_bytes,
                        total_bytes,
                    };
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::CosmicDownloadCompleted {
                    tier,
                    cancelled,
                    error,
                } => {
                    let mut st = state.borrow_mut();
                    if cancelled {
                        st.cosmic_state = crate::vault::CosmicPackState::Idle;
                    } else if let Some(msg) = error {
                        log_line(&format!(
                            "cosmic download failed ({}): {}",
                            tier.as_str(),
                            msg
                        ));
                        st.cosmic_state = crate::vault::CosmicPackState::Error { message: msg };
                    } else {
                        st.cosmic_state = crate::vault::CosmicPackState::Idle;
                        crate::vault::invalidate_vault_cache();
                        if let Some(vault) = crate::vault::Vault::open_default() {
                            log_line(&format!(
                                "cosmic vault updated to {}: {} protected wallpaper(s)",
                                tier.as_str(),
                                vault.entries().len()
                            ));
                            for entry in vault.entries() {
                                let builtin_id = format!("cosmic_{}", entry.id);
                                if !st.config.wallpapers.iter().any(|w| w.id == builtin_id) {
                                    st.config.wallpapers.push(WallpaperItem {
                                        id: builtin_id,
                                        name: entry.name.clone(),
                                        path: crate::vault::vault_uri(&entry.id),
                                        kind: WallpaperKind::Video,
                                        thumb_path: None,
                                        added_at: 0,
                                    });
                                }
                            }
                            st.persist_config();
                            // Reload active vault wallpaper(s) across all monitors at the new tier.
                            st.reload_active_vault_players(&tray, ui_window.is_none());
                        }
                    }
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::SetUpdateFrequency(frequency) => {
                    let mut st = state.borrow_mut();
                    st.config.updates.auto_check = frequency;
                    st.persist_config();
                    if let Some(ui) = &ui_window {
                        ui.push_state(&st.ui_payload());
                    }
                }
                AppEvent::Quit => {
                    #[cfg(target_os = "windows")]
                    crate::platform::set_audio_reactive_active(false);
                    state.borrow_mut().flush_pending_volume(&tray);
                    crate::config::flush_async_saves();
                    ui_window = None;
                    #[cfg(target_os = "windows")]
                    state.borrow_mut().clock_overlays.clear();
                    state.borrow_mut().players.clear();
                    *control_flow = ControlFlow::Exit;
                }
            },
            Event::LoopDestroyed => {
                #[cfg(target_os = "windows")]
                crate::platform::set_audio_reactive_active(false);
                state.borrow_mut().flush_pending_volume(&tray);
                crate::config::flush_async_saves();
                #[cfg(target_os = "windows")]
                state.borrow_mut().clock_overlays.clear();
                state.borrow_mut().players.clear();
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_mon(id: &str, left: i32, width: i32, height: i32) -> MonitorInfo {
        MonitorInfo {
            id: id.to_string(),
            left,
            top: 0,
            width,
            height,
            is_primary: left == 0,
        }
    }

    fn mk_item(id: &str, path: &str, kind: WallpaperKind) -> WallpaperItem {
        WallpaperItem {
            id: id.to_string(),
            name: id.to_string(),
            path: PathBuf::from(path),
            kind,
            thumb_path: None,
            added_at: 0,
        }
    }

    #[test]
    fn volume_debounce_only_flushes_after_interval_or_explicit_save() {
        let mut deb = VolumeDebounce::default();
        let t0 = Instant::now();
        assert!(!deb.should_flush_immediately(t0, Duration::from_millis(350)));

        deb.mark_dirty();
        assert!(!deb.should_flush_immediately(t0, Duration::from_millis(350)));

        deb.mark_saved(t0);
        assert!(!deb.dirty);

        deb.mark_dirty();
        assert!(!deb
            .should_flush_immediately(t0 + Duration::from_millis(100), Duration::from_millis(350)));
        assert!(deb
            .should_flush_immediately(t0 + Duration::from_millis(400), Duration::from_millis(350)));
    }

    #[test]
    fn volume_only_patch_detection() {
        let vol_only = SettingsPatch {
            volume: Some(0.75),
            ..Default::default()
        };
        assert!(is_volume_only_patch(&vol_only));

        let mixed = SettingsPatch {
            muted: Some(false),
            ..vol_only
        };
        assert!(!is_volume_only_patch(&mixed));
    }

    #[test]
    fn recovery_tracker_caps_loops_and_resets_after_window() {
        let mut rt = RecoveryTracker::default();
        let t0 = Instant::now();
        assert!(rt.record_attempt(t0));
        assert!(rt.record_attempt(t0 + Duration::from_secs(1)));
        assert!(rt.record_attempt(t0 + Duration::from_secs(2)));
        assert!(!rt.record_attempt(t0 + Duration::from_secs(3)));
        assert!(rt.exhausted);

        // Resets automatically after RECOVERY_WINDOW
        assert!(rt.record_attempt(t0 + RECOVERY_WINDOW + Duration::from_secs(5)));
        assert!(!rt.exhausted);

        rt.reset();
        assert_eq!(rt.attempts_in_window, 0);
    }

    #[test]
    fn timer_schedule_disables_unneeded_timers() {
        let idle = compute_timer_schedule(false, 0, true, true, false);
        assert!(!idle.frame_active);
        assert!(!idle.watcher_active);

        let paused = compute_timer_schedule(true, 2, true, true, false);
        assert!(!paused.frame_active);
        assert!(paused.watcher_active);

        let no_watchers = compute_timer_schedule(false, 1, false, false, true);
        assert!(no_watchers.frame_active);
        assert_eq!(no_watchers.frame_interval_ms, 33);
        assert!(!no_watchers.watcher_active);
    }

    #[test]
    fn reconcile_preserves_unaffected_monitors_and_cleans_disconnected() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("bloom_reconcile_{now}"));
        std::fs::create_dir_all(&dir).unwrap();
        let vid_a = dir.join("a.mp4");
        let vid_b = dir.join("b.mp4");
        std::fs::write(&vid_a, b"a").unwrap();
        std::fs::write(&vid_b, b"b").unwrap();

        let mut existing = HashMap::new();
        existing.insert(
            "DISP1".into(),
            PlayerSnapshot {
                bounds: (0, 0, 1920, 1080),
                path: vid_a.clone(),
            },
        );
        existing.insert(
            "DISP2".into(),
            PlayerSnapshot {
                bounds: (1920, 0, 1920, 1080),
                path: vid_a.clone(),
            },
        );
        existing.insert(
            "DISP_GONE".into(),
            PlayerSnapshot {
                bounds: (3840, 0, 1920, 1080),
                path: vid_a.clone(),
            },
        );

        let desired = vec![
            (
                mk_mon("DISP1", 0, 1920, 1080),
                Some(mk_item("a", &vid_a.to_string_lossy(), WallpaperKind::Video)),
            ),
            (
                mk_mon("DISP2", 1920, 1920, 1080),
                Some(mk_item("b", &vid_b.to_string_lossy(), WallpaperKind::Video)),
            ),
            (
                mk_mon("DISP3", 3840, 2560, 1440),
                Some(mk_item("b", &vid_b.to_string_lossy(), WallpaperKind::Video)),
            ),
        ];

        let plan = compute_reconcile_plan(&existing, &desired, false, false);
        assert_eq!(plan.keep_ids, vec!["DISP1".to_string()]);
        assert!(plan.remove_ids.contains(&"DISP2".to_string()));
        assert!(plan.remove_ids.contains(&"DISP_GONE".to_string()));
        assert_eq!(plan.create_targets.len(), 2);

        // When force_recreate_all is true (e.g. sleep/wake or device reset), even DISP1 is recreated
        let forced = compute_reconcile_plan(&existing, &desired, false, true);
        assert!(forced.keep_ids.is_empty());
        assert!(forced.remove_ids.contains(&"DISP1".to_string()));
        assert_eq!(forced.create_targets.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_reason_priority_handles_sleep_lock_manual_fullscreen_battery() {
        let mut st = EngineState::new();
        st.config.settings.pause_on_fullscreen = true;
        st.config.settings.pause_on_battery = true;

        assert_eq!(st.effective_pause_reason(), PauseReason::None);

        st.battery_paused = true;
        assert_eq!(st.effective_pause_reason(), PauseReason::Battery);

        st.fullscreen_paused = true;
        assert_eq!(st.effective_pause_reason(), PauseReason::Fullscreen);

        st.manual_paused = true;
        assert_eq!(st.effective_pause_reason(), PauseReason::Manual);

        st.session_locked = true;
        assert_eq!(st.effective_pause_reason(), PauseReason::SessionLocked);

        st.system_suspended = true;
        assert_eq!(st.effective_pause_reason(), PauseReason::Suspended);

        st.system_suspended = false;
        assert_eq!(st.effective_pause_reason(), PauseReason::SessionLocked);
    }

    #[test]
    fn user_friendly_error_formatters_cover_media_and_import_cases() {
        assert!(format_media_error_message(1).contains("aborted"));
        assert!(format_media_error_message(2).contains("read"));
        assert!(format_media_error_message(3).contains("decode"));
        assert!(format_media_error_message(4).contains("Unsupported"));
        assert!(format_media_error_message(99).contains("bloom.log"));

        let one = summarize_skipped_imports(&[("note.txt".into(), "Skipped note".into())]);
        assert_eq!(one, "Skipped note");
        let many = summarize_skipped_imports(&[
            ("a.txt".into(), "A".into()),
            ("b.doc".into(), "B".into()),
        ]);
        assert!(many.contains("Skipped 2 unsupported"));
    }

    #[test]
    fn start_minimized_requires_tray_and_active_wallpaper() {
        assert!(!should_start_minimized(false, true, true, false, true));
        assert!(!should_start_minimized(true, true, true, false, true));
        assert!(!should_start_minimized(true, true, false, true, true));
        assert!(!should_start_minimized(true, true, true, true, false));
        assert!(should_start_minimized(false, true, true, true, true));
        assert!(should_start_minimized(true, false, true, true, true));
        assert!(!should_start_minimized(false, false, true, true, true));
    }
}
