// Software renderer & layout math for the Again popup window.
//
// Draws the entire card (rounded translucent background, dividers, pixel mascot,
// text, buttons, and scrollbar) directly into a raw ARGB8888 pixel buffer using
// `ab_glyph` over read-only memory-mapped system TTF fonts. That keeps memory
// usage around ~2 MB with no GTK, WebKit, or GPU drivers needed.
//
// If you want to tweak spacing, colors, font sizes, or row height, start with
// the layout constants and `Palette::for_theme` below — `hit_test` shares the
// exact same numbers so clicks always line up with what's drawn.

use ab_glyph::{Font as AbFont, FontRef, PxScale, ScaleFont};

#[cfg(unix)]
struct MappedFile {
    ptr: *mut std::ffi::c_void,
    len: usize,
}

#[cfg(unix)]
impl MappedFile {
    fn open(path: &str) -> Option<Self> {
        use std::os::unix::io::AsRawFd;
        const PROT_READ: i32 = 1;
        const MAP_PRIVATE: i32 = 2;
        unsafe extern "C" {
            fn mmap(
                addr: *mut std::ffi::c_void,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                off: isize,
            ) -> *mut std::ffi::c_void;
            fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
        }
        let _ = munmap;
        let file = std::fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        let ptr = unsafe { mmap(std::ptr::null_mut(), len, PROT_READ, MAP_PRIVATE, file.as_raw_fd(), 0) };
        if ptr == (-1isize) as *mut std::ffi::c_void || ptr.is_null() {
            return None;
        }
        Some(Self { ptr, len })
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
    }
}

#[cfg(unix)]
impl Drop for MappedFile {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
        }
        unsafe {
            munmap(self.ptr, self.len);
        }
    }
}

#[cfg(not(unix))]
struct MappedFile {
    bytes: Vec<u8>,
}

#[cfg(not(unix))]
impl MappedFile {
    fn open(path: &str) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        if bytes.is_empty() {
            return None;
        }
        Some(Self { bytes })
    }

    fn as_slice(&self) -> &[u8] {
        &self.bytes
    }
}

pub const MASCOT_SIZE: usize = 28;
const MASCOT_RGBA: &[u8] = include_bytes!("../assets/mascot_28x28.rgba");

pub const CARD_PAD: i32 = 4;
pub const CARD_RADIUS: f32 = 15.0;
pub const TITLEBAR_H: i32 = 36;
pub const HEADER_H: i32 = 50;
pub const ROW_H: i32 = 44;
pub const FOOTER_H: i32 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn action_label(self) -> &'static str {
        match self {
            Self::Dark => "Light",
            Self::Light => "Dark",
        }
    }
}

#[derive(Clone, Copy)]
struct Rgba(u8, u8, u8, u8);

struct Palette {
    bg: Rgba,
    fg: Rgba,
    fg_muted: Rgba,
    fg_dim: Rgba,
    fg_action: Rgba,
    fg_action_hover: Rgba,
    div_top: Rgba,
    div_header: Rgba,
    div_row: Rgba,
    div_footer: Rgba,
    btn_bg: Rgba,
    btn_hover: Rgba,
    btn_fg: Rgba,
    scrollbar: Rgba,
}

