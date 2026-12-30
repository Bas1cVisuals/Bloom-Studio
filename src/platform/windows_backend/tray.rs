use crate::platform::windows_backend::to_wide;
use crate::platform::{PlatformEvent, TrayStateSnapshot};
use anyhow::Result;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, KillTimer,
    PostMessageW, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, TrackPopupMenu, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    GWLP_USERDATA, HICON, ICONINFO, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    OBJID_WINDOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

pub const WM_TRAYICON: u32 = WM_APP + 10;
const TIMER_FRAME_ID: usize = 1;
const TIMER_WATCHER_ID: usize = 2;
const TIMER_VOLUME_SAVE_ID: usize = 3;
const TIMER_PLAYLIST_ID: usize = 4;

const CMD_OPEN: usize = 1001;
const CMD_TOGGLE_PAUSE: usize = 1002;
const CMD_TOGGLE_MUTE: usize = 1003;
const CMD_TOGGLE_STARTUP: usize = 1004;
const CMD_QUIT: usize = 1005;
const CMD_NEXT_WALLPAPER: usize = 1006;
const CMD_TOGGLE_ECO: usize = 1007;
const CMD_TOGGLE_PLAYLIST: usize = 1008;
const CMD_SCENE_BASE: usize = 2000;
const CMD_SCENE_MAX: usize = 2016;

const HK_PAUSE: i32 = 1;
const HK_NEXT: i32 = 2;
const HK_MUTE: i32 = 3;
const HK_ECO: i32 = 4;

const WTS_SESSION_LOCK_CODE: usize = 0x7;
const WTS_SESSION_UNLOCK_CODE: usize = 0x8;
const PBT_APMSUSPEND_CODE: usize = 0x0004;
const PBT_APMRESUMESUSPEND_CODE: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC_CODE: usize = 0x0012;

thread_local! {
    static HOOK_TRAY_HWND: Cell<isize> = const { Cell::new(0) };
    static LAST_HOOK_EMIT: Cell<Option<Instant>> = const { Cell::new(None) };
}

struct FramePacerState {
    active: bool,
    hz: u32,
    stop: bool,
}

struct TrayContext {
    callback: Box<dyn Fn(PlatformEvent)>,
    state_fn: Box<dyn Fn() -> TrayStateSnapshot>,
    taskbar_created_msg: u32,
    hicon: HICON,
    frame_tick_pending: Arc<AtomicBool>,
}

pub struct TrayHost {
    pub hwnd: HWND,
    hicon: HICON,
    hook_fg: HWINEVENTHOOK,
    hook_loc: HWINEVENTHOOK,
    hotkeys_enabled: bool,
    pacer: Arc<(Mutex<FramePacerState>, Condvar)>,
    frame_tick_pending: Arc<AtomicBool>,
    pacer_thread: Option<std::thread::JoinHandle<()>>,
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        if id_object != OBJID_WINDOW.0 || id_child != 0 {
            return;
        }
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg != hwnd {
            return;
        }
        // Coalesce drag/resize storms into ~12 Hz fullscreen rechecks.
        let now = Instant::now();
        let should_skip = LAST_HOOK_EMIT.with(|cell| {
            let skip = cell
                .get()
                .is_some_and(|prev| now.duration_since(prev) < Duration::from_millis(80));
            if !skip {
                cell.set(Some(now));
            }
            skip
        });
        if should_skip {
            return;
        }
    }

    let raw_tray = HOOK_TRAY_HWND.with(Cell::get);
    if raw_tray == 0 {
        return;
    }
    let tray_hwnd = HWND(raw_tray as *mut _);
    let _ = PostMessageW(tray_hwnd, WM_APP + 11, WPARAM(0), LPARAM(0));
}

const WM_FULLSCREEN_HOOK: u32 = WM_APP + 11;
const WM_HIGH_RES_FRAME_TICK: u32 = WM_APP + 12;

