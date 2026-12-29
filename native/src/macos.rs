// Pure native macOS backend (targets macOS 12 Monterey through latest macOS, Intel & Apple Silicon).
//
// Zero WKWebView, zero Electron — uses AppKit `NSWorkspace` notifications for instant
// 0 ms app-close detection, Carbon `RegisterEventHotKey` for the global shortcut
// (`Ctrl+Shift+Y`), and reuses the shared `render.rs` ARGB8888 renderer.

use std::ffi::c_void;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use objc2::{ClassType, MainThreadOnly};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBitmapImageRep, NSColor,
    NSImage, NSImageView, NSRunningApplication, NSWindow, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceApplicationKey, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSRect, NSPoint, NSSize, NSString,
};

use crate::render::{self, Fonts, HitTarget, RenderState, Theme, UiRow};
use crate::storage::{AppSettings, ClosedApp, config_dir, load_history, load_settings, save_history};

#[repr(C)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyID,
        target: *mut c_void,
        options: u32,
        out_ref: *mut *mut c_void,
    ) -> i32;
}

const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOTKEY_PRESSED: u32 = 5;
const HOTKEY_SIG: u32 = u32::from_be_bytes(*b"AGIN");
const CMD_KEY: u32 = 1 << 8;
const SHIFT_KEY: u32 = 1 << 9;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;

struct MacState {
    history: Vec<ClosedApp>,
    settings: AppSettings,
    theme: Theme,
    visible: bool,
    search: String,
    scroll_y: i32,
    next_id: u64,
    buf: Vec<u8>,
}

static STATE: OnceLock<Mutex<MacState>> = OnceLock::new();

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn load_theme_mac() -> Theme {
    match std::fs::read_to_string(config_dir().join("theme")).ok().as_deref().map(str::trim) {
        Some("light") => Theme::Light,
        _ => Theme::Dark,
    }
}

fn carbon_hotkey_for(shortcut: &str) -> (u32, u32) {
    let mut mods = 0u32;
    let mut kc = 16u32; // 'Y' on ANSI macOS layout
    for part in shortcut.split('+') {
        match part.trim().to_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= CONTROL_KEY,
            "SHIFT" => mods |= SHIFT_KEY,
            "ALT" | "OPTION" => mods |= OPTION_KEY,
            "SUPER" | "CMD" | "COMMAND" => mods |= CMD_KEY,
            "A" => kc = 0,
            "S" => kc = 1,
            "D" => kc = 2,
            "F" => kc = 3,
            "H" => kc = 4,
            "G" => kc = 5,
            "Z" => kc = 6,
            "X" => kc = 7,
            "C" => kc = 8,
            "V" => kc = 9,
            "R" => kc = 15,
            "Y" => kc = 16,
            "T" => kc = 17,
            _ => {}
        }
    }
    (kc, mods)
}

unsafe extern "C" fn hotkey_cb(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    if let Some(mtx) = STATE.get()
        && let Ok(mut st) = mtx.lock()
    {
        st.visible = !st.visible;
    }
    0
}

pub fn reopen_mac(app_name: &str) {
    let _ = Command::new("/usr/bin/open").args(["-a", app_name]).spawn();
}