impl Palette {
    fn for_theme(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self {
                bg: Rgba(24, 24, 27, 168),
                fg: Rgba(242, 242, 247, 255),
                fg_muted: Rgba(235, 235, 245, 160),
                fg_dim: Rgba(235, 235, 245, 148),
                fg_action: Rgba(235, 235, 245, 198),
                fg_action_hover: Rgba(255, 255, 255, 255),
                div_top: Rgba(255, 255, 255, 26),
                div_header: Rgba(255, 255, 255, 56),
                div_row: Rgba(255, 255, 255, 18),
                div_footer: Rgba(255, 255, 255, 36),
                btn_bg: Rgba(255, 255, 255, 36),
                btn_hover: Rgba(255, 255, 255, 58),
                btn_fg: Rgba(242, 242, 247, 255),
                scrollbar: Rgba(255, 255, 255, 58),
            },
            Theme::Light => Self {
                bg: Rgba(245, 245, 247, 178),
                fg: Rgba(28, 28, 30, 255),
                fg_muted: Rgba(28, 28, 30, 148),
                fg_dim: Rgba(28, 28, 30, 154),
                fg_action: Rgba(28, 28, 30, 190),
                fg_action_hover: Rgba(0, 0, 0, 255),
                div_top: Rgba(0, 0, 0, 26),
                div_header: Rgba(0, 0, 0, 52),
                div_row: Rgba(0, 0, 0, 18),
                div_footer: Rgba(0, 0, 0, 34),
                btn_bg: Rgba(0, 0, 0, 24),
                btn_hover: Rgba(0, 0, 0, 42),
                btn_fg: Rgba(28, 28, 30, 255),
                scrollbar: Rgba(0, 0, 0, 56),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitTarget {
    None,
    DragTitle,
    Resize(u32),
    MinimizeBtn,
    CloseBtn,
    SearchBox,
    Row(usize),
    OpenBtn(usize),
    FooterKey,
    FooterTheme,
    FooterCancelRecord,
}

#[derive(Clone)]
pub struct UiRow {
    pub app_name: String,
    pub closed_at: u64,
}

pub struct RenderState<'a> {
    pub width: i32,
    pub height: i32,
    pub theme: Theme,
    pub search: &'a str,
    pub search_focused: bool,
    pub rows: &'a [UiRow],
    pub now_unix: u64,
    pub scroll_y: i32,
    pub recording_key: bool,
    pub shortcut: &'a str,
    pub hover: &'a HitTarget,
}

pub struct Fonts {
    regular_map: MappedFile,
    bold_map: MappedFile,
}

impl Fonts {
    pub fn load() -> Option<Self> {
        #[cfg(target_os = "linux")]
        let (regular_candidates, bold_candidates): (&[&str], &[&str]) = (
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
                "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/gnu-free/FreeSans.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
                "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
                "/usr/share/fonts/noto/NotoSans-Bold.ttf",
                "/usr/share/fonts/truetype/freefont/FreeSansBold.ttf",
                "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/gnu-free/FreeSansBold.ttf",
            ],
        );
        #[cfg(target_os = "windows")]
        let (regular_candidates, bold_candidates): (&[&str], &[&str]) = (
            &[
                r"C:\Windows\Fonts\segoeui.ttf",
                r"C:\Windows\Fonts\arial.ttf",
                r"C:\Windows\Fonts\calibri.ttf",
            ],
            &[
                r"C:\Windows\Fonts\segoeuib.ttf",
                r"C:\Windows\Fonts\arialbd.ttf",
                r"C:\Windows\Fonts\calibrib.ttf",
            ],
        );
        #[cfg(target_os = "macos")]
        let (regular_candidates, bold_candidates): (&[&str], &[&str]) = (
            &[
                "/System/Library/Fonts/Supplemental/Arial.ttf",
                "/System/Library/Fonts/Helvetica.ttc",
                "/Library/Fonts/Arial.ttf",
            ],
            &[
                "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                "/Library/Fonts/Arial Bold.ttf",
            ],
        );
        let regular_map = regular_candidates.iter().find_map(|p| MappedFile::open(p))?;
        let bold_map = bold_candidates
            .iter()
            .find_map(|p| MappedFile::open(p))
            .or_else(|| regular_candidates.iter().find_map(|p| MappedFile::open(p)))?;
        // Validate TTF headers once up front.
        FontRef::try_from_slice(regular_map.as_slice()).ok()?;
        FontRef::try_from_slice(bold_map.as_slice()).ok()?;
        Some(Self {
            regular_map,
            bold_map,
        })
    }

    fn regular(&self) -> FontRef<'_> {
        FontRef::try_from_slice(self.regular_map.as_slice()).expect("valid regular font")
    }

