// Wayland popup window management and event loop.
//
// Creates the window only when shown, and destroys the surface, shared-memory
// buffer, and font mappings when hidden so background RAM drops to ~1.5 MB and
// the icon disappears from the dock automatically.
//
// Also handles:
//   - Titlebar dragging (`xdg_toplevel::move`) and edge/corner resizing (`resize`)
//   - Crisp built-in 16×16 cursors (arrow, hand, white-core I-beam, resize arrows)
//   - Explicit search focus (click Search… or press `/` to type; Esc/click outside leaves)
//   - Inline shortcut recording (`Key` in the footer) and Light/Dark theme toggling
//   - A `poll()` loop that sleeps forever when hidden and wakes once/sec when visible
//     just to keep the `(12s)` / `(3m)` timestamps ticking live.

use std::ffi::c_void;
use std::os::unix::io::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::desktop::relaunch_app;
use crate::gnome;
use crate::render::{self, Fonts, HitTarget, RenderState, Theme, UiRow};
use crate::storage::{AppSettings, ClosedApp, save_history, save_settings};
use crate::xkb::{self, Xkb};

const MFD_CLOEXEC: u32 = 1;
const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const MAP_SHARED: i32 = 1;
const POLLIN: i16 = 0x001;

#[repr(C)]
struct PollFd {
    fd: RawFd,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn memfd_create(name: *const u8, flags: u32) -> RawFd;
    fn ftruncate(fd: RawFd, len: isize) -> i32;
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: RawFd, off: isize) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: RawFd, buf: *mut c_void, count: usize) -> isize;
    fn malloc_trim(pad: usize) -> i32;
}

pub struct SharedCore {
    pub history: Vec<ClosedApp>,
    pub settings: AppSettings,
    pub theme: Theme,
    pub toggle_requested: bool,
    pub data_dirty: bool,
    pub start_visible: bool,
}

struct ShmBuffer {
    _fd: OwnedFd,
    ptr: *mut u8,
    len: usize,
    pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
}