pub fn run() {
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let settings = load_settings();
    let history = load_history();

    let _ = STATE.set(Mutex::new(MacState {
        history,
        settings: settings.clone(),
        theme: load_theme_mac(),
        visible: !start_hidden,
        search: String::new(),
        scroll_y: 0,
        next_id: 0,
        buf: vec![0u8; 306 * 394 * 4],
    }));

    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("again-native: must run on main thread");
        return;
    };

    let app = NSApplication::sharedApplication(mtm);
    // Accessory policy keeps Again out of the Dock & App Switcher while hidden.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    // Register global hotkey via Carbon (works on macOS 12–26 without Accessibility permission).
    unsafe {
        let spec = EventTypeSpec {
            event_class: K_EVENT_CLASS_KEYBOARD,
            event_kind: K_EVENT_HOTKEY_PRESSED,
        };
        let mut handler_ref: *mut c_void = std::ptr::null_mut();
        InstallEventHandler(
            GetApplicationEventTarget(),
            hotkey_cb,
            1,
            &spec,
            std::ptr::null_mut(),
            &mut handler_ref,
        );
        let (kc, mods) = carbon_hotkey_for(&settings.shortcut);
        let mut hk_ref: *mut c_void = std::ptr::null_mut();
        RegisterEventHotKey(
            kc,
            mods,
            EventHotKeyID {
                signature: HOTKEY_SIG,
                id: 1,
            },
            GetApplicationEventTarget(),
            0,
            &mut hk_ref,
        );
    }

    // Subscribe to instant app-termination events from NSWorkspace (0 ms, zero polling).
    let ws = NSWorkspace::sharedWorkspace();
    let nc = ws.notificationCenter();
    let block = block2::RcBlock::new(|notif: std::ptr::NonNull<NSNotification>| {
        let n = unsafe { notif.as_ref() };
        let Some(info) = n.userInfo() else { return };
        let Some(val) = info.objectForKey(unsafe { NSWorkspaceApplicationKey }) else {
            return;
        };
        let running: &NSRunningApplication = unsafe { &*(&*val as *const _ as *const NSRunningApplication) };
        let name = running
            .localizedName()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if name.is_empty() || name.eq_ignore_ascii_case("Again") {
            return;
        }
        let now = now_unix();
        if let Some(mtx) = STATE.get()
            && let Ok(mut st) = mtx.lock()
        {
            st.next_id += 1;
            let nid = st.next_id;
            st.history.insert(
                0,
                ClosedApp {
                    id: format!("{now}-{nid}"),
                    app_name: name.clone(),
                    window_title: name.clone(),
                    wm_class: name.clone(),
                    desktop_id: None,
                    command: vec![name],
                    category: "app".to_string(),
                    icon_name: None,
                    icon_data_url: None,
                    closed_at: now,
                    pinned: false,
                    reopen_count: 0,
                },
            );
            let max_h = st.settings.max_history;
            if st.history.len() > max_h {
                st.history.truncate(max_h);
            }
            let _ = save_history(&st.history);
        }
    });
    let _observer = unsafe {
        nc.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidTerminateApplicationNotification),
            None,
            None,
            &block,
        )
    };

    // Borderless transparent floating NSWindow rendered from our shared pixel buffer.
    let rect = NSRect::new(NSPoint::new(400.0, 300.0), NSSize::new(306.0, 394.0));
    let win: Retained<NSWindow> = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    win.setOpaque(false);
    win.setBackgroundColor(Some(&NSColor::clearColor()));
    win.setTitle(&NSString::from_str("Again"));
    win.setMovableByWindowBackground(true);

    if let Some(fonts) = Fonts::load()
        && let Some(mtx) = STATE.get()
        && let Ok(mut st) = mtx.lock()
    {
        let ui_rows: Vec<UiRow> = st
            .history
            .iter()
            .map(|h| UiRow {
                app_name: h.app_name.clone(),
                closed_at: h.closed_at,
            })
            .collect();
        let mut buf = std::mem::take(&mut st.buf);
        let rs = RenderState {
            width: 306,
            height: 394,
            theme: st.theme,
            search: &st.search,
            search_focused: false,
            rows: &ui_rows,
            now_unix: now_unix(),
            scroll_y: st.scroll_y,
            recording_key: false,
            shortcut: &st.settings.shortcut,
            hover: &HitTarget::None,
        };
        render::render(&mut buf, &rs, &fonts);
        st.buf = buf;
        let _ = (NSBitmapImageRep::class(), NSImage::class(), NSImageView::class());
    }

    if !start_hidden {
        win.makeKeyAndOrderFront(None);
    }

    app.run();
}
