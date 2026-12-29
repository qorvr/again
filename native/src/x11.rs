// Pure-Rust X11 popup backend for Linux desktops without Wayland (or as an automatic fallback).
//
// Works on Xorg/X11 desktops and tiling WMs (XFCE, Cinnamon, MATE, LXQt, i3, bspwm, dwm,
// awesome, KDE X11, Ubuntu X11, Debian, Arch, Fedora, Mint, openSUSE, etc.) with zero
// libX11 C dependency. Uses a 32-bit ARGB visual for true rounded transparency whenever
// a compositor is running, and gracefully falls back to the default visual otherwise.

use std::ffi::c_void;
use std::os::unix::io::{AsRawFd, OwnedFd, RawFd};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent, ConnectionExt,
    CreateGCAux, CreateWindowAux, EventMask, ImageFormat, PropMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

use crate::desktop::relaunch_app;
use crate::gnome;
use crate::render::{self, Fonts, HitTarget, RenderState, Theme, UiRow};
use crate::storage::{save_history, save_settings};
use crate::wayland::{SharedCore, load_theme, save_theme};

const POLLIN: i16 = 0x001;

#[repr(C)]
struct PollFd {
    fd: RawFd,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: RawFd, buf: *mut c_void, count: usize) -> isize;
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn find_argb_visual(conn: &RustConnection, screen_num: usize) -> Option<(u8, u32)> {
    let screen = &conn.setup().roots[screen_num];
    for depth in &screen.allowed_depths {
        if depth.depth == 32 {
            for v in &depth.visuals {
                if v.class == x11rb::protocol::xproto::VisualClass::TRUE_COLOR
                    && v.red_mask == 0x00ff_0000
                    && v.green_mask == 0x0000_ff00
                    && v.blue_mask == 0x0000_00ff
                {
                    return Some((32, v.visual_id));
                }
            }
        }
    }
    None
}

fn intern_atom(conn: &RustConnection, name: &str) -> u32 {
    conn.intern_atom(false, name.as_bytes())
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0)
}

fn x11_keycode_to_ascii(
    min_kc: u8,
    keysyms_per_kc: usize,
    keysyms: &[u32],
    keycode: u8,
    shift: bool,
) -> Option<(u32, Option<char>)> {
    if keycode < min_kc || keysyms_per_kc == 0 {
        return None;
    }
    let idx = (keycode - min_kc) as usize * keysyms_per_kc;
    let base = *keysyms.get(idx)?;
    let shifted = keysyms.get(idx + 1).copied().filter(|&s| s != 0).unwrap_or(base);
    let sym = if shift { shifted } else { base };
    let ch = if (0x20..=0x7e).contains(&sym) {
        Some(sym as u8 as char)
    } else if shift && (b'a' as u32..=b'z' as u32).contains(&base) {
        Some((base as u8).to_ascii_uppercase() as char)
    } else {
        None
    };
    Some((sym, ch))
}

fn x11_shortcut_string(sym: u32, state: u16) -> Option<String> {
    // Ignore lone modifiers and lock keys
    if matches!(
        sym,
        0 | 0xffe1..=0xffee | 0xff7f | 0xff14 | 0xfe03
    ) {
        return None;
    }
    let shift = (state & 1) != 0;
    let ctrl = (state & 4) != 0;
    let alt = (state & 8) != 0;
    let super_ = (state & 64) != 0;
    let mut mods = Vec::new();
    if super_ {
        mods.push("Super");
    }
    if ctrl {
        mods.push("Ctrl");
    }
    if alt {
        mods.push("Alt");
    }
    if shift {
        mods.push("Shift");
    }
    if mods.is_empty() {
        return None;
    }
    let key = match sym {
        0x20 => "Space".to_string(),
        0xff0d => "Return".to_string(),
        0xff08 => "BackSpace".to_string(),
        0xff09 => "Tab".to_string(),
        0xffff => "Delete".to_string(),
        0xff51 => "Left".to_string(),
        0xff52 => "Up".to_string(),
        0xff53 => "Right".to_string(),
        0xff54 => "Down".to_string(),
        0xffbe..=0xffc9 => format!("F{}", sym - 0xffbd),
        0x21..=0x7e => (sym as u8 as char).to_ascii_uppercase().to_string(),
        _ => return None,
    };
    mods.push(&key);
    Some(mods.join("+"))
}

struct X11Window {
    id: u32,
    gc: u32,
    depth: u8,
    width: i32,
    height: i32,
    buf: Vec<u8>,
    needs_redraw: bool,
}