fn spawn_frame_pacer(
    hwnd_raw: isize,
    pacer: Arc<(Mutex<FramePacerState>, Condvar)>,
    tick_pending: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        // High-resolution waitable timer (~0.5 ms accuracy on Win10 1803+/11 without global timeBeginPeriod).
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .or_else(|_| {
                CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0)
            })
            .ok()
            .filter(|h| !h.is_invalid() && !h.0.is_null())
        };

        let mut active_hz = 0u32;
        let mut next_deadline = Instant::now();

        loop {
            let hz = {
                let (lock, cv) = &*pacer;
                let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !st.stop && (!st.active || st.hz <= 33) {
                    active_hz = 0;
                    st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                if st.stop {
                    break;
                }
                st.hz.clamp(34, 120)
            };

            let period = Duration::from_nanos(1_000_000_000u64 / hz as u64);
            let now = Instant::now();
            if hz != active_hz || now >= next_deadline {
                active_hz = hz;
                next_deadline = now + period;
            }

            let rem = next_deadline.saturating_duration_since(now);
            if !rem.is_zero() {
                if let Some(h) = timer {
                    let due_100ns = -((rem.as_nanos() / 100).max(1) as i64);
                    unsafe {
                        if SetWaitableTimer(h, &due_100ns, 0, None, None, false).is_ok() {
                            let _ = WaitForSingleObject(h, 250);
                        } else {
                            std::thread::sleep(rem.min(Duration::from_millis(16)));
                        }
                    }
                } else {
                    std::thread::sleep(rem.min(Duration::from_millis(16)));
                }
            }
            next_deadline += period;

            let still_active = {
                let st = pacer.0.lock().unwrap_or_else(|e| e.into_inner());
                !st.stop && st.active && st.hz > 33
            };
            if still_active && !tick_pending.swap(true, Ordering::AcqRel) {
                let ok = unsafe {
                    PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_HIGH_RES_FRAME_TICK,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
                if ok.is_err() {
                    tick_pending.store(false, Ordering::Release);
                }
            }
        }

        if let Some(h) = timer {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    })
}

impl TrayHost {
    pub fn new(
        callback: impl Fn(PlatformEvent) + 'static,
        state_fn: impl Fn() -> TrayStateSnapshot + 'static,
    ) -> Result<Self> {
        let hicon = create_aurapaper_icon();
        let taskbar_created_msg =
            unsafe { RegisterWindowMessageW(PCWSTR(to_wide("TaskbarCreated").as_ptr())) };
        let frame_tick_pending = Arc::new(AtomicBool::new(false));
        let pacer = Arc::new((
            Mutex::new(FramePacerState {
                active: false,
                hz: 0,
                stop: false,
            }),
            Condvar::new(),
        ));

        let ctx = Box::new(TrayContext {
            callback: Box::new(callback),
            state_fn: Box::new(state_fn),
            taskbar_created_msg,
            hicon,
            frame_tick_pending: Arc::clone(&frame_tick_pending),
        });
        let ctx_ptr = Box::into_raw(ctx);

        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
            let cls = to_wide("AurapaperTrayWindow");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let title = to_wide("Bloom Live Wallpaper Studio Tray");
            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                0,
                0,
                None,
                None,
                hinstance,
                None,
            )?;

            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
            let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
            add_tray_icon(hwnd, hicon, "Bloom Live Wallpaper Studio");