impl ShmBuffer {
    fn create(shm: &wl_shm::WlShm, qh: &QueueHandle<App>, w: i32, h: i32) -> Option<Self> {
        let len = (w as usize) * (h as usize) * 4;
        let raw_fd = unsafe { memfd_create(c"again-shm".as_ptr() as *const u8, MFD_CLOEXEC) };
        if raw_fd < 0 {
            return None;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        if unsafe { ftruncate(fd.as_raw_fd(), len as isize) } != 0 {
            return None;
        }
        let ptr = unsafe {
            mmap(
                ptr::null_mut(),
                len,
                PROT_READ | PROT_WRITE,
                MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == (-1isize) as *mut c_void || ptr.is_null() {
            return None;
        }
        let borrowed = unsafe { BorrowedFd::borrow_raw(fd.as_raw_fd()) };
        let pool = shm.create_pool(borrowed, len as i32, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
        Some(Self {
            _fd: fd,
            ptr: ptr as *mut u8,
            len,
            pool,
            buffer,
        })
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        unsafe {
            munmap(self.ptr as *mut c_void, self.len);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CursorKind {
    Arrow,
    Hand,
    Text,
    ResizeH,
    ResizeV,
    ResizeNwse,
    ResizeNesw,
}

impl CursorKind {
    fn from_hit(hit: &HitTarget) -> Self {
        match hit {
            HitTarget::MinimizeBtn
            | HitTarget::CloseBtn
            | HitTarget::OpenBtn(_)
            | HitTarget::FooterKey
            | HitTarget::FooterTheme
            | HitTarget::FooterCancelRecord => Self::Hand,
            HitTarget::SearchBox => Self::Text,
            HitTarget::Resize(m) => match m {
                1 | 2 => Self::ResizeV,
                4 | 8 => Self::ResizeH,
                5 | 10 => Self::ResizeNwse,
                6 | 9 => Self::ResizeNesw,
                _ => Self::Arrow,
            },
            _ => Self::Arrow,
        }
    }

    fn spec(self) -> (&'static [&'static str], i32, i32) {
        const ARROW: &[&str] = &[
            "B...............",
            "BB..............",
            "BWB.............",
            "BWWB............",
            "BWWWB...........",
            "BWWWWB..........",
            "BWWWWWB.........",
            "BWWWWWWB........",
            "BWWWWWWWB.......",
            "BWWWWWWWWB......",
            "BWWWWWBBBBB.....",
            "BWWBWWB.........",
            "BWB.BWWB........",
            "BB..BWWB........",
            ".....BWWB.......",
            "......BB........",
        ];
        const HAND: &[&str] = &[
            ".....BB.........",
            "....BWWB........",
            "....BWWB........",
            "....BWWB........",
            "....BWWBBB......",
            "....BWWBWWBBB...",
            ".BB.BWWBWWBWWB..",
            "BWWBBWWBWWBWWB..",
            "BWWWBWWWWWWWWB..",
            ".BWWWWWWWWWWWB..",
            "..BWWWWWWWWWWB..",
            "..BWWWWWWWWWB...",
            "...BWWWWWWWWB...",
            "...BWWWWWWWB....",
            "....BWWWWWWB....",
            "....BBBBBBBB....",
        ];
        const TEXT: &[&str] = &[
            "....BBB..BBB....",
            "....BWWBBWWB....",
            ".....BBWWBB.....",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            "......BWWB......",
            ".....BBWWBB.....",
            "....BWWBBWWB....",
            "....BBB..BBB....",
        ];
        const RESIZE_H: &[&str] = &[
            "................",
            "................",
            "................",
            "................",
            "....B......B....",
            "...BB......BB...",
            "..BWB......BWB..",
            ".BWWBBBBBBBBWWB.",
            "BWWWWWWWWWWWWWWB",
            ".BWWBBBBBBBBWWB.",
            "..BWB......BWB..",
            "...BB......BB...",
            "....B......B....",
            "................",
            "................",
            "................",
        ];
        const RESIZE_V: &[&str] = &[
            ".......BB.......",
            "......BWWB......",
            ".....BWWWWB.....",
            "....BWWWWWWB....",
            "....BBBWBBBB....",
            "......BWB.......",
            "......BWB.......",
            "......BWB.......",
            "......BWB.......",
            "......BWB.......",
            "......BWB.......",
            "....BBBWBBBB....",
            "....BWWWWWWB....",
            ".....BWWWWB.....",
            "......BWWB......",
            ".......BB.......",
        ];
        const RESIZE_NWSE: &[&str] = &[
            "................",
            ".BBBBBB.........",
            ".BWWWWB.........",
            ".BWWBB..........",
            ".BWBWB..........",
            ".BWB.WB.........",
            ".BB..BWB........",
            "......BWB..BB...",
            ".......BWB.BWB..",
            "........BWBWWB..",
            ".........BBWWB..",
            ".........BWWWB..",
            ".........BWWWB..",
            ".........BBBBB..",
            "................",
            "................",
        ];
        const RESIZE_NESW: &[&str] = &[
            "................",
            ".........BBBBBB.",
            ".........BWWWWB.",
            "..........BBWWB.",
            "..........BWBWB.",
            ".........BW.BWB.",
            "........BWB..BB.",
            "...BB..BWB......",
            "..BWB.BWB.......",
            "..BWWBWB........",
            "..BWWBB.........",
            "..BWWWB.........",
            "..BWWWB.........",
            "..BBBBB.........",
            "................",
            "................",
        ];
        match self {
            Self::Arrow => (ARROW, 1, 1),
            Self::Hand => (HAND, 5, 1),
            Self::Text => (TEXT, 7, 8),
            Self::ResizeH => (RESIZE_H, 8, 8),
            Self::ResizeV => (RESIZE_V, 8, 8),
            Self::ResizeNwse => (RESIZE_NWSE, 8, 8),
            Self::ResizeNesw => (RESIZE_NESW, 8, 8),
        }
    }
}

struct CursorSurface {
    kind: CursorKind,
    hotspot_x: i32,
    hotspot_y: i32,
    surface: wl_surface::WlSurface,
    _shm_buf: ShmBuffer,
}

impl CursorSurface {
    fn create(
        comp: &wl_compositor::WlCompositor,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<App>,
        kind: CursorKind,
    ) -> Option<Self> {
        const S: i32 = 16;
        let (mask, hx, hy) = kind.spec();
        let mut shm_buf = ShmBuffer::create(shm, qh, S, S)?;
        let data = shm_buf.as_mut_slice();
        data.fill(0);
        for (y, row) in mask.iter().enumerate() {
            for (x, ch) in row.bytes().enumerate() {
                let idx = (y * (S as usize) + x) * 4;
                match ch {
                    b'B' => {
                        data[idx] = 24;
                        data[idx + 1] = 24;
                        data[idx + 2] = 24;
                        data[idx + 3] = 235;
                    }
                    b'W' => {
                        data[idx] = 250;
                        data[idx + 1] = 250;
                        data[idx + 2] = 250;
                        data[idx + 3] = 255;
                    }
                    _ => {}
                }
            }
        }
        let surface = comp.create_surface(qh, ());
        surface.attach(Some(&shm_buf.buffer), 0, 0);
        surface.damage_buffer(0, 0, S, S);
        surface.commit();
        Some(Self {
            kind,
            hotspot_x: hx,
            hotspot_y: hy,
            surface,
            _shm_buf: shm_buf,
        })
    }
}

impl Drop for CursorSurface {
    fn drop(&mut self) {
        self.surface.destroy();
    }
}

struct Window {
    surface: wl_surface::WlSurface,
    xdg_surface: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
    shm_buf: Option<ShmBuffer>,
    configured: bool,
    width: i32,
    height: i32,
    needs_redraw: bool,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.shm_buf.take();
        self.toplevel.destroy();
        self.xdg_surface.destroy();
        self.surface.destroy();
    }
}

struct App {
    core: Arc<Mutex<SharedCore>>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    cursor: Option<CursorSurface>,
    last_pointer_serial: u32,
    xkb: Option<Xkb>,
    window: Option<Window>,
    fonts: Option<Fonts>,
    search: String,
    search_focused: bool,
    scroll_y: i32,
    recording_key: bool,
    hover: HitTarget,
    ptr_x: f64,
    ptr_y: f64,
    last_click: Option<(usize, Instant)>,
    pending_hide: bool,
    pending_minimize: bool,
    cached_rows: Vec<(String, UiRow)>,
    last_shortcut: String,
    theme: Theme,
}

impl App {
    fn sync_from_core(&mut self) {
        if let Ok(core) = self.core.lock() {
            let q = self.search.trim().to_lowercase();
            self.cached_rows = core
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
            self.last_shortcut = core.settings.shortcut.clone();
            self.theme = core.theme;
        }
        if let Some(ref mut win) = self.window {
            let max_s = render::max_scroll(win.height, self.cached_rows.len());
            self.scroll_y = self.scroll_y.clamp(0, max_s);
            win.needs_redraw = true;
        }
    }

    fn show(&mut self, qh: &QueueHandle<Self>) {
        if self.window.is_some() {
            return;
        }
        let (Some(comp), Some(wm_base)) = (self.compositor.clone(), self.wm_base.clone()) else {
            return;
        };
        if self.fonts.is_none() {
            self.fonts = Fonts::load();
        }
        self.search_focused = false;
        self.recording_key = false;
        self.hover = HitTarget::None;
        self.scroll_y = 0;

        let surface = comp.create_surface(qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, qh, ());
        let toplevel = xdg_surface.get_toplevel(qh, ());
        toplevel.set_title("Again".to_string());
        toplevel.set_app_id("again".to_string());
        toplevel.set_min_size(260, 290);
        toplevel.set_max_size(640, 800);
        surface.commit();

        self.window = Some(Window {
            surface,
            xdg_surface,
            toplevel,
            shm_buf: None,
            configured: false,
            width: 306,
            height: 394,
            needs_redraw: true,
        });
        self.sync_from_core();
    }

    fn hide(&mut self) {
        self.window.take();
        self.cursor.take();
        self.fonts.take();
        self.hover = HitTarget::None;
        self.recording_key = false;
        self.pending_hide = false;
        self.pending_minimize = false;
        unsafe {
            malloc_trim(0);
        }
    }

    fn redraw_if_needed(&mut self, qh: &QueueHandle<Self>) {
        let Some(ref mut win) = self.window else {
            return;
        };
        if !win.configured || !win.needs_redraw {
            return;
        }
        let Some(ref shm) = self.shm else {
            return;
        };
        let Some(ref fonts) = self.fonts else {
            return;
        };
        let need_new = match &win.shm_buf {
            None => true,
            Some(b) => b.len != (win.width as usize) * (win.height as usize) * 4,
        };
        if need_new {
            win.shm_buf = ShmBuffer::create(shm, qh, win.width, win.height);
        }
        let Some(ref mut shm_buf) = win.shm_buf else {
            return;
        };

        let ui_rows: Vec<UiRow> = self.cached_rows.iter().map(|(_, r)| r.clone()).collect();
        let rs = RenderState {
            width: win.width,
            height: win.height,
            theme: self.theme,
            search: &self.search,
            search_focused: self.search_focused,
            rows: &ui_rows,
            now_unix: now_unix(),
            scroll_y: self.scroll_y,
            recording_key: self.recording_key,
            shortcut: &self.last_shortcut,
            hover: &self.hover,
        };
        render::render(shm_buf.as_mut_slice(), &rs, fonts);
        win.surface.attach(Some(&shm_buf.buffer), 0, 0);
        win.surface.damage_buffer(0, 0, win.width, win.height);
        win.surface.commit();
        win.needs_redraw = false;
    }

    fn reopen_index(&mut self, idx: usize) {
        let Some((id, _)) = self.cached_rows.get(idx).cloned() else {
            return;
        };
        let (desktop_id, cmd, auto_hide) = {
            let Ok(core) = self.core.lock() else {
                return;
            };
            let Some(item) = core.history.iter().find(|h| h.id == id) else {
                return;
            };
            (
                item.desktop_id.clone(),
                item.command.clone(),
                core.settings.auto_hide_on_reopen,
            )
        };
        if relaunch_app(desktop_id.as_deref(), &cmd).is_ok() {
            if let Ok(mut core) = self.core.lock() {
                if let Some(item) = core.history.iter_mut().find(|h| h.id == id) {
                    item.reopen_count = item.reopen_count.saturating_add(1);
                }
                let _ = save_history(&core.history);
            }
            if auto_hide {
                self.pending_hide = true;
            }
        }
    }

    fn apply_shortcut(&mut self, shortcut: String) {
        if let Ok(mut core) = self.core.lock() {
            if gnome::is_gnome_session() && gnome::sync_gnome_keybinding(&shortcut).is_err() {
                return;
            }
            core.settings.shortcut = shortcut.clone();
            let _ = save_settings(&core.settings);
            self.last_shortcut = shortcut;
        }
        self.recording_key = false;
        if let Some(ref mut win) = self.window {
            win.needs_redraw = true;
        }
    }

    fn toggle_theme(&mut self) {
        self.theme = self.theme.toggle();
        if let Ok(mut core) = self.core.lock() {
            core.theme = self.theme;
        }
        save_theme(self.theme);
        if let Some(ref mut win) = self.window {
            win.needs_redraw = true;
        }
    }

    fn update_cursor(&mut self, pointer: &wl_pointer::WlPointer, qh: &QueueHandle<Self>, hit: &HitTarget) {
        let want = CursorKind::from_hit(hit);
        let need_create = match &self.cursor {
            Some(c) => c.kind != want,
            None => true,
        };
        if need_create && let (Some(comp), Some(shm)) = (&self.compositor, &self.shm) {
            self.cursor = CursorSurface::create(comp, shm, qh, want);
        }
        if let Some(ref cur) = self.cursor {
            pointer.set_cursor(self.last_pointer_serial, Some(&cur.surface), cur.hotspot_x, cur.hotspot_y);
        }
    }

    fn current_hit(&self, x: f64, y: f64) -> HitTarget {
        let Some(ref win) = self.window else {
            return HitTarget::None;
        };
        let ui_rows: Vec<UiRow> = self.cached_rows.iter().map(|(_, r)| r.clone()).collect();
        let rs = RenderState {
            width: win.width,
            height: win.height,
            theme: self.theme,
            search: &self.search,
            search_focused: self.search_focused,
            rows: &ui_rows,
            now_unix: now_unix(),
            scroll_y: self.scroll_y,
            recording_key: self.recording_key,
            shortcut: &self.last_shortcut,
            hover: &self.hover,
        };
        render::hit_test(&rs, x, y)
    }
}

pub fn load_theme() -> Theme {
    let p = crate::storage::config_dir().join("theme");
    match std::fs::read_to_string(p).ok().as_deref().map(str::trim) {
        Some("light") => Theme::Light,
        _ => Theme::Dark,
    }
}

pub fn save_theme(theme: Theme) {
    let dir = crate::storage::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let val = match theme {
        Theme::Light => "light",
        Theme::Dark => "dark",
    };
    let _ = std::fs::write(dir.join("theme"), val);
}

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor =
                        Some(registry.bind::<wl_compositor::WlCompositor, _, _>(name, version.min(6), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(name, version.min(1), qh, ()));
                }
                "xdg_wm_base" => {
                    state.wm_base =
                        Some(registry.bind::<xdg_wm_base::XdgWmBase, _, _>(name, version.min(5), qh, ()));
                }
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for App {
    fn event(_: &mut Self, _: &wl_compositor::WlCompositor, _: wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_shm::WlShm, ()> for App {
    fn event(_: &mut Self, _: &wl_shm::WlShm, _: wl_shm::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_shm_pool::WlShmPool, ()> for App {
    fn event(_: &mut Self, _: &wl_shm_pool::WlShmPool, _: wl_shm_pool::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_buffer::WlBuffer, ()> for App {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, _: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_surface::WlSurface, ()> for App {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for App {
    fn event(_: &mut Self, wm_base: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for App {
    fn event(state: &mut Self, surface: &xdg_surface::XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            if let Some(ref mut win) = state.window {
                win.configured = true;
                win.needs_redraw = true;
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for App {
    fn event(state: &mut Self, _: &xdg_toplevel::XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if let Some(ref mut win) = state.window
                    && width > 0
                    && height > 0
                {
                    win.width = width;
                    win.height = height;
                    win.needs_redraw = true;
                }
            }
            xdg_toplevel::Event::Close => {
                state.pending_hide = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(state: &mut Self, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for App {
    fn event(state: &mut Self, pointer: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
                state.last_pointer_serial = serial;
                state.ptr_x = surface_x;
                state.ptr_y = surface_y;
                let next = state.current_hit(surface_x, surface_y);
                state.update_cursor(pointer, qh, &next);
                if next != state.hover {
                    state.hover = next;
                    if let Some(ref mut win) = state.window {
                        win.needs_redraw = true;
                    }
                }
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                state.ptr_x = surface_x;
                state.ptr_y = surface_y;
                let next = state.current_hit(surface_x, surface_y);
                if next != state.hover {
                    state.update_cursor(pointer, qh, &next);
                    state.hover = next;
                    if let Some(ref mut win) = state.window {
                        win.needs_redraw = true;
                    }
                }
            }
            wl_pointer::Event::Leave { .. } => {
                if state.hover != HitTarget::None {
                    state.hover = HitTarget::None;
                    if let Some(ref mut win) = state.window {
                        win.needs_redraw = true;
                    }
                }
            }
            wl_pointer::Event::Button { serial, button: 272, state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } => {
                let target = state.current_hit(state.ptr_x, state.ptr_y);
                // Clicking anywhere outside the search box exits typing focus.
                let next_focus = matches!(target, HitTarget::SearchBox);
                if next_focus != state.search_focused {
                    state.search_focused = next_focus;
                    if let Some(ref mut win) = state.window {
                        win.needs_redraw = true;
                    }
                }
                match target {
                    HitTarget::Resize(edge_mask) => {
                        if let (Some(win), Some(seat)) = (&state.window, &state.seat) {
                            let edge = match edge_mask {
                                1 => xdg_toplevel::ResizeEdge::Top,
                                2 => xdg_toplevel::ResizeEdge::Bottom,
                                4 => xdg_toplevel::ResizeEdge::Left,
                                5 => xdg_toplevel::ResizeEdge::TopLeft,
                                6 => xdg_toplevel::ResizeEdge::BottomLeft,
                                8 => xdg_toplevel::ResizeEdge::Right,
                                9 => xdg_toplevel::ResizeEdge::TopRight,
                                10 => xdg_toplevel::ResizeEdge::BottomRight,
                                _ => xdg_toplevel::ResizeEdge::None,
                            };
                            win.toplevel.resize(seat, serial, edge);
                        }
                    }
                    HitTarget::DragTitle => {
                        if let (Some(win), Some(seat)) = (&state.window, &state.seat) {
                            win.toplevel._move(seat, serial);
                        }
                    }
                    HitTarget::CloseBtn => {
                        state.pending_hide = true;
                    }
                    HitTarget::MinimizeBtn => {
                        state.pending_minimize = true;
                    }
                    HitTarget::SearchBox => {
                        state.search_focused = true;
                        if let Some(ref mut win) = state.window {
                            win.needs_redraw = true;
                        }
                    }
                    HitTarget::OpenBtn(idx) => {
                        state.reopen_index(idx);
                    }
                    HitTarget::Row(idx) => {
                        let now = Instant::now();
                        let dbl = matches!(
                            state.last_click,
                            Some((prev_idx, t)) if prev_idx == idx && now.duration_since(t).as_millis() < 380
                        );
                        state.last_click = Some((idx, now));
                        if dbl {
                            state.reopen_index(idx);
                        }
                    }
                    HitTarget::FooterKey => {
                        state.recording_key = true;
                        if let Some(ref mut win) = state.window {
                            win.needs_redraw = true;
                        }
                    }
                    HitTarget::FooterCancelRecord => {
                        state.recording_key = false;
                        if let Some(ref mut win) = state.window {
                            win.needs_redraw = true;
                        }
                    }
                    HitTarget::FooterTheme => {
                        state.toggle_theme();
                    }
                    HitTarget::None => {}
                }
            }
            wl_pointer::Event::Axis { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), value, .. } => {
                if let Some(ref mut win) = state.window {
                    let max_s = render::max_scroll(win.height, state.cached_rows.len());
                    let next = (state.scroll_y + (value as i32) * 2).clamp(0, max_s);
                    if next != state.scroll_y {
                        state.scroll_y = next;
                        win.needs_redraw = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for App {
    fn event(state: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                if state.xkb.is_none() {
                    state.xkb = Xkb::new();
                }
                if let Some(ref mut xkb) = state.xkb {
                    xkb.load_keymap_fd(fd.as_raw_fd(), size as usize);
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(ref mut xkb) = state.xkb {
                    xkb.update_mods(mods_depressed, mods_latched, mods_locked, group);
                }
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } => {
                let Some(ev) = state.xkb.as_ref().and_then(|x| x.key_event(key)) else {
                    return;
                };
                if state.recording_key {
                    if ev.name == "Escape" {
                        state.recording_key = false;
                        if let Some(ref mut win) = state.window {
                            win.needs_redraw = true;
                        }
                    } else if let Some(combo) = xkb::format_shortcut(&ev) {
                        state.apply_shortcut(combo);
                    }
                    return;
                }
                match ev.name.as_str() {
                    "Escape" => {
                        if state.search_focused && !state.search.is_empty() {
                            state.search.clear();
                            state.sync_from_core();
                        } else if state.search_focused {
                            state.search_focused = false;
                            if let Some(ref mut win) = state.window {
                                win.needs_redraw = true;
                            }
                        } else if !state.search.is_empty() {
                            state.search.clear();
                            state.sync_from_core();
                        } else {
                            state.pending_hide = true;
                        }
                    }
                    "slash" if !state.search_focused => {
                        state.search_focused = true;
                        if let Some(ref mut win) = state.window {
                            win.needs_redraw = true;
                        }
                    }
                    "BackSpace" if state.search_focused => {
                        state.search.pop();
                        state.sync_from_core();
                    }
                    "Return" | "KP_Enter" => {
                        if !state.cached_rows.is_empty() {
                            state.reopen_index(0);
                        }
                    }
                    _ if state.search_focused => {
                        if !ev.ctrl && !ev.alt && !ev.super_ && !ev.utf8.is_empty() {
                            let filtered: String = ev.utf8.chars().filter(|c| !c.is_control()).collect();
                            if !filtered.is_empty() {
                                state.search.push_str(&filtered);
                                state.sync_from_core();
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

pub fn run_event_loop(core: Arc<Mutex<SharedCore>>, wakeup_r: OwnedFd) {
    let conn = Connection::connect_to_env().expect("failed to connect to Wayland display");
    let display = conn.display();
    let mut event_queue: EventQueue<App> = conn.new_event_queue();
    let qh = event_queue.handle();

    let _registry = display.get_registry(&qh, ());
    let theme = core.lock().map(|c| c.theme).unwrap_or(Theme::Dark);
    let start_visible = core.lock().map(|c| c.start_visible).unwrap_or(true);

    let mut app = App {
        core,
        compositor: None,
        shm: None,
        wm_base: None,
        seat: None,
        pointer: None,
        keyboard: None,
        cursor: None,
        last_pointer_serial: 0,
        xkb: Xkb::new(),
        window: None,
        fonts: None,
        search: String::new(),
        search_focused: false,
        scroll_y: 0,
        recording_key: false,
        hover: HitTarget::None,
        ptr_x: 0.0,
        ptr_y: 0.0,
        last_click: None,
        pending_hide: false,
        pending_minimize: false,
        cached_rows: Vec::new(),
        last_shortcut: String::new(),
        theme,
    };

    let _ = event_queue.roundtrip(&mut app);
    if start_visible {
        app.show(&qh);
    }

    loop {
        app.redraw_if_needed(&qh);
        let _ = conn.flush();

        let wl_fd = conn.as_fd().as_raw_fd();
        let wake_fd = wakeup_r.as_raw_fd();

        if let Some(guard) = conn.prepare_read() {
            let mut fds = [
                PollFd {
                    fd: wl_fd,
                    events: POLLIN,
                    revents: 0,
                },
                PollFd {
                    fd: wake_fd,
                    events: POLLIN,
                    revents: 0,
                },
            ];
            let timeout_ms = if app.window.is_some() { 1000 } else { -1 };
            let rc = unsafe { poll(fds.as_mut_ptr(), fds.len(), timeout_ms) };
            if rc == 0 {
                drop(guard);
                if let Some(ref mut win) = app.window {
                    win.needs_redraw = true;
                }
            } else if rc > 0 && (fds[0].revents & POLLIN) != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
            if rc > 0 && (fds[1].revents & POLLIN) != 0 {
                let mut drain = [0u8; 64];
                unsafe {
                    let _ = read(wake_fd, drain.as_mut_ptr() as *mut c_void, drain.len());
                }
            }
        }

        if event_queue.dispatch_pending(&mut app).is_err() {
            break;
        }

        // Handle pending IPC toggle / tracker updates
        let (want_toggle, dirty) = {
            if let Ok(mut c) = app.core.lock() {
                let t = c.toggle_requested;
                let d = c.data_dirty;
                c.toggle_requested = false;
                c.data_dirty = false;
                (t, d)
            } else {
                (false, false)
            }
        };

        if want_toggle {
            if app.window.is_some() {
                app.hide();
            } else {
                app.show(&qh);
            }
        } else if dirty && app.window.is_some() {
            app.sync_from_core();
        }

        if app.pending_hide {
            app.hide();
        } else if app.pending_minimize {
            app.pending_minimize = false;
            if let Some(ref win) = app.window {
                win.toplevel.set_minimized();
            }
        }
    }
}