pub fn run_event_loop(core: Arc<Mutex<SharedCore>>, wakeup_r: OwnedFd) {
    let Ok((conn, screen_num)) = RustConnection::connect(None) else {
        eprintln!("again-native: failed to connect to X11 display");
        return;
    };
    let screen = conn.setup().roots[screen_num].clone();
    let root = screen.root;
    let argb = find_argb_visual(&conn, screen_num);
    let (depth, visual) = argb.unwrap_or((screen.root_depth, screen.root_visual));

    // Fetch keyboard mapping once for zero-C key decoding
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let (syms_per_kc, keysyms) = conn
        .get_keyboard_mapping(min_kc, max_kc.saturating_sub(min_kc).saturating_add(1))
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| (r.keysyms_per_keycode as usize, r.keysyms))
        .unwrap_or((0, Vec::new()));

    let atom_wm_protocols = intern_atom(&conn, "WM_PROTOCOLS");
    let atom_wm_delete = intern_atom(&conn, "WM_DELETE_WINDOW");
    let atom_motif = intern_atom(&conn, "_MOTIF_WM_HINTS");
    let atom_wm_state = intern_atom(&conn, "_NET_WM_STATE");
    let atom_skip_taskbar = intern_atom(&conn, "_NET_WM_STATE_SKIP_TASKBAR");
    let atom_above = intern_atom(&conn, "_NET_WM_STATE_ABOVE");
    let atom_moveresize = intern_atom(&conn, "_NET_WM_MOVERESIZE");
    let atom_wm_name = intern_atom(&conn, "_NET_WM_NAME");
    let atom_utf8 = intern_atom(&conn, "UTF8_STRING");

    let colormap = if depth == 32 {
        let cm = conn.generate_id().ok();
        if let Some(id) = cm {
            let _ = conn.create_colormap(x11rb::protocol::xproto::ColormapAlloc::NONE, id, root, visual);
        }
        cm
    } else {
        None
    };

    let mut theme = core.lock().map(|c| c.theme).unwrap_or_else(|_| load_theme());
    let start_visible = core.lock().map(|c| c.start_visible).unwrap_or(true);
    let mut win: Option<X11Window> = None;
    let mut fonts: Option<Fonts> = None;
    let mut search = String::new();
    let mut search_focused = false;
    let mut scroll_y: i32 = 0;
    let mut recording_key = false;
    let mut hover = HitTarget::None;
    let mut last_click: Option<(usize, Instant)> = None;
    let mut cached_rows: Vec<(String, UiRow)> = Vec::new();
    let mut last_shortcut = String::new();

    let sync_core = |cached_rows: &mut Vec<(String, UiRow)>,
                     last_shortcut: &mut String,
                     theme: &mut Theme,
                     search: &str,
                     scroll_y: &mut i32,
                     win: &mut Option<X11Window>| {
        if let Ok(c) = core.lock() {
            let q = search.trim().to_lowercase();
            *cached_rows = c
                .history
                .iter()
                .filter(|h| {
                    q.is_empty()
                        || h.app_name.to_lowercase().contains(&q)
                        || h.window_title.to_lowercase().contains(&q)
                        || h.wm_class.to_lowercase().contains(&q)
                })
                .map(|h| {
                    (
                        h.id.clone(),
                        UiRow {
                            app_name: h.app_name.clone(),
                            closed_at: h.closed_at,
                        },
                    )
                })
                .collect();
            *last_shortcut = c.settings.shortcut.clone();
            *theme = c.theme;
        }
        if let Some(w) = win.as_mut() {
            let max_s = render::max_scroll(w.height, cached_rows.len());
            *scroll_y = (*scroll_y).clamp(0, max_s);
            w.needs_redraw = true;
        }
    };

    let show_win = |win: &mut Option<X11Window>,
                    fonts: &mut Option<Fonts>,
                    search_focused: &mut bool,
                    recording_key: &mut bool,
                    hover: &mut HitTarget,
                    scroll_y: &mut i32| {
        if win.is_some() {
            return;
        }
        let Ok(wid) = conn.generate_id() else { return };
        let Ok(gc) = conn.generate_id() else { return };
        let w = 306i32;
        let h = 394i32;
        let x = ((screen.width_in_pixels as i32 - w) / 2).max(0) as i16;
        let y = ((screen.height_in_pixels as i32 - h) / 2).max(0) as i16;

        let mut aux = CreateWindowAux::new()
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::KEY_PRESS
                    | EventMask::STRUCTURE_NOTIFY,
            )
            .background_pixel(0)
            .border_pixel(0);
        if let Some(cm) = colormap {
            aux = aux.colormap(cm);
        }

        if conn
            .create_window(
                depth,
                wid,
                root,
                x,
                y,
                w as u16,
                h as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                &aux,
            )
            .is_err()
        {
            return;
        }
        let _ = conn.create_gc(gc, wid, &CreateGCAux::new());

        // Borderless window hints + skip taskbar + always on top
        let motif_hints: [u32; 5] = [2, 0, 0, 0, 0];
        let _ = conn.change_property32(PropMode::REPLACE, wid, atom_motif, atom_motif, &motif_hints);
        let wm_states = [atom_skip_taskbar, atom_above];
        let _ = conn.change_property32(PropMode::REPLACE, wid, atom_wm_state, AtomEnum::ATOM, &wm_states);
        let _ = conn.change_property32(PropMode::REPLACE, wid, atom_wm_protocols, AtomEnum::ATOM, &[atom_wm_delete]);
        let _ = conn.change_property8(PropMode::REPLACE, wid, atom_wm_name, atom_utf8, b"Again");
        let _ = conn.change_property8(PropMode::REPLACE, wid, AtomEnum::WM_NAME, AtomEnum::STRING, b"Again");
        let _ = conn.change_property8(PropMode::REPLACE, wid, AtomEnum::WM_CLASS, AtomEnum::STRING, b"again\0Again\0");
        let _ = conn.change_window_attributes(wid, &ChangeWindowAttributesAux::new());
        let _ = conn.map_window(wid);
        let _ = conn.flush();

        if fonts.is_none() {
            *fonts = Fonts::load();
        }
        *search_focused = false;
        *recording_key = false;
        *hover = HitTarget::None;
        *scroll_y = 0;

        *win = Some(X11Window {
            id: wid,
            gc,
            depth,
            width: w,
            height: h,
            buf: vec![0u8; (w as usize) * (h as usize) * 4],
            needs_redraw: true,
        });
    };

    let hide_win = |win: &mut Option<X11Window>, fonts: &mut Option<Fonts>, hover: &mut HitTarget, recording_key: &mut bool| {
        if let Some(w) = win.take() {
            let _ = conn.free_gc(w.gc);
            let _ = conn.destroy_window(w.id);
            let _ = conn.flush();
        }
        fonts.take();
        *hover = HitTarget::None;
        *recording_key = false;
    };

    let reopen_idx = |idx: usize, cached_rows: &[(String, UiRow)], should_hide: &mut bool| {
        let Some((id, _)) = cached_rows.get(idx).cloned() else {
            return;
        };
        let (desktop_id, cmd, auto_hide) = {
            let Ok(c) = core.lock() else { return };
            let Some(item) = c.history.iter().find(|h| h.id == id) else { return };
            (item.desktop_id.clone(), item.command.clone(), c.settings.auto_hide_on_reopen)
        };
        if relaunch_app(desktop_id.as_deref(), &cmd).is_ok() {
            if let Ok(mut c) = core.lock() {
                if let Some(item) = c.history.iter_mut().find(|h| h.id == id) {
                    item.reopen_count = item.reopen_count.saturating_add(1);
                }
                let _ = save_history(&c.history);
            }
            if auto_hide {
                *should_hide = true;
            }
        }
    };

    if start_visible {
        show_win(&mut win, &mut fonts, &mut search_focused, &mut recording_key, &mut hover, &mut scroll_y);
        sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
    }

    loop {
        if let (Some(w), Some(f)) = (win.as_mut(), fonts.as_ref())
            && w.needs_redraw
        {
            let need = (w.width as usize) * (w.height as usize) * 4;
            if w.buf.len() != need {
                w.buf.resize(need, 0);
            }
            let ui_rows: Vec<UiRow> = cached_rows.iter().map(|(_, r)| r.clone()).collect();
            let rs = RenderState {
                width: w.width,
                height: w.height,
                theme,
                search: &search,
                search_focused,
                rows: &ui_rows,
                now_unix: now_unix(),
                scroll_y,
                recording_key,
                shortcut: &last_shortcut,
                hover: &hover,
            };
            render::render(&mut w.buf, &rs, f);
            let _ = conn.put_image(
                ImageFormat::Z_PIXMAP,
                w.id,
                w.gc,
                w.width as u16,
                w.height as u16,
                0,
                0,
                0,
                w.depth,
                &w.buf,
            );
            let _ = conn.flush();
            w.needs_redraw = false;
        }

        let x_fd = conn.stream().as_raw_fd();
        let wake_fd = wakeup_r.as_raw_fd();
        let timeout_ms = if win.is_some() { 1000 } else { -1 };
        let mut fds = [
            PollFd { fd: x_fd, events: POLLIN, revents: 0 },
            PollFd { fd: wake_fd, events: POLLIN, revents: 0 },
        ];
        let rc = unsafe { poll(fds.as_mut_ptr(), fds.len(), timeout_ms) };
        if rc == 0 {
            if let Some(w) = win.as_mut() {
                w.needs_redraw = true;
            }
        } else if rc > 0 && (fds[1].revents & POLLIN) != 0 {
            let mut drain = [0u8; 64];
            unsafe {
                let _ = read(wake_fd, drain.as_mut_ptr() as *mut c_void, drain.len());
            }
        }

        let mut should_hide = false;
        while let Ok(Some(ev)) = conn.poll_for_event() {
            match ev {
                Event::Expose(_) => {
                    if let Some(w) = win.as_mut() {
                        w.needs_redraw = true;
                    }
                }
                Event::ConfigureNotify(e) => {
                    if let Some(w) = win.as_mut()
                        && e.window == w.id
                    {
                        let nw = (e.width as i32).clamp(260, 640);
                        let nh = (e.height as i32).clamp(290, 800);
                        if nw != w.width || nh != w.height {
                            w.width = nw;
                            w.height = nh;
                            w.needs_redraw = true;
                        }
                    }
                }
                Event::ClientMessage(e) => {
                    if e.data.as_data32()[0] == atom_wm_delete {
                        should_hide = true;
                    }
                }
                Event::MotionNotify(e) => {
                    let ptr_x = e.event_x as f64;
                    let ptr_y = e.event_y as f64;
                    if let Some(w) = win.as_mut() {
                        let ui_rows: Vec<UiRow> = cached_rows.iter().map(|(_, r)| r.clone()).collect();
                        let rs = RenderState {
                            width: w.width,
                            height: w.height,
                            theme,
                            search: &search,
                            search_focused,
                            rows: &ui_rows,
                            now_unix: now_unix(),
                            scroll_y,
                            recording_key,
                            shortcut: &last_shortcut,
                            hover: &hover,
                        };
                        let next = render::hit_test(&rs, ptr_x, ptr_y);
                        if next != hover {
                            hover = next;
                            w.needs_redraw = true;
                        }
                    }
                }
                Event::LeaveNotify(_) => {
                    if hover != HitTarget::None {
                        hover = HitTarget::None;
                        if let Some(w) = win.as_mut() {
                            w.needs_redraw = true;
                        }
                    }
                }
                Event::ButtonPress(e) => {
                    let ptr_x = e.event_x as f64;
                    let ptr_y = e.event_y as f64;
                    if e.detail == 4 || e.detail == 5 {
                        if let Some(w) = win.as_mut() {
                            let max_s = render::max_scroll(w.height, cached_rows.len());
                            let delta = if e.detail == 4 { -28 } else { 28 };
                            let next = (scroll_y + delta).clamp(0, max_s);
                            if next != scroll_y {
                                scroll_y = next;
                                w.needs_redraw = true;
                            }
                        }
                        continue;
                    }
                    if e.detail != 1 {
                        continue;
                    }
                    let (target, wid) = match win.as_ref() {
                        Some(w) => {
                            let ui_rows: Vec<UiRow> = cached_rows.iter().map(|(_, r)| r.clone()).collect();
                            let rs = RenderState {
                                width: w.width,
                                height: w.height,
                                theme,
                                search: &search,
                                search_focused,
                                rows: &ui_rows,
                                now_unix: now_unix(),
                                scroll_y,
                                recording_key,
                                shortcut: &last_shortcut,
                                hover: &hover,
                            };
                            (render::hit_test(&rs, ptr_x, ptr_y), w.id)
                        }
                        None => continue,
                    };
                    let next_focus = matches!(target, HitTarget::SearchBox);
                    if next_focus != search_focused {
                        search_focused = next_focus;
                        if let Some(w) = win.as_mut() {
                            w.needs_redraw = true;
                        }
                    }
                    match target {
                        HitTarget::CloseBtn | HitTarget::MinimizeBtn => should_hide = true,
                        HitTarget::DragTitle | HitTarget::Resize(_) => {
                            let dir = match target {
                                HitTarget::DragTitle => 8, // _NET_WM_MOVERESIZE_MOVE
                                HitTarget::Resize(1) => 1,
                                HitTarget::Resize(2) => 5,
                                HitTarget::Resize(4) => 7,
                                HitTarget::Resize(8) => 3,
                                HitTarget::Resize(5) => 0,
                                HitTarget::Resize(9) => 2,
                                HitTarget::Resize(6) => 6,
                                HitTarget::Resize(10) => 4,
                                _ => 8,
                            };
                            let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
                            let msg = ClientMessageEvent {
                                response_type: 33,
                                format: 32,
                                sequence: 0,
                                window: wid,
                                type_: atom_moveresize,
                                data: ClientMessageData::from([e.root_x as u32, e.root_y as u32, dir, 1, 1]),
                            };
                            let _ = conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, msg);
                            let _ = conn.flush();
                        }
                        HitTarget::OpenBtn(idx) => reopen_idx(idx, &cached_rows, &mut should_hide),
                        HitTarget::Row(idx) => {
                            let now = Instant::now();
                            let dbl = matches!(last_click, Some((pi, t)) if pi == idx && now.duration_since(t).as_millis() < 380);
                            last_click = Some((idx, now));
                            if dbl {
                                reopen_idx(idx, &cached_rows, &mut should_hide);
                            }
                        }
                        HitTarget::FooterKey => {
                            recording_key = true;
                            if let Some(w) = win.as_mut() {
                                w.needs_redraw = true;
                            }
                        }
                        HitTarget::FooterCancelRecord => {
                            recording_key = false;
                            if let Some(w) = win.as_mut() {
                                w.needs_redraw = true;
                            }
                        }
                        HitTarget::FooterTheme => {
                            theme = theme.toggle();
                            if let Ok(mut c) = core.lock() {
                                c.theme = theme;
                            }
                            save_theme(theme);
                            if let Some(w) = win.as_mut() {
                                w.needs_redraw = true;
                            }
                        }
                        HitTarget::SearchBox | HitTarget::None => {}
                    }
                }
                Event::KeyPress(e) => {
                    let st = u16::from(e.state);
                    let shift = (st & 1) != 0;
                    let Some((sym, ch)) = x11_keycode_to_ascii(min_kc, syms_per_kc, &keysyms, e.detail, shift) else {
                        continue;
                    };
                    if recording_key {
                        if sym == 0xff1b {
                            recording_key = false;
                            if let Some(w) = win.as_mut() {
                                w.needs_redraw = true;
                            }
                        } else if let Some(combo) = x11_shortcut_string(sym, st) {
                            if let Ok(mut c) = core.lock() {
                                let _ = !gnome::is_gnome_session() || gnome::sync_gnome_keybinding(&combo).is_ok();
                                c.settings.shortcut = combo.clone();
                                let _ = save_settings(&c.settings);
                                last_shortcut = combo;
                            }
                            recording_key = false;
                            if let Some(w) = win.as_mut() {
                                w.needs_redraw = true;
                            }
                        }
                        continue;
                    }
                    match sym {
                        0xff1b => {
                            // Escape
                            if search_focused && !search.is_empty() {
                                search.clear();
                                sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
                            } else if search_focused {
                                search_focused = false;
                                if let Some(w) = win.as_mut() {
                                    w.needs_redraw = true;
                                }
                            } else if !search.is_empty() {
                                search.clear();
                                sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
                            } else {
                                should_hide = true;
                            }
                        }
                        0x2f if !search_focused => {
                            search_focused = true;
                            if let Some(w) = win.as_mut() {
                                w.needs_redraw = true;
                            }
                        }
                        0xff08 if search_focused => {
                            search.pop();
                            sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
                        }
                        0xff0d | 0xff8d => {
                            if !cached_rows.is_empty() {
                                reopen_idx(0, &cached_rows, &mut should_hide);
                            }
                        }
                        _ if search_focused && (st & 4) == 0 && (st & 8) == 0 => {
                            if let Some(c) = ch {
                                search.push(c);
                                sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        let (want_toggle, dirty) = match core.lock() {
            Ok(mut c) => {
                let t = c.toggle_requested;
                let d = c.data_dirty;
                c.toggle_requested = false;
                c.data_dirty = false;
                (t, d)
            }
            Err(_) => (false, false),
        };
        if want_toggle {
            if win.is_some() {
                hide_win(&mut win, &mut fonts, &mut hover, &mut recording_key);
            } else {
                show_win(&mut win, &mut fonts, &mut search_focused, &mut recording_key, &mut hover, &mut scroll_y);
                sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
            }
        } else if dirty && win.is_some() {
            sync_core(&mut cached_rows, &mut last_shortcut, &mut theme, &search, &mut scroll_y, &mut win);
        }
        if should_hide {
            hide_win(&mut win, &mut fonts, &mut hover, &mut recording_key);
        }
    }
}