    fn bold(&self) -> FontRef<'_> {
        FontRef::try_from_slice(self.bold_map.as_slice()).expect("valid bold font")
    }
}

pub fn max_scroll(height: i32, row_count: usize) -> i32 {
    let list_h = (height - 2 * CARD_PAD - TITLEBAR_H - HEADER_H - FOOTER_H).max(0);
    let content_h = (row_count as i32) * ROW_H;
    (content_h - list_h).max(0)
}

pub fn hit_test(state: &RenderState<'_>, x: f64, y: f64) -> HitTarget {
    let w = state.width;
    let h = state.height;
    let xi = x as i32;
    let yi = y as i32;

    // Window edge / corner resize hit zones (xdg_toplevel::ResizeEdge values)
    let edge = 8;
    let near_left = xi >= 0 && xi < edge + CARD_PAD;
    let near_right = xi < w && xi >= w - edge - CARD_PAD;
    let near_top = yi >= 0 && yi < edge + CARD_PAD;
    let near_bottom = yi < h && yi >= h - edge - CARD_PAD;
    let mut mask = 0u32;
    if near_top {
        mask |= 1; // Top
    }
    if near_bottom {
        mask |= 2; // Bottom
    }
    if near_left {
        mask |= 4; // Left
    }
    if near_right {
        mask |= 8; // Right
    }
    // Keep top-right window buttons clickable before checking right/top edge resize
    let cx = CARD_PAD;
    let cy = CARD_PAD;
    let cw = w - 2 * CARD_PAD;
    let ch = h - 2 * CARD_PAD;
    let btn_y = cy + TITLEBAR_H / 2;
    let close_x = cx + cw - 12 - 11;
    let min_x = close_x - 22 - 6;
    if dist_sq(x, y, close_x as f64, btn_y as f64) <= 12.0 * 12.0 {
        return HitTarget::CloseBtn;
    }
    if dist_sq(x, y, min_x as f64, btn_y as f64) <= 12.0 * 12.0 {
        return HitTarget::MinimizeBtn;
    }
    if mask != 0 && (xi < cx + 2 || xi >= cx + cw - 2 || yi < cy + 2 || yi >= cy + ch - 2) {
        return HitTarget::Resize(mask);
    }

    if xi < cx || xi >= cx + cw || yi < cy || yi >= cy + ch {
        return HitTarget::None;
    }
    if yi < cy + TITLEBAR_H {
        return HitTarget::DragTitle;
    }

    // Header search area
    let header_end = cy + TITLEBAR_H + HEADER_H;
    if yi < header_end {
        if xi < cx + 44 {
            return HitTarget::DragTitle;
        }
        return HitTarget::SearchBox;
    }

    // Footer
    let footer_y = cy + ch - FOOTER_H;
    if yi >= footer_y {
        if state.recording_key {
            return HitTarget::FooterCancelRecord;
        }
        let right = cx + cw - 12;
        if xi >= right - 42 && xi <= right + 4 {
            return HitTarget::FooterTheme;
        }
        if xi >= right - 84 && xi < right - 42 {
            return HitTarget::FooterKey;
        }
        return HitTarget::None;
    }

    // List rows
    let rel_y = yi - header_end + state.scroll_y;
    if rel_y >= 0 {
        let idx = (rel_y / ROW_H) as usize;
        if idx < state.rows.len() {
            if xi >= cx + cw - 62 {
                return HitTarget::OpenBtn(idx);
            }
            return HitTarget::Row(idx);
        }
    }
    HitTarget::None
}

fn dist_sq(x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x1 - x2;
    let dy = y1 - y2;
    dx * dx + dy * dy
}