            HOOK_TRAY_HWND.with(|c| c.set(hwnd.0 as isize));
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let hook_fg = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                flags,
            );
            let hook_loc = SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(win_event_proc),
                0,
                0,
                flags,
            );

            let pacer_thread = Some(spawn_frame_pacer(
                hwnd.0 as isize,
                Arc::clone(&pacer),
                Arc::clone(&frame_tick_pending),
            ));

            Ok(Self {
                hwnd,
                hicon,
                hook_fg,
                hook_loc,
                hotkeys_enabled: false,
                pacer,
                frame_tick_pending,
                pacer_thread,
            })
        }
    }

    /// Configures frame pacing: uses the drift-compensated high-res waitable timer thread
    /// for 34–240 Hz interactive GPU rendering, low-power `SetTimer` for ≤33 Hz (Eco/clock),
    /// and parks completely at 0% CPU when `active == false`.
    pub fn set_frame_hz(&self, active: bool, hz: u32) {
        if !active {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_FRAME_ID);
            }
            {
                let mut st = self.pacer.0.lock().unwrap_or_else(|e| e.into_inner());
                st.active = false;
                st.hz = 0;
            }
            self.frame_tick_pending.store(false, Ordering::Release);
            self.pacer.1.notify_all();
            return;
        }
        let hz = hz.clamp(1, 120);
        if hz <= 33 {
            {
                let mut st = self.pacer.0.lock().unwrap_or_else(|e| e.into_inner());
                st.active = false;
                st.hz = 0;
            }
            self.frame_tick_pending.store(false, Ordering::Release);
            self.pacer.1.notify_all();
            let interval_ms = (1000 / hz).max(30);
            unsafe {
                SetTimer(self.hwnd, TIMER_FRAME_ID, interval_ms, None);
            }
        } else {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_FRAME_ID);
            }
            {
                let mut st = self.pacer.0.lock().unwrap_or_else(|e| e.into_inner());
                st.active = true;
                st.hz = hz;
            }
            self.pacer.1.notify_all();
        }
    }

    pub fn set_watcher_timer(&self, active: bool) {
        unsafe {
            if active {
                // SetWinEventHook handles instant foreground/resize changes; this low-rate timer
                // covers battery state and D3D notification transitions with negligible wakeups.
                SetTimer(self.hwnd, TIMER_WATCHER_ID, 2000, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_WATCHER_ID);
            }
        }
    }

    pub fn set_volume_save_timer(&self, active: bool) {
        unsafe {
            if active {
                SetTimer(self.hwnd, TIMER_VOLUME_SAVE_ID, 350, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_VOLUME_SAVE_ID);
            }
        }
    }

    pub fn set_playlist_timer(&self, active: bool) {
        unsafe {
            if active {
                SetTimer(self.hwnd, TIMER_PLAYLIST_ID, 60_000, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_PLAYLIST_ID);
            }
        }
    }

    pub fn set_global_hotkeys(&mut self, enabled: bool) {
        if self.hotkeys_enabled == enabled {
            return;
        }
        unsafe {
            if enabled {
                let mods = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
                let _ = RegisterHotKey(self.hwnd, HK_PAUSE, mods, b'P' as u32);
                let _ = RegisterHotKey(self.hwnd, HK_NEXT, mods, b'N' as u32);
                let _ = RegisterHotKey(self.hwnd, HK_MUTE, mods, b'M' as u32);
                let _ = RegisterHotKey(self.hwnd, HK_ECO, mods, b'E' as u32);
            } else {
                for id in [HK_PAUSE, HK_NEXT, HK_MUTE, HK_ECO] {
                    let _ = UnregisterHotKey(self.hwnd, id);
                }
            }
        }
        self.hotkeys_enabled = enabled;
    }

    pub fn update_tooltip(&self, tip: &str) {
        unsafe {
            let mut nid = build_nid(self.hwnd, self.hicon, tip);
            nid.uFlags = NIF_TIP;
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        {
            let mut st = self.pacer.0.lock().unwrap_or_else(|e| e.into_inner());
            st.stop = true;
            st.active = false;
        }
        self.pacer.1.notify_all();
        if let Some(j) = self.pacer_thread.take() {
            let _ = j.join();
        }
        unsafe {
            self.set_global_hotkeys(false);
            HOOK_TRAY_HWND.with(|c| c.set(0));
            if !self.hook_fg.0.is_null() {
                let _ = UnhookWinEvent(self.hook_fg);
            }
            if !self.hook_loc.0.is_null() {
                let _ = UnhookWinEvent(self.hook_loc);
            }
            let _ = KillTimer(self.hwnd, TIMER_FRAME_ID);
            let _ = KillTimer(self.hwnd, TIMER_WATCHER_ID);
            let _ = KillTimer(self.hwnd, TIMER_VOLUME_SAVE_ID);
            let _ = KillTimer(self.hwnd, TIMER_PLAYLIST_ID);
            let _ = WTSUnRegisterSessionNotification(self.hwnd);

            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);

            let ctx_ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut TrayContext;
            if !ctx_ptr.is_null() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ctx_ptr));
            }
            let _ = DestroyWindow(self.hwnd);
            if !self.hicon.0.is_null() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

unsafe fn build_nid(hwnd: HWND, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAYICON,
        hIcon: hicon,
        ..Default::default()
    };
    let wide = to_wide(tip);
    let n = wide.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&wide[..n]);
    nid
}

