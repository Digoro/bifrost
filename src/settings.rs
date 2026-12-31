//! Persistent settings (`%APPDATA%\bifrost\settings.ini`), key names,
//! system-theme detection and the "start with Windows" registry switch.

use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::*;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum View {
    #[default]
    Thumbs,
    Icons,
    Titles,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Modifier {
    #[default]
    Alt,
    Ctrl,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub view: View,
    /// Shrink previews (then fall back to icons, then titles) as windows pile up.
    pub auto_scale: bool,
    pub include_minimized: bool,
    /// Only list windows on the monitor the mouse cursor is on.
    pub monitor_only: bool,
    pub theme: Theme,
    pub trigger_mod: Modifier,
    pub trigger_key: u16,
    pub close_key: u16,
    pub minimize_key: u16,
    /// Modifier + this key lists every window, minimised and other monitors included.
    pub all_key: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            view: View::Thumbs,
            auto_scale: true,
            include_minimized: false,
            monitor_only: false,
            theme: Theme::System,
            trigger_mod: Modifier::Alt,
            trigger_key: 0x09, // Tab
            close_key: 0x2E,   // Delete
            minimize_key: 0x24, // Home
            all_key: 0xC0,     // `
        }
    }
}

pub const TRIGGER_KEYS: &[(&str, u16)] =
    &[("Tab", 0x09), ("`", 0xC0), ("Space", 0x20), ("Q", 0x51), ("E", 0x45)];
pub const MIN_KEYS: &[(&str, u16)] =
    &[("Home", 0x24), ("M", 0x4D), ("N", 0x4E), ("PageDown", 0x22), ("PageUp", 0x21), ("직접 지정…", 0)];
pub const CLOSE_KEYS: &[(&str, u16)] =
    &[("Delete", 0x2E), ("W", 0x57), ("X", 0x58), ("End", 0x23), ("Insert", 0x2D), ("직접 지정…", 0)];

/// "Off" value for an optional shortcut (no real key has this code).
pub const KEY_NONE: u16 = 0xFF;
pub const ALL_KEYS: &[(&str, u16)] =
    &[("`", 0xC0), ("Q", 0x51), ("A", 0x41), ("Space", 0x20), ("사용 안 함", KEY_NONE), ("직접 지정…", 0)];

pub fn key_name(vk: u16) -> String {
    for t in [TRIGGER_KEYS, CLOSE_KEYS, MIN_KEYS, ALL_KEYS] {
        if let Some((n, _)) = t.iter().find(|(_, v)| *v == vk) {
            return n.to_string();
        }
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        0x08 => "Backspace".into(),
        _ => format!("0x{vk:02X}"),
    }
}

/// Accepts names from the dialog tables, single letters/digits, F1–F12, Backspace.
pub fn parse_key(s: &str) -> Option<u16> {
    let s = s.trim();
    for t in [TRIGGER_KEYS, CLOSE_KEYS, MIN_KEYS, ALL_KEYS] {
        if let Some((_, v)) = t.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
            return Some(*v);
        }
    }
    let u = s.to_ascii_uppercase();
    if u.len() == 1 {
        let c = u.as_bytes()[0];
        if c.is_ascii_digit() || c.is_ascii_uppercase() {
            return Some(c as u16);
        }
    }
    if let Some(n) = u.strip_prefix('F').and_then(|r| r.parse::<u16>().ok()) {
        if (1..=12).contains(&n) {
            return Some(0x6F + n);
        }
    }
    if let Some(h) = u.strip_prefix("0X") {
        return u16::from_str_radix(h, 16).ok().filter(|v| *v != 0 && *v < 0xFF);
    }
    (u == "BACKSPACE").then_some(0x08)
}

impl Settings {
    fn path() -> PathBuf {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
            .join("bifrost")
            .join("settings.ini")
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        let Ok(text) = fs::read_to_string(Self::path()) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            let lv = v.to_ascii_lowercase();
            match k.trim() {
                "view" => {
                    s.view = match lv.as_str() {
                        "icons" => View::Icons,
                        "titles" => View::Titles,
                        _ => View::Thumbs,
                    }
                }
                "auto_scale" => s.auto_scale = lv == "true",
                "include_minimized" => s.include_minimized = lv == "true",
                "monitor_only" => s.monitor_only = lv == "true",
                "theme" => {
                    s.theme = match lv.as_str() {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => Theme::System,
                    }
                }
                "trigger_modifier" => {
                    s.trigger_mod = if lv == "ctrl" { Modifier::Ctrl } else { Modifier::Alt }
                }
                "trigger_key" => s.trigger_key = parse_key(v).unwrap_or(s.trigger_key),
                "close_key" => s.close_key = parse_key(v).unwrap_or(s.close_key),
                "minimize_key" => s.minimize_key = parse_key(v).unwrap_or(s.minimize_key),
                "all_key" => s.all_key = parse_key(v).unwrap_or(s.all_key),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let view = match self.view {
            View::Thumbs => "thumbnails",
            View::Icons => "icons",
            View::Titles => "titles",
        };
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        let text = format!(
            "view={view}\nauto_scale={}\ninclude_minimized={}\nmonitor_only={}\ntheme={theme}\ntrigger_modifier={}\ntrigger_key={}\nclose_key={}\nminimize_key={}\nall_key={}\n",
            self.auto_scale,
            self.include_minimized,
            self.monitor_only,
            if self.trigger_mod == Modifier::Ctrl { "ctrl" } else { "alt" },
            key_name(self.trigger_key),
            key_name(self.close_key),
            key_name(self.minimize_key),
            key_name(self.all_key),
        );
        let p = Self::path();
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(p, text);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn system_is_light() -> bool {
    unsafe {
        let mut v: u32 = 1;
        let mut size = 4u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut v as *mut _ as *mut c_void,
            &mut size,
        );
        r != 0 || v != 0
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn autostart_get() -> bool {
    unsafe {
        let mut hk: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_READ, &mut hk) != 0 {
            return false;
        }
        let r = RegQueryValueExW(hk, wide("bifrost").as_ptr(), null(), null_mut(), null_mut(), null_mut());
        RegCloseKey(hk);
        r == 0
    }
}

pub fn autostart_set(on: bool) {
    unsafe {
        let mut hk: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_WRITE, &mut hk) != 0 {
            return;
        }
        let name = wide("bifrost");
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let v = wide(&format!("\"{}\"", exe.display()));
                RegSetValueExW(hk, name.as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
            }
        } else {
            RegDeleteValueW(hk, name.as_ptr());
        }
        RegCloseKey(hk);
    }
}
