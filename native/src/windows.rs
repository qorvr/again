// Pure Win32 native client for Windows 8, 8.1, 10, and 11 (x86_64 & ARM64).
//
// Zero WebView2, zero Electron, zero heavy frameworks (~1.5–3 MB RAM).
// Renders our exact shared `render.rs` ARGB8888 pixel buffer via `UpdateLayeredWindow`
// for crisp per-pixel alpha transparency, registers the global hotkey via
// `RegisterHotKey`, tracks closed apps via `EnumWindows` + `QueryFullProcessImageNameW`,
// and reopens apps with `ShellExecuteW`.

use std::collections::HashMap;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{
    COLORREF, GetLastError, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, ReleaseCapture,
    UnregisterHotKey, VK_BACK, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetMessageW, GetSystemMetrics,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, KillTimer,
    MSG, PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW,
    SW_SHOWNORMAL, SendMessageW, SetTimer, ShowWindow, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::render::{self, Fonts, HitTarget, RenderState, Theme, UiRow};
use crate::storage::{AppSettings, ClosedApp, config_dir, load_history, load_settings, save_history, save_settings};

const HOTKEY_ID: i32 = 1;
const TIMER_POLL_ID: usize = 1;
const TIMER_CLOCK_ID: usize = 2;
const ERROR_ALREADY_EXISTS: u32 = 183;

#[derive(Clone)]
struct WinEntry {
    exe_path: String,
    app_name: String,
    title: String,
}

struct WinState {
    hwnd: isize,
    visible: bool,
    width: i32,
    height: i32,
    theme: Theme,
    fonts: Option<Fonts>,
    buf: Vec<u8>,
    search: String,
    search_focused: bool,
    scroll_y: i32,
    recording_key: bool,
    hover: HitTarget,
    last_click: Option<(usize, Instant)>,
    history: Vec<ClosedApp>,
    settings: AppSettings,
    active_map: HashMap<isize, WinEntry>,
    next_id: u64,
}

static STATE: OnceLock<Mutex<WinState>> = OnceLock::new();

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn parse_shortcut_win(shortcut: &str) -> (u32, u32) {
    let mut mods: u32 = MOD_NOREPEAT;
    let mut vk: u32 = 0x59; // 'Y'
    for part in shortcut.split('+') {
        let p = part.trim().to_uppercase();
        match p.as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "SHIFT" => mods |= MOD_SHIFT,
            "ALT" => mods |= MOD_ALT,
            "SUPER" | "WIN" | "META" => mods |= MOD_WIN,
            s if s.len() == 1 => {
                let b = s.as_bytes()[0];
                if b.is_ascii_alphanumeric() {
                    vk = b as u32;
                }
            }
            "SPACE" => vk = 0x20,
            s if s.starts_with('F') => {
                if let Ok(n) = s[1..].parse::<u32>()
                    && (1..=12).contains(&n)
                {
                    vk = 0x6f + n;
                }
            }
            _ => {}
        }
    }
    (mods, vk)
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut title_buf = vec![0u16; (len + 1) as usize];
        let n = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let title = String::from_utf16_lossy(&title_buf[..n as usize]);
        if title.is_empty() || title == "Program Manager" || title == "Again" {
            return 1;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return 1;
        }
        let proc_h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_h.is_null() {
            return 1;
        }
        let mut path_buf = [0u16; 1024];
        let mut path_len = path_buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_h, 0, path_buf.as_mut_ptr(), &mut path_len);
        windows_sys::Win32::Foundation::CloseHandle(proc_h);
        if ok == 0 || path_len == 0 {
            return 1;
        }
        let exe_path = String::from_utf16_lossy(&path_buf[..path_len as usize]);
        let app_name = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("App")
            .to_string();
        let lower = app_name.to_lowercase();
        if matches!(
            lower.as_str(),
            "applicationframehost" | "textinputhost" | "searchhost" | "shellexperiencehost" | "again"
        ) {
            return 1;
        }

        let map = &mut *(lparam as *mut HashMap<isize, WinEntry>);
        map.insert(
            hwnd as isize,
            WinEntry {
                exe_path,
                app_name,
                title,
            },
        );
        1
    }
}