pub fn render(buf: &mut [u8], state: &RenderState<'_>, fonts: &Fonts) {
    let w = state.width as usize;
    let h = state.height as usize;
    if buf.len() < w * h * 4 {
        return;
    }
    buf.fill(0);

    let pal = Palette::for_theme(state.theme);
    let cx = CARD_PAD as f32;
    let cy = CARD_PAD as f32;
    let cw = (state.width - 2 * CARD_PAD) as f32;
    let ch = (state.height - 2 * CARD_PAD) as f32;

    // 1. Rounded translucent card background (anti-aliased SDF)
    fill_rounded_rect(buf, w, h, cx, cy, cw, ch, CARD_RADIUS, pal.bg);

    let cxi = CARD_PAD;
    let cyi = CARD_PAD;
    let cwi = state.width - 2 * CARD_PAD;
    let chi = state.height - 2 * CARD_PAD;

    let font_reg = fonts.regular();
    let font_bold = fonts.bold();

    // 2. Titlebar divider & centered "Again"
    let title_div_y = cyi + TITLEBAR_H - 1;
    fill_rect(buf, w, h, cxi, title_div_y, cwi, 1, pal.div_top);
    let title_w = measure_text(&font_bold, "Again", 13.0);
    let title_x = cxi as f32 + (cwi as f32 - title_w) / 2.0;
    draw_text(
        buf,
        w,
        h,
        &font_bold,
        "Again",
        13.0,
        title_x,
        cyi as f32 + 22.5,
        pal.fg,
        cxi + cwi,
    );

    // Circular − and × buttons
    let btn_cy = (cyi + TITLEBAR_H / 2) as f32;
    let close_cx = (cxi + cwi - 12 - 11) as f32;
    let min_cx = close_cx - 22.0 - 6.0;

    let min_col = if *state.hover == HitTarget::MinimizeBtn {
        pal.btn_hover
    } else {
        pal.btn_bg
    };
    let close_col = if *state.hover == HitTarget::CloseBtn {
        pal.btn_hover
    } else {
        pal.btn_bg
    };
    fill_circle(buf, w, h, min_cx, btn_cy, 11.0, min_col);
    fill_circle(buf, w, h, close_cx, btn_cy, 11.0, close_col);
    // Minus stroke
    draw_line(buf, w, h, min_cx - 3.6, btn_cy + 2.2, min_cx + 3.6, btn_cy + 2.2, 1.4, pal.btn_fg);
    // Close X strokes
    draw_line(buf, w, h, close_cx - 3.1, btn_cy - 3.1, close_cx + 3.1, btn_cy + 3.1, 1.4, pal.btn_fg);
    draw_line(buf, w, h, close_cx + 3.1, btn_cy - 3.1, close_cx - 3.1, btn_cy + 3.1, 1.4, pal.btn_fg);

    // 3. Header: pixel mascot + inline borderless search input + brighter divider
    let header_y = cyi + TITLEBAR_H;
    let header_div_y = header_y + HEADER_H - 1;
    draw_mascot(buf, w, h, cxi + 13, header_y + (HEADER_H - MASCOT_SIZE as i32) / 2);

    let input_x = (cxi + 13 + MASCOT_SIZE as i32 + 10) as f32;
    let input_base_y = header_y as f32 + 30.0;
    let input_max_x = cxi + cwi - 12;
    if state.search.is_empty() {
        draw_text(
            buf,
            w,
            h,
            &font_reg,
            "Search…",
            13.5,
            input_x,
            input_base_y,
            pal.fg_muted,
            input_max_x,
        );
        if state.search_focused {
            fill_rect(buf, w, h, (input_x - 3.0) as i32, header_y + 17, 1, 16, pal.fg);
        }
    } else {
        let drawn_w = draw_text(
            buf,
            w,
            h,
            &font_reg,
            state.search,
            13.5,
            input_x,
            input_base_y,
            pal.fg,
            input_max_x,
        );
        if state.search_focused {
            let caret_x = (input_x + drawn_w + 1.0).min((input_max_x - 1) as f32) as i32;
            fill_rect(buf, w, h, caret_x, header_y + 17, 1, 16, pal.fg);
        }
    }
    fill_rect(buf, w, h, cxi, header_div_y, cwi, 1, pal.div_header);

    // 4. Task list (clipped between header_div_y+1 and footer_y)
    let list_top = header_y + HEADER_H;
    let footer_y = cyi + chi - FOOTER_H;
    let list_h = (footer_y - list_top).max(0);

    if state.rows.is_empty() {
        let empty = if state.search.trim().is_empty() {
            "No recent activity"
        } else {
            "No matches"
        };
        let ew = measure_text(&font_reg, empty, 12.5);
        draw_text(
            buf,
            w,
            h,
            &font_reg,
            empty,
            12.5,
            cxi as f32 + (cwi as f32 - ew) / 2.0,
            list_top as f32 + list_h as f32 / 2.0 + 4.0,
            pal.fg_muted,
            cxi + cwi,
        );
    } else {
        let clip_top = list_top;
        let clip_bot = footer_y - 1;
        let open_w = measure_text(&font_reg, "Open", 12.5);
        let open_x = (cxi + cwi - 16) as f32 - open_w;

        for (idx, row) in state.rows.iter().enumerate() {
            let ry = list_top + (idx as i32) * ROW_H - state.scroll_y;
            if ry + ROW_H <= clip_top || ry >= clip_bot {
                continue;
            }
            let base_y = ry as f32 + 27.0;
            let num_str = format!("{})", idx + 1);
            let num_w = draw_text_clipped(
                buf,
                w,
                h,
                &font_reg,
                &num_str,
                12.5,
                (cxi + 12) as f32,
                base_y,
                pal.fg_dim,
                open_x as i32 - 8,
                clip_top,
                clip_bot,
            );
            let name_w = draw_text_clipped(
                buf,
                w,
                h,
                &font_reg,
                &row.app_name,
                13.0,
                (cxi + 12) as f32 + num_w + 6.0,
                base_y,
                pal.fg,
                open_x as i32 - 10,
                clip_top,
                clip_bot,
            );
            let ago = format!(" ({})", format_ago(state.now_unix, row.closed_at));
            draw_text_clipped(
                buf,
                w,
                h,
                &font_reg,
                &ago,
                11.5,
                (cxi + 12) as f32 + num_w + 6.0 + name_w,
                base_y,
                pal.fg_muted,
                open_x as i32 - 10,
                clip_top,
                clip_bot,
            );
            let open_col = if *state.hover == HitTarget::OpenBtn(idx) {
                pal.fg_action_hover
            } else {
                pal.fg_action
            };
            draw_text_clipped(
                buf,
                w,
                h,
                &font_reg,
                "Open",
                12.5,
                open_x,
                base_y,
                open_col,
                cxi + cwi - 10,
                clip_top,
                clip_bot,
            );
            let div_y = ry + ROW_H - 1;
            if div_y >= clip_top && div_y < clip_bot {
                fill_rect(buf, w, h, cxi, div_y, cwi, 1, pal.div_row);
            }
        }

        // Scrollbar thumb if overflowing
        let content_h = (state.rows.len() as i32) * ROW_H;
        if content_h > list_h && list_h > 8 {
            let thumb_h = ((list_h as f32 * list_h as f32) / content_h as f32).max(20.0);
            let max_s = (content_h - list_h) as f32;
            let frac = (state.scroll_y as f32 / max_s).clamp(0.0, 1.0);
            let thumb_y = list_top as f32 + frac * (list_h as f32 - thumb_h);
            fill_rounded_rect(
                buf,
                w,
                h,
                (cxi + cwi - 6) as f32,
                thumb_y,
                3.0,
                thumb_h,
                1.5,
                pal.scrollbar,
            );
        }
    }

    // 5. Footer bar
    fill_rect(buf, w, h, cxi, footer_y, cwi, 1, pal.div_footer);
    let foot_base_y = footer_y as f32 + 19.0;
    if state.recording_key {
        let right_label = "Press key to change";
        let rw = measure_text(&font_reg, right_label, 10.5);
        let right_x = (cxi + cwi - 12) as f32 - rw;
        draw_text(
            buf,
            w,
            h,
            &font_reg,
            right_label,
            10.5,
            right_x,
            foot_base_y,
            pal.fg,
            cxi + cwi - 8,
        );
        let prefix = "Current shortcut: ";
        let pw = draw_text(
            buf,
            w,
            h,
            &font_reg,
            prefix,
            10.5,
            (cxi + 12) as f32,
            foot_base_y,
            pal.fg_muted,
            right_x as i32 - 8,
        );
        draw_text(
            buf,
            w,
            h,
            &font_bold,
            state.shortcut,
            10.5,
            (cxi + 12) as f32 + pw,
            foot_base_y,
            pal.fg,
            right_x as i32 - 8,
        );
    } else {
        let theme_label = state.theme.action_label();
        let tw = measure_text(&font_reg, theme_label, 11.0);
        let theme_x = (cxi + cwi - 12) as f32 - tw;
        let dot_w = measure_text(&font_reg, " · ", 11.0);
        let dot_x = theme_x - dot_w;
        let kw = measure_text(&font_reg, "Key", 11.0);
        let key_x = dot_x - kw;

        let key_col = if *state.hover == HitTarget::FooterKey {
            pal.fg
        } else {
            pal.fg_dim
        };
        let theme_col = if *state.hover == HitTarget::FooterTheme {
            pal.fg
        } else {
            pal.fg_dim
        };
        draw_text(buf, w, h, &font_reg, "Key", 11.0, key_x, foot_base_y, key_col, cxi + cwi);
        draw_text(buf, w, h, &font_reg, " · ", 11.0, dot_x, foot_base_y, pal.fg_dim, cxi + cwi);
        draw_text(buf, w, h, &font_reg, theme_label, 11.0, theme_x, foot_base_y, theme_col, cxi + cwi);
    }
}