unsafe fn add_tray_icon(hwnd: HWND, hicon: HICON, tip: &str) {
    let nid = build_nid(hwnd, hicon, tip);
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayContext;
    if !ctx_ptr.is_null() {
        let ctx = &*ctx_ptr;

        if msg == ctx.taskbar_created_msg && ctx.taskbar_created_msg != 0 {
            add_tray_icon(hwnd, ctx.hicon, "Bloom Live Wallpaper Studio");
            (ctx.callback)(PlatformEvent::TaskbarCreated);
            return LRESULT(0);
        }

        match msg {
            WM_FULLSCREEN_HOOK => {
                (ctx.callback)(PlatformEvent::FullscreenChanged);
                return LRESULT(0);
            }
            WM_HIGH_RES_FRAME_TICK => {
                ctx.frame_tick_pending.store(false, Ordering::Release);
                (ctx.callback)(PlatformEvent::FrameTick);
                return LRESULT(0);
            }
            WM_HOTKEY => {
                match wparam.0 as i32 {
                    HK_PAUSE => (ctx.callback)(PlatformEvent::TogglePause),
                    HK_NEXT => (ctx.callback)(PlatformEvent::NextWallpaper),
                    HK_MUTE => (ctx.callback)(PlatformEvent::ToggleMute),
                    HK_ECO => (ctx.callback)(PlatformEvent::ToggleEco),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                if wparam.0 == TIMER_FRAME_ID {
                    (ctx.callback)(PlatformEvent::FrameTick);
                } else if wparam.0 == TIMER_WATCHER_ID {
                    (ctx.callback)(PlatformEvent::WatcherTick);
                } else if wparam.0 == TIMER_VOLUME_SAVE_ID {
                    let _ = KillTimer(hwnd, TIMER_VOLUME_SAVE_ID);
                    (ctx.callback)(PlatformEvent::VolumeSaveTick);
                } else if wparam.0 == TIMER_PLAYLIST_ID {
                    (ctx.callback)(PlatformEvent::PlaylistTick);
                }
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE => {
                (ctx.callback)(PlatformEvent::DisplayChanged);
                return LRESULT(0);
            }
            WM_WTSSESSION_CHANGE => {
                if wparam.0 == WTS_SESSION_LOCK_CODE {
                    (ctx.callback)(PlatformEvent::SessionLocked(true));
                } else if wparam.0 == WTS_SESSION_UNLOCK_CODE {
                    (ctx.callback)(PlatformEvent::SessionLocked(false));
                }
                return LRESULT(0);
            }
            WM_POWERBROADCAST => {
                if wparam.0 == PBT_APMSUSPEND_CODE {
                    (ctx.callback)(PlatformEvent::PowerSuspend);
                } else if wparam.0 == PBT_APMRESUMEAUTOMATIC_CODE
                    || wparam.0 == PBT_APMRESUMESUSPEND_CODE
                {
                    (ctx.callback)(PlatformEvent::PowerResume);
                }
                return LRESULT(1);
            }
            WM_TRAYICON => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                if mouse_msg == WM_LBUTTONUP || mouse_msg == WM_LBUTTONDBLCLK {
                    (ctx.callback)(PlatformEvent::OpenUi);
                } else if mouse_msg == WM_RBUTTONUP {
                    show_context_menu(hwnd, ctx);
                }
                return LRESULT(0);
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                match id {
                    CMD_OPEN => (ctx.callback)(PlatformEvent::OpenUi),
                    CMD_TOGGLE_PAUSE => (ctx.callback)(PlatformEvent::TogglePause),
                    CMD_TOGGLE_MUTE => (ctx.callback)(PlatformEvent::ToggleMute),
                    CMD_NEXT_WALLPAPER => (ctx.callback)(PlatformEvent::NextWallpaper),
                    CMD_TOGGLE_ECO => (ctx.callback)(PlatformEvent::ToggleEco),
                    CMD_TOGGLE_PLAYLIST => (ctx.callback)(PlatformEvent::TogglePlaylist),
                    CMD_TOGGLE_STARTUP => (ctx.callback)(PlatformEvent::ToggleStartup),
                    CMD_QUIT => (ctx.callback)(PlatformEvent::Quit),
                    CMD_SCENE_BASE..CMD_SCENE_MAX => {
                        (ctx.callback)(PlatformEvent::ApplySceneIdx(id - CMD_SCENE_BASE));
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                return LRESULT(0);
            }
            _ => {}
        }
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_context_menu(hwnd: HWND, ctx: &TrayContext) {
    let snap = (ctx.state_fn)();
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };

    let open_txt = to_wide("Open Bloom Studio");
    let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, PCWSTR(open_txt.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

    if snap.has_live {
        let pause_txt = to_wide(if snap.paused {
            "Resume Live Wallpaper"
        } else {
            "Pause Live Wallpaper"
        });
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_TOGGLE_PAUSE,
            PCWSTR(pause_txt.as_ptr()),
        );

        let mute_txt = to_wide("Mute Audio");
        let mute_flags = MF_STRING | if snap.muted { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, mute_flags, CMD_TOGGLE_MUTE, PCWSTR(mute_txt.as_ptr()));
    }

    let next_txt = to_wide("Next Wallpaper");
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        CMD_NEXT_WALLPAPER,
        PCWSTR(next_txt.as_ptr()),
    );

    let eco_txt = to_wide("Eco Mode (30 FPS)");
    let eco_flags = MF_STRING | if snap.eco { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(menu, eco_flags, CMD_TOGGLE_ECO, PCWSTR(eco_txt.as_ptr()));

    let rot_txt = to_wide("Auto-Rotate Playlist");
    let rot_flags = MF_STRING
        | if snap.playlist_enabled {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
    let _ = AppendMenuW(
        menu,
        rot_flags,
        CMD_TOGGLE_PLAYLIST,
        PCWSTR(rot_txt.as_ptr()),
    );

    if !snap.scenes.is_empty() {
        if let Ok(sub) = CreatePopupMenu() {
            for (idx, sc) in snap.scenes.iter().take(CMD_SCENE_MAX - CMD_SCENE_BASE).enumerate() {
                let s_txt = to_wide(&sc.name);
                let flags = MF_STRING | if sc.active { MF_CHECKED } else { MF_UNCHECKED };
                let _ = AppendMenuW(sub, flags, CMD_SCENE_BASE + idx, PCWSTR(s_txt.as_ptr()));
            }
            let scenes_lbl = to_wide("Scenes");
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                sub.0 as usize,
                PCWSTR(scenes_lbl.as_ptr()),
            );
        }
    }

    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

    let startup_txt = to_wide("Launch on Windows Startup");
    let startup_flags = MF_STRING
        | if snap.startup {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
    let _ = AppendMenuW(
        menu,
        startup_flags,
        CMD_TOGGLE_STARTUP,
        PCWSTR(startup_txt.as_ptr()),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

    let quit_txt = to_wide("Quit Bloom Studio");
    let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_txt.as_ptr()));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);

    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    if cmd.0 > 0 {
        let _ = PostMessageW(hwnd, WM_COMMAND, WPARAM(cmd.0 as usize), LPARAM(0));
    }
    let _ = DestroyMenu(menu);
}

pub fn generate_icon_rgba(size: i32) -> Vec<u8> {
    let target = size.max(16) as u32;
    let bytes = include_bytes!("../../ui/logo.png");
    if let Ok(img) = image::load_from_memory(bytes) {
        let resized = img
            .resize_exact(target, target, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        return resized.into_raw();
    }
    vec![0u8; (target * target * 4) as usize]
}

fn create_aurapaper_icon() -> HICON {
    const SIZE: i32 = 32;
    let rgba = generate_icon_rgba(SIZE);
    let mut pixels = vec![0u32; (SIZE * SIZE) as usize];
    for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        pixels[i] = ((px[3] as u32) << 24)
            | ((px[0] as u32) << 16)
            | ((px[1] as u32) << 8)
            | (px[2] as u32);
    }

    unsafe {
        let hdc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc);
            return HICON::default();
        };

        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(
                pixels.as_ptr() as *const u8,
                bits as *mut u8,
                pixels.len() * 4,
            );
        }

        let mask = vec![0u8; ((SIZE * SIZE) / 8) as usize];
        let hbm_mask = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask.as_ptr() as *const _));

        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();

        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        let _ = DeleteDC(hdc);
        icon
    }
}