fn scan_windows() -> HashMap<isize, WinEntry> {
    let mut map: HashMap<isize, WinEntry> = HashMap::new();
    unsafe {
        EnumWindows(Some(enum_proc), &mut map as *mut _ as LPARAM);
    }
    map
}

fn filtered_rows(st: &WinState) -> Vec<(String, UiRow)> {
    let q = st.search.trim().to_lowercase();
    st.history
        .iter()
        .filter(|h| q.is_empty() || h.app_name.to_lowercase().contains(&q) || h.window_title.to_lowercase().contains(&q))
        .map(|h| {
            (
                h.id.clone(),
                UiRow {
                    app_name: h.app_name.clone(),
                    closed_at: h.closed_at,
                },
            )
        })
        .collect()
}

fn paint_layered(st: &mut WinState) {
    if !st.visible {
        return;
    }
    if st.fonts.is_none() {
        st.fonts = Fonts::load();
    }
    let Some(ref fonts) = st.fonts else { return };
    let need = (st.width as usize) * (st.height as usize) * 4;
    if st.buf.len() != need {
        st.buf.resize(need, 0);
    }
    let rows_meta = filtered_rows(st);
    let ui_rows: Vec<UiRow> = rows_meta.iter().map(|(_, r)| r.clone()).collect();
    let rs = RenderState {
        width: st.width,
        height: st.height,
        theme: st.theme,
        search: &st.search,
        search_focused: st.search_focused,
        rows: &ui_rows,
        now_unix: now_unix(),
        scroll_y: st.scroll_y,
        recording_key: st.recording_key,
        shortcut: &st.settings.shortcut,
        hover: &st.hover,
    };
    render::render(&mut st.buf, &rs, fonts);

    unsafe {
        let screen_dc = GetDC(null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: st.width,
                biHeight: -st.height, // top-down DIB matches render.rs
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [windows_sys::Win32::Graphics::Gdi::RGBQUAD {
                rgbBlue: 0,
                rgbGreen: 0,
                rgbRed: 0,
                rgbReserved: 0,
            }],
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(st.buf.as_ptr(), bits as *mut u8, st.buf.len());
            let old = SelectObject(mem_dc, bmp as _);
            let sz = SIZE {
                cx: st.width,
                cy: st.height,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(st.hwnd as HWND, screen_dc, null(), &sz, mem_dc, &src, 0 as COLORREF, &blend, ULW_ALPHA);
            SelectObject(mem_dc, old);
            DeleteObject(bmp as _);
        }
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
    }
}

fn reopen_index(st: &mut WinState, idx: usize) {
    let rows = filtered_rows(st);
    let Some((id, _)) = rows.get(idx).cloned() else { return };
    let Some(item) = st.history.iter().find(|h| h.id == id).cloned() else { return };
    let Some(exe) = item.command.first() else { return };
    let op = to_wide("open");
    let file = to_wide(exe);
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
    if let Some(h) = st.history.iter_mut().find(|h| h.id == id) {
        h.reopen_count = h.reopen_count.saturating_add(1);
    }
    let _ = save_history(&st.history);
    if st.settings.auto_hide_on_reopen {
        st.visible = false;
        unsafe { ShowWindow(st.hwnd as HWND, SW_HIDE) };
    }
}

fn load_theme_win() -> Theme {
    match std::fs::read_to_string(config_dir().join("theme")).ok().as_deref().map(str::trim) {
        Some("light") => Theme::Light,
        _ => Theme::Dark,
    }
}

fn save_theme_win(theme: Theme) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("theme"), if theme == Theme::Light { "light" } else { "dark" });
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(mtx) = STATE.get() else {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        WM_HOTKEY if wparam as i32 == HOTKEY_ID => {
            if let Ok(mut st) = mtx.lock() {
                st.visible = !st.visible;
                st.search_focused = false;
                st.recording_key = false;
                if st.visible {
                    unsafe { ShowWindow(hwnd, SW_SHOW) };
                    paint_layered(&mut st);
                } else {
                    st.fonts.take();
                    unsafe { ShowWindow(hwnd, SW_HIDE) };
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_POLL_ID => {
            if let Ok(mut st) = mtx.lock() {
                let next = scan_windows();
                let prev = std::mem::replace(&mut st.active_map, next);
                let now = now_unix();
                let mut dirty = false;
                for (k, entry) in &prev {
                    if !st.active_map.contains_key(k) {
                        let dup = st.history.iter().take(6).any(|h| {
                            h.app_name.eq_ignore_ascii_case(&entry.app_name) && now.saturating_sub(h.closed_at) <= 3
                        });
                        if !dup {
                            st.next_id += 1;
                            let nid = st.next_id;
                            st.history.insert(
                                0,
                                ClosedApp {
                                    id: format!("{now}-{nid}"),
                                    app_name: entry.app_name.clone(),
                                    window_title: entry.title.clone(),
                                    wm_class: entry.app_name.clone(),
                                    desktop_id: None,
                                    command: vec![entry.exe_path.clone()],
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
                            dirty = true;
                        }
                    }
                }
                if dirty {
                    let _ = save_history(&st.history);
                    if st.visible {
                        paint_layered(&mut st);
                    }
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_CLOCK_ID => {
            if let Ok(mut st) = mtx.lock()
                && st.visible
            {
                paint_layered(&mut st);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xffff) as i16 as f64;
            let y = ((lparam >> 16) & 0xffff) as i16 as f64;
            if let Ok(mut st) = mtx.lock() {
                let rows_meta = filtered_rows(&st);
                let ui_rows: Vec<UiRow> = rows_meta.iter().map(|(_, r)| r.clone()).collect();
                let rs = RenderState {
                    width: st.width,
                    height: st.height,
                    theme: st.theme,
                    search: &st.search,
                    search_focused: st.search_focused,
                    rows: &ui_rows,
                    now_unix: now_unix(),
                    scroll_y: st.scroll_y,
                    recording_key: st.recording_key,
                    shortcut: &st.settings.shortcut,
                    hover: &st.hover,
                };
                let next = render::hit_test(&rs, x, y);
                if next != st.hover {
                    st.hover = next;
                    paint_layered(&mut st);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16;
            if let Ok(mut st) = mtx.lock() {
                let rows = filtered_rows(&st);
                let max_s = render::max_scroll(st.height, rows.len());
                st.scroll_y = (st.scroll_y - (delta as i32) / 4).clamp(0, max_s);
                paint_layered(&mut st);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xffff) as i16 as f64;
            let y = ((lparam >> 16) & 0xffff) as i16 as f64;
            if let Ok(mut st) = mtx.lock() {
                let rows_meta = filtered_rows(&st);
                let ui_rows: Vec<UiRow> = rows_meta.iter().map(|(_, r)| r.clone()).collect();
                let rs = RenderState {
                    width: st.width,
                    height: st.height,
                    theme: st.theme,
                    search: &st.search,
                    search_focused: st.search_focused,
                    rows: &ui_rows,
                    now_unix: now_unix(),
                    scroll_y: st.scroll_y,
                    recording_key: st.recording_key,
                    shortcut: &st.settings.shortcut,
                    hover: &st.hover,
                };
                let hit = render::hit_test(&rs, x, y);
                st.search_focused = matches!(hit, HitTarget::SearchBox);
                match hit {
                    HitTarget::DragTitle => unsafe {
                        ReleaseCapture();
                        SendMessageW(hwnd, WM_NCLBUTTONDOWN, 2 /* HTCAPTION */, 0);
                    },
                    HitTarget::CloseBtn | HitTarget::MinimizeBtn => {
                        st.visible = false;
                        st.fonts.take();
                        unsafe { ShowWindow(hwnd, SW_HIDE) };
                    }
                    HitTarget::OpenBtn(idx) => reopen_index(&mut st, idx),
                    HitTarget::Row(idx) => {
                        let now = Instant::now();
                        let dbl = matches!(st.last_click, Some((pi, t)) if pi == idx && now.duration_since(t).as_millis() < 380);
                        st.last_click = Some((idx, now));
                        if dbl {
                            reopen_index(&mut st, idx);
                        }
                    }
                    HitTarget::FooterKey => st.recording_key = true,
                    HitTarget::FooterCancelRecord => st.recording_key = false,
                    HitTarget::FooterTheme => {
                        st.theme = st.theme.toggle();
                        save_theme_win(st.theme);
                    }
                    _ => {}
                }
                paint_layered(&mut st);
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if let Ok(mut st) = mtx.lock() {
                if vk == VK_ESCAPE {
                    if st.recording_key {
                        st.recording_key = false;
                    } else if st.search_focused && !st.search.is_empty() {
                        st.search.clear();
                    } else if st.search_focused {
                        st.search_focused = false;
                    } else {
                        st.visible = false;
                        st.fonts.take();
                        unsafe { ShowWindow(hwnd, SW_HIDE) };
                    }
                    paint_layered(&mut st);
                    return 0;
                }
                if st.recording_key {
                    if (0x41..=0x5a).contains(&(vk as u8)) || (0x30..=0x39).contains(&(vk as u8)) {
                        let key = (vk as u8 as char).to_string();
                        let ctrl = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 };
                        let shift = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(VK_SHIFT as i32) < 0 };
                        let alt = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) < 0 };
                        let mut mods = Vec::new();
                        if ctrl { mods.push("Ctrl"); }
                        if alt { mods.push("Alt"); }
                        if shift { mods.push("Shift"); }
                        if !mods.is_empty() {
                            mods.push(&key);
                            let sc = mods.join("+");
                            let (m, k) = parse_shortcut_win(&sc);
                            unsafe {
                                UnregisterHotKey(hwnd, HOTKEY_ID);
                                if RegisterHotKey(hwnd, HOTKEY_ID, m, k) != 0 {
                                    st.settings.shortcut = sc;
                                    let _ = save_settings(&st.settings);
                                }
                            }
                            st.recording_key = false;
                            paint_layered(&mut st);
                        }
                    }
                    return 0;
                }
                if vk == VK_BACK && st.search_focused {
                    st.search.pop();
                    paint_layered(&mut st);
                } else if vk == VK_RETURN {
                    reopen_index(&mut st, 0);
                }
            }
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam as u32)
                && let Ok(mut st) = mtx.lock()
                && !st.recording_key
            {
                if ch == '/' && !st.search_focused {
                    st.search_focused = true;
                    paint_layered(&mut st);
                } else if st.search_focused && !ch.is_control() {
                    st.search.push(ch);
                    paint_layered(&mut st);
                }
            }
            0
        }
        WM_CLOSE => {
            if let Ok(mut st) = mtx.lock() {
                st.visible = false;
                st.fonts.take();
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            0
        }
        WM_DESTROY => unsafe {
            KillTimer(hwnd, TIMER_POLL_ID);
            KillTimer(hwnd, TIMER_CLOCK_ID);
            UnregisterHotKey(hwnd, HOTKEY_ID);
            PostQuitMessage(0);
            0
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run() {
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let mutex_name = to_wide("Local\\AgainPopupSingleInstance");
    unsafe {
        let _h = CreateMutexW(null(), 0, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }

    let settings = load_settings();
    let history = load_history();
    let active_map = scan_windows();

    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = to_wide("AgainNativePopup");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = 306i32;
        let h = 394i32;
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        let x = (sx - w) / 2;
        let y = (sy - h) / 2;
        let title = to_wide("Again");

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        let (mods, vk) = parse_shortcut_win(&settings.shortcut);
        RegisterHotKey(hwnd, HOTKEY_ID, mods, vk);
        SetTimer(hwnd, TIMER_POLL_ID, 1200, None);
        SetTimer(hwnd, TIMER_CLOCK_ID, 1000, None);

        let _ = STATE.set(Mutex::new(WinState {
            hwnd: hwnd as isize,
            visible: !start_hidden,
            width: w,
            height: h,
            theme: load_theme_win(),
            fonts: None,
            buf: Vec::new(),
            search: String::new(),
            search_focused: false,
            scroll_y: 0,
            recording_key: false,
            hover: HitTarget::None,
            last_click: None,
            history,
            settings,
            active_map,
            next_id: 0,
        }));

        if !start_hidden {
            ShowWindow(hwnd, SW_SHOW);
            if let Some(mtx) = STATE.get()
                && let Ok(mut st) = mtx.lock()
            {
                paint_layered(&mut st);
            }
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