#[inline]
fn blend_pixel(buf: &mut [u8], w: usize, h: usize, x: i32, y: i32, col: Rgba, alpha_mul: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let src_a = (col.3 as f32 / 255.0) * alpha_mul;
    if src_a <= 0.001 {
        return;
    }
    let idx = ((y as usize) * w + (x as usize)) * 4;
    // Wayland WL_SHM_FORMAT_ARGB8888 is little-endian BGRA premultiplied
    let dst_b = buf[idx] as f32 / 255.0;
    let dst_g = buf[idx + 1] as f32 / 255.0;
    let dst_r = buf[idx + 2] as f32 / 255.0;
    let dst_a = buf[idx + 3] as f32 / 255.0;

    let inv = 1.0 - src_a;
    let out_r = (col.0 as f32 / 255.0) * src_a + dst_r * inv;
    let out_g = (col.1 as f32 / 255.0) * src_a + dst_g * inv;
    let out_b = (col.2 as f32 / 255.0) * src_a + dst_b * inv;
    let out_a = src_a + dst_a * inv;

    buf[idx] = (out_b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    buf[idx + 1] = (out_g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    buf[idx + 2] = (out_r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    buf[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
}

fn fill_rect(buf: &mut [u8], w: usize, h: usize, x: i32, y: i32, rw: i32, rh: i32, col: Rgba) {
    for py in y.max(0)..(y + rh).min(h as i32) {
        for px in x.max(0)..(x + rw).min(w as i32) {
            blend_pixel(buf, w, h, px, py, col, 1.0);
        }
    }
}

fn fill_rounded_rect(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x: f32,
    y: f32,
    rw: f32,
    rh: f32,
    r: f32,
    col: Rgba,
) {
    let half_w = rw * 0.5;
    let half_h = rh * 0.5;
    let cx = x + half_w;
    let cy = y + half_h;
    let x0 = (x.floor() as i32 - 1).max(0);
    let y0 = (y.floor() as i32 - 1).max(0);
    let x1 = ((x + rw).ceil() as i32 + 1).min(w as i32);
    let y1 = ((y + rh).ceil() as i32 + 1).min(h as i32);
    for py in y0..y1 {
        let dy = ((py as f32 + 0.5) - cy).abs() - (half_h - r);
        for px in x0..x1 {
            let dx = ((px as f32 + 0.5) - cx).abs() - (half_w - r);
            let ox = dx.max(0.0);
            let oy = dy.max(0.0);
            let dist = (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - r;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(buf, w, h, px, py, col, cov);
            }
        }
    }
}

fn fill_circle(buf: &mut [u8], w: usize, h: usize, cx: f32, cy: f32, r: f32, col: Rgba) {
    let x0 = ((cx - r).floor() as i32 - 1).max(0);
    let y0 = ((cy - r).floor() as i32 - 1).max(0);
    let x1 = ((cx + r).ceil() as i32 + 1).min(w as i32);
    let y1 = ((cy + r).ceil() as i32 + 1).min(h as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            let dx = (px as f32 + 0.5) - cx;
            let dy = (py as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt() - r;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(buf, w, h, px, py, col, cov);
            }
        }
    }
}

fn draw_line(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    col: Rgba,
) {
    let half = thickness * 0.5;
    let vx = x2 - x1;
    let vy = y2 - y1;
    let len_sq = (vx * vx + vy * vy).max(0.0001);
    let x0 = (x1.min(x2) - half - 1.0).floor() as i32;
    let y0 = (y1.min(y2) - half - 1.0).floor() as i32;
    let x_end = (x1.max(x2) + half + 1.0).ceil() as i32;
    let y_end = (y1.max(y2) + half + 1.0).ceil() as i32;
    for py in y0.max(0)..y_end.min(h as i32) {
        for px in x0.max(0)..x_end.min(w as i32) {
            let pxf = px as f32 + 0.5;
            let pyf = py as f32 + 0.5;
            let t = (((pxf - x1) * vx + (pyf - y1) * vy) / len_sq).clamp(0.0, 1.0);
            let dx = pxf - (x1 + t * vx);
            let dy = pyf - (y1 + t * vy);
            let dist = (dx * dx + dy * dy).sqrt() - half;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(buf, w, h, px, py, col, cov);
            }
        }
    }
}

fn draw_mascot(buf: &mut [u8], w: usize, h: usize, ox: i32, oy: i32) {
    for sy in 0..MASCOT_SIZE {
        for sx in 0..MASCOT_SIZE {
            let i = (sy * MASCOT_SIZE + sx) * 4;
            let col = Rgba(
                MASCOT_RGBA[i],
                MASCOT_RGBA[i + 1],
                MASCOT_RGBA[i + 2],
                MASCOT_RGBA[i + 3],
            );
            if col.3 > 0 {
                blend_pixel(buf, w, h, ox + sx as i32, oy + sy as i32, col, 1.0);
            }
        }
    }
}

fn format_ago(now: u64, closed_at: u64) -> String {
    let diff = now.saturating_sub(closed_at);
    if diff < 60 {
        format!("{diff}s")
    } else if diff < 3600 {
        format!("{}m", diff / 60)
    } else if diff < 86_400 {
        format!("{}h", diff / 3600)
    } else {
        format!("{}d", diff / 86_400)
    }
}

fn measure_text(font: &FontRef<'_>, text: &str, size: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut x = 0.0;
    for ch in text.chars() {
        x += scaled.h_advance(scaled.glyph_id(ch));
    }
    x
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    buf: &mut [u8],
    w: usize,
    h: usize,
    font: &FontRef<'_>,
    text: &str,
    size: f32,
    start_x: f32,
    baseline_y: f32,
    col: Rgba,
    max_x: i32,
) -> f32 {
    draw_text_clipped(buf, w, h, font, text, size, start_x, baseline_y, col, max_x, 0, h as i32)
}

#[allow(clippy::too_many_arguments)]
fn draw_text_clipped(
    buf: &mut [u8],
    w: usize,
    h: usize,
    font: &FontRef<'_>,
    text: &str,
    size: f32,
    start_x: f32,
    baseline_y: f32,
    col: Rgba,
    max_x: i32,
    clip_top: i32,
    clip_bot: i32,
) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut x = start_x;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        let adv = scaled.h_advance(gid);
        if x + adv > max_x as f32 {
            break;
        }
        let glyph = gid.with_scale_and_position(PxScale::from(size), ab_glyph::point(x, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let ox = bounds.min.x as i32;
            let oy = bounds.min.y as i32;
            outlined.draw(|dx, dy, cov| {
                let px = ox + dx as i32;
                let py = oy + dy as i32;
                if cov > 0.01 && px < max_x && py >= clip_top && py < clip_bot {
                    blend_pixel(buf, w, h, px, py, col, cov);
                }
            });
        }
        x += adv;
    }
    x - start_x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state<'a>(rows: &'a [UiRow], hover: &'a HitTarget) -> RenderState<'a> {
        RenderState {
            width: 306,
            height: 394,
            theme: Theme::Dark,
            search: "",
            search_focused: false,
            rows,
            now_unix: 1000,
            scroll_y: 0,
            recording_key: false,
            shortcut: "Ctrl+Shift+Y",
            hover,
        }
    }

    #[test]
    fn formats_compact_relative_times() {
        assert_eq!(format_ago(1000, 995), "5s");
        assert_eq!(format_ago(1000, 880), "2m");
        assert_eq!(format_ago(10_000, 2_800), "2h");
        assert_eq!(format_ago(200_000, 0), "2d");
    }

    #[test]
    fn hit_tests_buttons_rows_footer_and_resize_edges() {
        let rows = vec![UiRow {
            app_name: "Files".to_string(),
            closed_at: 990,
        }];
        let st = sample_state(&rows, &HitTarget::None);
        assert_eq!(hit_test(&st, 2.0, 200.0), HitTarget::Resize(4));
        assert_eq!(hit_test(&st, 304.0, 392.0), HitTarget::Resize(10));
        assert_eq!(hit_test(&st, 150.0, 20.0), HitTarget::DragTitle);
        assert_eq!(hit_test(&st, 150.0, 65.0), HitTarget::SearchBox);
        assert_eq!(hit_test(&st, 120.0, 110.0), HitTarget::Row(0));
        assert_eq!(hit_test(&st, 270.0, 110.0), HitTarget::OpenBtn(0));
        assert_eq!(hit_test(&st, 280.0, 375.0), HitTarget::FooterTheme);
        assert_eq!(hit_test(&st, 240.0, 375.0), HitTarget::FooterKey);
    }

    #[test]
    fn renders_both_themes_when_fonts_available() {
        let Some(fonts) = Fonts::load() else {
            return;
        };
        let rows = vec![UiRow {
            app_name: "Terminal".to_string(),
            closed_at: 988,
        }];
        let mut buf = vec![0u8; 306 * 394 * 4];
        for theme in [Theme::Dark, Theme::Light] {
            let mut st = sample_state(&rows, &HitTarget::None);
            st.theme = theme;
            render(&mut buf, &st, &fonts);
            // Center of the card must be non-transparent
            let center_alpha = buf[(197 * 306 + 153) * 4 + 3];
            assert!(center_alpha > 0);
        }
    }
}
