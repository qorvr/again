// Minimal safe wrapper around the system `libxkbcommon` library.
//
// Turns raw Wayland key codes into real characters, key names, and active
// modifier flags (Ctrl/Shift/Alt/Super) using the user's actual keyboard layout.
// Also formats recorded combos into strings like `Ctrl+Shift+Y` while ignoring
// lone modifiers and lock keys like CapsLock.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::unix::io::RawFd;
use std::ptr;

#[repr(C)]
struct XkbContext(c_void);
#[repr(C)]
struct XkbKeymap(c_void);
#[repr(C)]
struct XkbState(c_void);

#[link(name = "xkbcommon")]
unsafe extern "C" {
    fn xkb_context_new(flags: u32) -> *mut XkbContext;
    fn xkb_context_unref(context: *mut XkbContext);
    fn xkb_keymap_new_from_string(
        context: *mut XkbContext,
        string: *const c_char,
        format: u32,
        flags: u32,
    ) -> *mut XkbKeymap;
    fn xkb_keymap_unref(keymap: *mut XkbKeymap);
    fn xkb_state_new(keymap: *mut XkbKeymap) -> *mut XkbState;
    fn xkb_state_unref(state: *mut XkbState);
    fn xkb_state_update_mask(
        state: *mut XkbState,
        depressed_mods: u32,
        latched_mods: u32,
        locked_mods: u32,
        depressed_layout: u32,
        latched_layout: u32,
        locked_layout: u32,
    ) -> u32;
    fn xkb_state_key_get_one_sym(state: *mut XkbState, key: u32) -> u32;
    fn xkb_state_key_get_utf8(state: *mut XkbState, key: u32, buffer: *mut c_char, size: usize) -> c_int;
    fn xkb_state_mod_name_is_active(state: *mut XkbState, name: *const c_char, type_: u32) -> c_int;
    fn xkb_keysym_get_name(keysym: u32, buffer: *mut c_char, size: usize) -> c_int;
}

const PROT_READ: c_int = 1;
const MAP_PRIVATE: c_int = 2;

unsafe extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: isize) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
}

const XKB_KEYMAP_FORMAT_TEXT_V1: u32 = 1;
const XKB_STATE_MODS_EFFECTIVE: u32 = 1 << 3;

pub struct Xkb {
    ctx: *mut XkbContext,
    keymap: *mut XkbKeymap,
    state: *mut XkbState,
}

unsafe impl Send for Xkb {}

#[derive(Debug, Clone)]
pub struct KeyEvent {
    pub keysym: u32,
    pub name: String,
    pub utf8: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_: bool,
}

impl Xkb {
    pub fn new() -> Option<Self> {
        let ctx = unsafe { xkb_context_new(0) };
        if ctx.is_null() {
            return None;
        }
        Some(Self {
            ctx,
            keymap: ptr::null_mut(),
            state: ptr::null_mut(),
        })
    }

    pub fn load_keymap_fd(&mut self, fd: RawFd, size: usize) -> bool {
        if size == 0 {
            return false;
        }
        let ptr = unsafe { mmap(ptr::null_mut(), size, PROT_READ, MAP_PRIVATE, fd, 0) };
        if ptr == (-1isize) as *mut c_void || ptr.is_null() {
            return false;
        }
        let keymap = unsafe {
            xkb_keymap_new_from_string(self.ctx, ptr as *const c_char, XKB_KEYMAP_FORMAT_TEXT_V1, 0)
        };
        unsafe {
            munmap(ptr, size);
        }
        if keymap.is_null() {
            return false;
        }
        let state = unsafe { xkb_state_new(keymap) };
        if state.is_null() {
            unsafe { xkb_keymap_unref(keymap) };
            return false;
        }
        unsafe {
            if !self.state.is_null() {
                xkb_state_unref(self.state);
            }
            if !self.keymap.is_null() {
                xkb_keymap_unref(self.keymap);
            }
        }
        self.keymap = keymap;
        self.state = state;
        true
    }

    pub fn update_mods(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        if self.state.is_null() {
            return;
        }
        unsafe {
            xkb_state_update_mask(self.state, depressed, latched, locked, 0, 0, group);
        }
    }

    pub fn key_event(&self, evdev_key: u32) -> Option<KeyEvent> {
        if self.state.is_null() {
            return None;
        }
        let keycode = evdev_key + 8;
        let keysym = unsafe { xkb_state_key_get_one_sym(self.state, keycode) };
        let mut utf8_buf = [0u8; 32];
        let n = unsafe {
            xkb_state_key_get_utf8(
                self.state,
                keycode,
                utf8_buf.as_mut_ptr() as *mut c_char,
                utf8_buf.len(),
            )
        };
        let utf8 = if n > 0 {
            let len = (n as usize).min(utf8_buf.len() - 1);
            String::from_utf8_lossy(&utf8_buf[..len]).into_owned()
        } else {
            String::new()
        };

        let mut name_buf = [0u8; 64];
        let name_n = unsafe {
            xkb_keysym_get_name(keysym, name_buf.as_mut_ptr() as *mut c_char, name_buf.len())
        };
        let name = if name_n > 0 {
            unsafe { CStr::from_ptr(name_buf.as_ptr() as *const c_char) }
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        };

        let mod_active = |m: &CStr| -> bool {
            unsafe { xkb_state_mod_name_is_active(self.state, m.as_ptr(), XKB_STATE_MODS_EFFECTIVE) > 0 }
        };

        Some(KeyEvent {
            keysym,
            name,
            utf8,
            ctrl: mod_active(c"Control"),
            shift: mod_active(c"Shift"),
            alt: mod_active(c"Mod1"),
            super_: mod_active(c"Mod4"),
        })
    }
}

impl Drop for Xkb {
    fn drop(&mut self) {
        unsafe {
            if !self.state.is_null() {
                xkb_state_unref(self.state);
            }
            if !self.keymap.is_null() {
                xkb_keymap_unref(self.keymap);
            }
            if !self.ctx.is_null() {
                xkb_context_unref(self.ctx);
            }
        }
    }
}

pub fn format_shortcut(ev: &KeyEvent) -> Option<String> {
    let n = ev.name.as_str();
    if matches!(
        n,
        "Control_L"
            | "Control_R"
            | "Shift_L"
            | "Shift_R"
            | "Alt_L"
            | "Alt_R"
            | "Meta_L"
            | "Meta_R"
            | "Super_L"
            | "Super_R"
            | "Caps_Lock"
            | "Num_Lock"
            | "Scroll_Lock"
            | "ISO_Level3_Shift"
            | "NoSymbol"
            | ""
    ) {
        return None;
    }
    let mut mods = Vec::new();
    if ev.super_ {
        mods.push("Super");
    }
    if ev.ctrl {
        mods.push("Ctrl");
    }
    if ev.alt {
        mods.push("Alt");
    }
    if ev.shift {
        mods.push("Shift");
    }
    if mods.is_empty() {
        return None;
    }
    let key = match n {
        "space" => "Space".to_string(),
        "Return" => "Return".to_string(),
        "BackSpace" => "BackSpace".to_string(),
        "Tab" => "Tab".to_string(),
        "Delete" => "Delete".to_string(),
        "Up" | "Down" | "Left" | "Right" => n.to_string(),
        s if s.len() == 1 => s.to_uppercase(),
        s if s.starts_with('F') && s[1..].parse::<u8>().is_ok() => s.to_string(),
        other => other.to_string(),
    };
    mods.push(&key);
    Some(mods.join("+"))
}
