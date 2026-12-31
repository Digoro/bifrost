//! Switcher state, window enumeration, layout, DWM thumbnails, painting and
//! the overlay window procedure.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, AtomicU16, AtomicU8, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::settings::*;

pub const WM_NEXT: u32 = WM_APP + 1; // wparam: 1 = backwards
pub const WM_COMMIT: u32 = WM_APP + 2;
pub const WM_CANCEL: u32 = WM_APP + 3;
pub const WM_TRAY: u32 = WM_APP + 4;
pub const WM_CLOSE_SEL: u32 = WM_APP + 5;
pub const WM_SEARCH: u32 = WM_APP + 6; // wparam: first typed char (or 0)
pub const WM_MIN_SEL: u32 = WM_APP + 7;
pub const WM_TOGGLE_ALL: u32 = WM_APP + 8; // wparam: 1 = backwards

const TIMER_SHOW: usize = 1;
const SHOW_DELAY_MS: u32 = 90; // quick taps switch without flashing the UI
const IDC_EDIT: usize = 100;
const CMD_QUIT: usize = 1;
const CMD_SETTINGS: usize = 2;

/// 0 = idle, 1 = modifier held (switching), 2 = search mode (modifier released).
pub static MODE: AtomicU8 = AtomicU8::new(0);
pub static OVERLAY: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
pub static TRIG_MOD: AtomicU8 = AtomicU8::new(0); // 0 = Alt, 1 = Ctrl
pub static TRIG_KEY: AtomicU16 = AtomicU16::new(0x09);
pub static CLOSE_KEY: AtomicU16 = AtomicU16::new(0x2E);
pub static MIN_KEY: AtomicU16 = AtomicU16::new(0x24);
pub static ALL_KEY: AtomicU16 = AtomicU16::new(0xC0);

pub struct Item {
    pub hwnd: HWND,
    pub title: Vec<u16>,
    pub icon: HICON,
    pub owned_icon: bool,
    pub img: crate::gfx::Bmp,   // sharp, high-resolution icon for drawing
    pub img_cached: bool,       // shared exe-icon cache entry: do not dispose
    pub thumb: isize,
    pub minimized: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Colors {
    bg: u32,
    panel: u32,
    sel: u32,
    text: u32,
    dim: u32,
    border: u32,
    accent: u32,
}

#[derive(Clone, Copy, Default)]
pub struct Layout {
    mode: View,
    cell_w: i32,
    cell_h: i32,
    cols: usize,
    rows: usize,
    rows_vis: usize,
    pad: i32,
    bar: i32,
    cp: i32, // inner cell padding
    w: i32,
    h: i32,
    gx: i32,
    tw: i32,
    th: i32,
}

pub struct State {
    pub cfg: Settings,
    items: Vec<Item>,
    view: Vec<usize>, // filtered items, as indices into `items`
    sel: usize,       // position in `view`
    first_row: usize,
    visible: bool,
    searching: bool,
    all: bool, // every window is listed right now (toggled with the "all" key)
    prev_fg: HWND,
    lay: Layout,
    scale: f32,
    font: HFONT,
    colors: Colors,
    edit_brush: HBRUSH,
    edit: HWND,
    demo: bool, // offscreen README renderings: draw mock previews
    hover: Option<usize>, // card under the mouse (position in `view`)
    hover_btn: u8,        // 0 none, 1 minimise, 2 close
    tracking: bool,
}

impl State {
    fn new() -> Self {
        Self {
            cfg: Settings::default(),
            items: Vec::new(),
            view: Vec::new(),
            sel: 0,
            first_row: 0,
            visible: false,
            searching: false,
            all: false,
            prev_fg: null_mut(),
            lay: Layout::default(),
            scale: 0.0,
            font: null_mut(),
            colors: Colors::default(),
            edit_brush: null_mut(),
            edit: null_mut(),
            demo: false,
            hover: None,
            hover_btn: 0,
            tracking: false,
        }
    }
}

thread_local! { pub static ST: RefCell<State> = RefCell::new(State::new()); }

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// Push settings to the state and to the atomics the keyboard hook reads.
pub fn set_settings(cfg: Settings) {
    TRIG_MOD.store((cfg.trigger_mod == Modifier::Ctrl) as u8, Ordering::Relaxed);
    TRIG_KEY.store(cfg.trigger_key, Ordering::Relaxed);
    CLOSE_KEY.store(cfg.close_key, Ordering::Relaxed);
    MIN_KEY.store(cfg.minimize_key, Ordering::Relaxed);
    ALL_KEY.store(cfg.all_key, Ordering::Relaxed);
    ST.with(|c| c.borrow_mut().cfg = cfg);
}

pub fn current_settings() -> Settings {
    ST.with(|c| c.borrow().cfg.clone())
}

// ───────────────────────── window filtering ─────────────────────────

unsafe fn class_name(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = GetClassNameW(h, b.as_mut_ptr(), 64);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

unsafe fn is_switchable(h: HWND, include_min: bool) -> bool {
    if h == OVERLAY.load(Ordering::Relaxed) || IsWindowVisible(h) == 0 {
        return false;
    }
    if !include_min && IsIconic(h) != 0 {
        return false;
    }
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    let app = ex & WS_EX_APPWINDOW != 0;
    if (ex & WS_EX_TOOLWINDOW != 0 && !app) || ex & WS_EX_NOACTIVATE != 0 {
        return false;
    }
    if !GetWindow(h, GW_OWNER).is_null() && !app {
        return false;
    }
    // Hidden UWP frames / windows on other virtual desktops are "cloaked".
    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(h, 14 /* DWMWA_CLOAKED */, &mut cloaked as *mut _ as _, 4) == 0
        && cloaked != 0
    {
        return false;
    }
    if GetWindowTextLengthW(h) == 0 {
        return false;
    }
    if IsIconic(h) == 0 {
        let mut r: RECT = zeroed();
        GetWindowRect(h, &mut r);
        if r.right <= r.left || r.bottom <= r.top {
            return false;
        }
    }
    !matches!(
        class_name(h).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow"
    )
}

struct EnumCtx {
    v: Vec<HWND>,
    include_min: bool,
    mon: HMONITOR, // null = every monitor
}

unsafe extern "system" fn enum_proc(h: HWND, lp: LPARAM) -> i32 {
    let ctx = &mut *(lp as *mut EnumCtx);
    if is_switchable(h, ctx.include_min)
        && (ctx.mon.is_null() || MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) == ctx.mon)
    {
        ctx.v.push(h);
    }
    1
}

fn enumerate(include_min: bool, mon: HMONITOR) -> Vec<HWND> {
    let mut ctx = EnumCtx { v: Vec::new(), include_min, mon };
    unsafe { EnumWindows(Some(enum_proc), &mut ctx as *mut _ as LPARAM) };
    ctx.v
}

unsafe fn cursor_monitor() -> HMONITOR {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
}

// ───────────────────────── icon / title ─────────────────────────

unsafe fn exe_icon(h: HWND) -> HICON {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if p.is_null() {
        return null_mut();
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(p);
    if ok == 0 {
        return null_mut();
    }
    let mut large: HICON = null_mut();
    if ExtractIconExW(buf.as_ptr(), 0, &mut large, null_mut(), 1) >= 1 { large } else { null_mut() }
}

/// Returns (icon, caller_must_destroy).
unsafe fn window_icon(h: HWND) -> (HICON, bool) {
    for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
        let mut r: usize = 0;
        SendMessageTimeoutW(h, WM_GETICON, kind as usize, 0, SMTO_ABORTIFHUNG, 30, &mut r);
        if r != 0 {
            return (r as HICON, false);
        }
    }
    for idx in [GCLP_HICON, GCLP_HICONSM] {
        let i = GetClassLongPtrW(h, idx);
        if i != 0 {
            return (i as HICON, false);
        }
    }
    let i = exe_icon(h);
    if !i.is_null() {
        return (i, true);
    }
    (LoadIconW(null_mut(), IDI_APPLICATION), false)
}

unsafe fn title_of(h: HWND) -> Vec<u16> {
    let mut b = [0u16; 256];
    let n = GetWindowTextW(h, b.as_mut_ptr(), 256);
    b[..n.max(0) as usize].to_vec()
}

// ───────────────────────── layout ─────────────────────────

fn fit(n: usize, cw: i32, ch: i32, max_w: i32, max_h: i32) -> (usize, usize, bool) {
    let cols = ((max_w / cw).max(1) as usize).min(n);
    let rows = n.div_ceil(cols);
    (cols, rows, rows as i32 * ch <= max_h)
}

/// Picks the richest view that fits the monitor. With `auto_scale`, previews
/// shrink first, then give way to icons, then to a plain title list.
fn compute_layout(cfg: &Settings, n: usize, mw: i32, mh: i32, k: f32, search: bool) -> Layout {
    let s = |v: f32| (v * k) as i32;
    let pad = s(16.0);
    let cp = s(8.0);
    let max_w = mw * 88 / 100 - 2 * pad;
    // The bottom bar only exists for the search box and the icon view's title.
    let bar_for = |m: View| if search || m == View::Icons { s(44.0) } else { 0 };
    let n = n.max(1);
    let mut mode = cfg.view;

    let (cw, ch, cols, rows, tw, th);
    loop {
        let max_h = mh * 80 / 100 - 2 * pad - bar_for(mode);
        // (cell_w, cell_h, cols, rows, tw, th, fits)
        let mut best: Option<(i32, i32, usize, usize, i32, i32, bool)> = None;
        match mode {
            View::Thumbs => {
                let cands: Vec<i32> =
                    if cfg.auto_scale { (140..=320).rev().step_by(20).collect() } else { vec![280] };
                for twl in cands {
                    let (t_w, t_h) = (s(twl as f32), s(twl as f32) * 5 / 8);
                    let (c_w, c_h) = (t_w + 2 * cp, t_h + s(34.0) + 2 * cp);
                    let (c, r, ok) = fit(n, c_w, c_h, max_w, max_h);
                    best = Some((c_w, c_h, c, r, t_w, t_h, ok));
                    if ok {
                        break;
                    }
                }
            }
            View::Icons => {
                let cands: Vec<i32> =
                    if cfg.auto_scale { (56..=96).rev().step_by(8).collect() } else { vec![96] };
                for sl in cands {
                    let c_w = s(sl as f32);
                    let (c, r, ok) = fit(n, c_w, c_w, max_w, max_h);
                    best = Some((c_w, c_w, c, r, 0, 0, ok));
                    if ok {
                        break;
                    }
                }
            }
            View::Titles => {
                let cands: Vec<i32> =
                    if cfg.auto_scale { (22..=32).rev().step_by(2).collect() } else { vec![32] };
                for rl in cands {
                    let (c_w, c_h) = (s(560.0).min(max_w), s(rl as f32));
                    let ok = n as i32 * c_h <= max_h;
                    best = Some((c_w, c_h, 1, n, 0, 0, ok));
                    if ok {
                        break;
                    }
                }
            }
        }
        let b = best.unwrap();
        if !b.6 && cfg.auto_scale && mode != View::Titles {
            mode = if mode == View::Thumbs { View::Icons } else { View::Titles };
            continue;
        }
        (cw, ch, cols, rows, tw, th) = (b.0, b.1, b.2, b.3, b.4, b.5);
        break;
    }
    let bar = bar_for(mode);
    let max_h = mh * 80 / 100 - 2 * pad - bar;
    let rows_vis = rows.min((max_h / ch).max(1) as usize);
    let w = (cols as i32 * cw + 2 * pad).max(s(380.0));
    let h = rows_vis as i32 * ch + 2 * pad + bar;
    Layout { mode, cell_w: cw, cell_h: ch, cols, rows, rows_vis, pad, bar, cp, w, h, gx: (w - cols as i32 * cw) / 2, tw, th }
}

fn item_rect(l: &Layout, first_row: usize, vi: usize) -> Option<RECT> {
    let (row, col) = (vi / l.cols, vi % l.cols);
    if row < first_row || row >= first_row + l.rows_vis {
        return None;
    }
    let left = l.gx + col as i32 * l.cell_w;
    let top = l.pad + (row - first_row) as i32 * l.cell_h;
    Some(RECT { left, top, right: left + l.cell_w, bottom: top + l.cell_h })
}

fn thumb_box(l: &Layout, c: &RECT) -> RECT {
    // The preview sits under the title row, flush with the bottom padding.
    RECT { left: c.left + l.cp, top: c.bottom - l.cp - l.th, right: c.left + l.cp + l.tw, bottom: c.bottom - l.cp }
}

fn ensure_visible(s: &mut State) {
    let l = s.lay;
    if l.cols == 0 || l.rows_vis == 0 {
        return;
    }
    let row = s.sel / l.cols;
    if row < s.first_row {
        s.first_row = row;
    } else if row >= s.first_row + l.rows_vis {
        s.first_row = row + 1 - l.rows_vis;
    }
    s.first_row = s.first_row.min(l.rows.saturating_sub(l.rows_vis));
}

// ───────────────────────── DWM thumbnails ─────────────────────────

unsafe fn set_thumb(t: isize, r: Option<RECT>) {
    let mut p: DWM_THUMBNAIL_PROPERTIES = zeroed();
    match r {
        Some(rc) => {
            p.dwFlags = 0x1 | 0x4 | 0x8; // RECTDESTINATION | OPACITY | VISIBLE
            p.rcDestination = rc;
            p.opacity = 255;
            p.fVisible = 1;
        }
        None => {
            p.dwFlags = 0x8;
            p.fVisible = 0;
        }
    }
    DwmUpdateThumbnailProperties(t, &p);
}

unsafe fn fit_rect(t: isize, b: RECT) -> RECT {
    let mut sz: SIZE = zeroed();
    DwmQueryThumbnailSourceSize(t, &mut sz);
    if sz.cx <= 0 || sz.cy <= 0 {
        return b;
    }
    let (bw, bh) = ((b.right - b.left) as f64, (b.bottom - b.top) as f64);
    let sc = (bw / sz.cx as f64).min(bh / sz.cy as f64);
    let (w, h) = ((sz.cx as f64 * sc) as i32, (sz.cy as f64 * sc) as i32);
    let x = b.left + (bw as i32 - w) / 2;
    let y = b.top + (bh as i32 - h) / 2;
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

unsafe fn place_thumbs(hwnd: HWND, s: &mut State) {
    let l = s.lay;
    let want = l.mode == View::Thumbs && s.visible;
    let mut boxes: Vec<Option<RECT>> = vec![None; s.items.len()];
    if want {
        for (vi, &ii) in s.view.iter().enumerate() {
            if let Some(c) = item_rect(&l, s.first_row, vi) {
                boxes[ii] = Some(thumb_box(&l, &c));
            }
        }
    }
    for (ii, it) in s.items.iter_mut().enumerate() {
        if !want {
            if it.thumb != 0 {
                DwmUnregisterThumbnail(it.thumb);
                it.thumb = 0;
            }
            continue;
        }
        if it.thumb == 0 && !it.minimized {
            let mut t: isize = 0;
            if DwmRegisterThumbnail(hwnd, it.hwnd, &mut t) == 0 {
                it.thumb = t;
            }
        }
        if it.thumb != 0 {
            match boxes[ii] {
                Some(b) => set_thumb(it.thumb, Some(fit_rect(it.thumb, b))),
                None => set_thumb(it.thumb, None),
            }
        }
    }
}

// ───────────────────────── state transitions ─────────────────────────

unsafe fn free_item(it: &mut Item) {
    if it.thumb != 0 {
        DwmUnregisterThumbnail(it.thumb);
        it.thumb = 0;
    }
    if !it.img_cached {
        crate::gfx::dispose(it.img);
    }
    it.img = null_mut();
    if it.owned_icon && !it.icon.is_null() {
        DestroyIcon(it.icon);
    }
}

unsafe fn free_items(s: &mut State) {
    for it in s.items.iter_mut() {
        free_item(it);
    }
    s.items.clear();
    s.view.clear();
    s.sel = 0;
    s.first_row = 0;
    s.visible = false;
}

unsafe fn refresh_colors(s: &mut State) {
    let light = resolve_light(s.cfg.theme);
    s.colors = if light {
        Colors { bg: rgb(255, 255, 255), panel: rgb(244, 244, 245), sel: rgb(228, 228, 231), text: rgb(9, 9, 11), dim: rgb(113, 113, 122), border: rgb(228, 228, 231), accent: rgb(37, 48, 245) }
    } else {
        Colors { bg: rgb(9, 9, 11), panel: rgb(24, 24, 27), sel: rgb(39, 39, 42), text: rgb(250, 250, 250), dim: rgb(161, 161, 170), border: rgb(39, 39, 42), accent: rgb(122, 134, 255) }
    };
    if !s.edit_brush.is_null() {
        DeleteObject(s.edit_brush);
    }
    s.edit_brush = CreateSolidBrush(s.colors.panel);
}

pub unsafe fn activate(h: HWND) {
    if IsWindow(h) == 0 {
        return;
    }
    if IsIconic(h) != 0 {
        ShowWindow(h, SW_RESTORE);
    }
    let cur = GetCurrentThreadId();
    let fg_tid = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
    let attach = fg_tid != 0 && fg_tid != cur;
    if attach {
        AttachThreadInput(cur, fg_tid, 1);
    }
    BringWindowToTop(h);
    SetForegroundWindow(h);
    if attach {
        AttachThreadInput(cur, fg_tid, 0);
    }
}

fn new_item(h: HWND) -> Item {
    let minimized = unsafe { IsIconic(h) != 0 };
    Item { hwnd: h, title: Vec::new(), icon: null_mut(), owned_icon: false, img: null_mut(), img_cached: false, thumb: 0, minimized }
}

/// Title and icon, fetched only once the overlay is actually shown.
unsafe fn load_item(it: &mut Item) {
    it.title = title_of(it.hwnd);
    let (img, cached) = best_image(it.hwnd);
    it.img = img;
    it.img_cached = cached;
    let (i, owned) = if img.is_null() { window_icon(it.hwnd) } else { (null_mut(), false) };
    it.icon = i;
    it.owned_icon = owned;
}

unsafe fn begin(hwnd: HWND, s: &mut State, backwards: bool, all: bool) {
    free_items(s);
    s.searching = false;
    s.all = all;
    s.prev_fg = GetForegroundWindow();
    let mon = if s.cfg.monitor_only && !all { cursor_monitor() } else { null_mut() };
    let list = enumerate(s.cfg.include_minimized || all, mon);
    let n = list.len();
    if n == 0 {
        MODE.store(0, Ordering::Relaxed);
        return;
    }
    s.items = list.into_iter().map(new_item).collect();
    s.view = (0..n).collect();
    s.sel = if n == 1 {
        0
    } else if backwards {
        n - 1
    } else if s.items[0].hwnd == s.prev_fg {
        1
    } else {
        0
    };
    SetTimer(hwnd, TIMER_SHOW, SHOW_DELAY_MS, None);
}

unsafe fn apply_layout(hwnd: HWND, s: &mut State) {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(mon, &mut mi);
    let (mw, mh) = (mi.rcMonitor.right - mi.rcMonitor.left, mi.rcMonitor.bottom - mi.rcMonitor.top);

    let (mut dx, mut dy) = (96u32, 96u32);
    GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let k = dx as f32 / 96.0;
    if (k - s.scale).abs() > 0.01 || s.font.is_null() {
        s.scale = k;
        if !s.font.is_null() {
            DeleteObject(s.font);
        }
        s.font = CreateFontW(
            (-15.0 * k) as i32, 0, 0, 0, 400, 0, 0, 0,
            DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0,
            ui_face().as_ptr(),
        );
        SendMessageW(s.edit, WM_SETFONT, s.font as usize, 1);
    }

    s.lay = compute_layout(&s.cfg, s.items.len(), mw, mh, k, s.searching);
    ensure_visible(s);
    let l = s.lay;
    let x = mi.rcMonitor.left + (mw - l.w) / 2;
    let y = mi.rcMonitor.top + (mh - l.h) / 2;
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, l.w, l.h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let r = (12.0 * k) as i32;
    // Windows 11 rounds the corners itself (anti-aliased); older builds get a region.
    let pref: i32 = 2; // DWMWCP_ROUND
    if DwmSetWindowAttribute(hwnd, 33, &pref as *const _ as _, 4) != 0 {
        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, l.w + 1, l.h + 1, r, r), 1);
    }

    let eh = (28.0 * k) as i32;
    SetWindowPos(s.edit, null_mut(), l.pad, l.h - l.bar + (l.bar - eh) / 2 - (4.0 * k) as i32, l.w - 2 * l.pad, eh, SWP_NOZORDER | SWP_NOACTIVATE);
    place_thumbs(hwnd, s);
}

unsafe fn show(hwnd: HWND, s: &mut State) {
    KillTimer(hwnd, TIMER_SHOW);
    if s.items.is_empty() || s.visible {
        return;
    }
    s.hover = None;
    s.hover_btn = 0;
    refresh_colors(s);
    for it in s.items.iter_mut() {
        load_item(it);
    }
    s.visible = true;
    apply_layout(hwnd, s);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn step(hwnd: HWND, s: &mut State, back: bool) {
    let n = s.view.len();
    if n == 0 {
        return;
    }
    s.sel = if back { (s.sel + n - 1) % n } else { (s.sel + 1) % n };
    if s.visible {
        ensure_visible(s);
        place_thumbs(hwnd, s);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The "all" key: opens the switcher with every window listed, or, while it is
/// open, toggles between that and the list the settings ask for.
unsafe fn toggle_all(hwnd: HWND, s: &mut State, back: bool) {
    if s.items.is_empty() {
        begin(hwnd, s, back, true);
        return;
    }
    let selected = s.view.get(s.sel).map(|&i| s.items[i].hwnd);
    if s.all {
        let mon = if s.cfg.monitor_only { cursor_monitor() } else { null_mut() };
        let base = enumerate(s.cfg.include_minimized, mon);
        // Nothing would be left (every window is minimised): stay on the full list.
        if !s.items.iter().any(|it| base.contains(&it.hwnd)) {
            return;
        }
        s.items.retain_mut(|it| {
            let keep = base.contains(&it.hwnd);
            if !keep {
                free_item(it);
            }
            keep
        });
        s.all = false;
    } else {
        for h in enumerate(true, null_mut()) {
            if s.items.iter().any(|it| it.hwnd == h) {
                continue;
            }
            let mut it = new_item(h);
            if s.visible {
                load_item(&mut it);
            }
            s.items.push(it);
        }
        s.all = true;
    }
    s.view = (0..s.items.len()).collect();
    s.sel = s.items.iter().position(|it| Some(it.hwnd) == selected).unwrap_or(0);
    s.hover = None;
    s.hover_btn = 0;
    if s.visible {
        apply_layout(hwnd, s);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn set_noactivate(hwnd: HWND, on: bool) {
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let ex = if on { ex | WS_EX_NOACTIVATE } else { ex & !WS_EX_NOACTIVATE };
    SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);
}

unsafe fn finish(hwnd: HWND, s: &mut State, commit: bool) {
    KillTimer(hwnd, TIMER_SHOW);
    MODE.store(0, Ordering::Relaxed);
    let target = if commit { s.view.get(s.sel).map(|&i| s.items[i].hwnd) } else { None };
    let was_search = s.searching;
    let prev = s.prev_fg;
    s.searching = false;
    for it in s.items.iter_mut() {
        if it.thumb != 0 {
            DwmUnregisterThumbnail(it.thumb);
            it.thumb = 0;
        }
    }
    ShowWindow(s.edit, SW_HIDE);
    ShowWindow(hwnd, SW_HIDE);
    set_noactivate(hwnd, true);
    free_items(s);
    if let Some(t) = target {
        activate(t);
    } else if was_search {
        activate(prev);
    }
}

/// Minimise the selected window. When minimised windows are listed it stays in
/// the list (dimmed); otherwise it leaves the list like a closed window.
unsafe fn minimize_selected(hwnd: HWND, s: &mut State) {
    let Some(&ii) = s.view.get(s.sel) else { return };
    PostMessageW(s.items[ii].hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
    if s.cfg.include_minimized || s.all {
        s.items[ii].minimized = true;
        if s.visible {
            InvalidateRect(hwnd, null(), 0);
        }
        return;
    }
    remove_selected(hwnd, s, ii);
}

unsafe fn close_selected(hwnd: HWND, s: &mut State) {
    let Some(&ii) = s.view.get(s.sel) else { return };
    PostMessageW(s.items[ii].hwnd, WM_CLOSE, 0, 0);
    remove_selected(hwnd, s, ii);
}

unsafe fn remove_selected(hwnd: HWND, s: &mut State, ii: usize) {
    let mut gone = s.items.remove(ii);
    free_item(&mut gone);
    s.view = s.view.iter().filter(|&&j| j != ii).map(|&j| if j > ii { j - 1 } else { j }).collect();
    if s.items.is_empty() {
        finish(hwnd, s, false);
        return;
    }
    s.sel = s.sel.min(s.view.len().saturating_sub(1));
    if s.visible {
        apply_layout(hwnd, s);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn refilter(hwnd: HWND, s: &mut State) {
    let mut b = [0u16; 256];
    let n = GetWindowTextW(s.edit, b.as_mut_ptr(), 256);
    let q = String::from_utf16_lossy(&b[..n.max(0) as usize]).to_lowercase();
    let view: Vec<usize> = (0..s.items.len())
        .filter(|&i| q.is_empty() || String::from_utf16_lossy(&s.items[i].title).to_lowercase().contains(&q))
        .collect();
    s.view = view;
    s.sel = 0;
    s.first_row = 0;
    place_thumbs(hwnd, s);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn start_search(hwnd: HWND, s: &mut State, ch: u16) {
    if s.items.is_empty() {
        return;
    }
    s.searching = true; // reserves the search bar in the layout
    if s.visible {
        apply_layout(hwnd, s);
    } else {
        show(hwnd, s);
    }
    MODE.store(2, Ordering::Relaxed);
    set_noactivate(hwnd, false);
    let txt = [ch, 0];
    SetWindowTextW(s.edit, if ch != 0 { txt.as_ptr() } else { txt[1..].as_ptr() });
    ShowWindow(s.edit, SW_SHOW);
    activate(hwnd);
    SetFocus(s.edit);
    let len = if ch != 0 { 1 } else { 0 };
    SendMessageW(s.edit, 0x00B1 /* EM_SETSEL */, len, len as isize);
    refilter(hwnd, s);
}

/// Minimise / close buttons in a card's top-right corner: (minimise, close).
fn card_buttons(l: &Layout, cell: &RECT, k: f32) -> (RECT, RECT) {
    let sc = |v: f32| (v * k) as i32;
    let sz = sc(24.0);
    let gap = sc(4.0);
    let (right, top) = match l.mode {
        View::Thumbs => (cell.right - l.cp - sc(2.0), cell.top + l.cp + ((cell.bottom - l.cp - l.th - cell.top - l.cp) - sz) / 2),
        View::Icons => (cell.right - sc(6.0), cell.top + sc(6.0)),
        View::Titles => (cell.right - sc(8.0), cell.top + (l.cell_h - sz) / 2),
    };
    let close = RECT { left: right - sz, top, right, bottom: top + sz };
    let min = RECT { left: close.left - gap - sz, top, right: close.left - gap, bottom: top + sz };
    (min, close)
}

fn in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Which card shows its buttons (hovered, else selected) and which button the mouse is over.
fn button_hit(s: &State, x: i32, y: i32) -> Option<(usize, u8)> {
    let vi = s.hover.unwrap_or(s.sel);
    let cell = item_rect(&s.lay, s.first_row, vi)?;
    let (m, c) = card_buttons(&s.lay, &cell, s.scale);
    if in_rect(&m, x, y) { Some((vi, 1)) } else if in_rect(&c, x, y) { Some((vi, 2)) } else { None }
}

fn hit_test(s: &State, x: i32, y: i32) -> Option<usize> {
    (0..s.view.len()).find(|&vi| {
        item_rect(&s.lay, s.first_row, vi)
            .map_or(false, |r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
    })
}

// ───────────────────────── painting ─────────────────────────

unsafe fn fill_round(dc: HDC, r: &RECT, color: u32, rad: i32) {
    let g = crate::gfx::begin(dc);
    crate::gfx::fill_round(
        g, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32,
        rad as f32 / 2.0, crate::gfx::argb(color, 255),
    );
    crate::gfx::end(g);
}

unsafe fn text(dc: HDC, t: &[u16], mut r: RECT, color: u32, flags: u32) {
    SetTextColor(dc, color);
    DrawTextW(dc, t.as_ptr(), t.len() as i32, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
}

unsafe fn paint(hwnd: HWND, s: &State) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (w, h) = (rc.right, rc.bottom);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old = SelectObject(mem, bmp);
    draw(mem, w, h, s);
    BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

unsafe fn draw(mem: HDC, w: i32, h: i32, s: &State) {
    let rc = RECT { left: 0, top: 0, right: w, bottom: h };
    let old_font = SelectObject(mem, s.font);
    SetBkMode(mem, TRANSPARENT as i32);

    let bgb = CreateSolidBrush(s.colors.bg);
    FillRect(mem, &rc, bgb);
    DeleteObject(bgb);
    {
        // 1px outer border, shadcn-style
        let g = crate::gfx::begin(mem);
        let rr = 6.0 * s.scale;
        crate::gfx::bordered(g, 0.0, 0.0, w as f32, h as f32, rr, crate::gfx::argb(s.colors.border, 255), crate::gfx::argb(s.colors.bg, 255));
        crate::gfx::end(g);
    }

    let (l, k, c) = (&s.lay, s.scale, &s.colors);
    let sc = |v: f32| (v * k) as i32;
    let draw_icon = |x: i32, y: i32, size: i32, it: &Item| {
        if !it.img.is_null() {
            let g = crate::gfx::begin(mem);
            crate::gfx::draw_bitmap(g, it.img, x, y, size);
            crate::gfx::end(g);
        } else if !it.icon.is_null() {
            DrawIconEx(mem, x, y, it.icon, size, size, 0, null_mut(), DI_NORMAL);
        }
    };

    for (vi, &ii) in s.view.iter().enumerate() {
        let Some(cell) = item_rect(l, s.first_row, vi) else { continue };
        let it = &s.items[ii];
        if vi == s.sel {
            // selection ring (2px, foreground colour) around a muted card
            let r = RECT { left: cell.left + sc(2.0), top: cell.top + sc(2.0), right: cell.right - sc(2.0), bottom: cell.bottom - sc(2.0) };
            ring_round(mem, &r, c.accent, c.sel, sc(18.0), sc(2.0));
        }
        let col = if it.minimized { c.dim } else { c.text };
        match l.mode {
            View::Thumbs => {
                let b = thumb_box(l, &cell);
                fill_round(mem, &b, c.panel, sc(10.0));
                if it.thumb == 0 && s.demo {
                    demo_thumb(mem, &b, c, k, vi);
                } else if it.thumb == 0 {
                    let sz = sc(48.0);
                    draw_icon(b.left + (l.tw - sz) / 2, b.top + (l.th - sz) / 2, sz, it);
                }
                // title row above the preview: larger icon + semibold title
                let isz = sc(22.0);
                let head = b.top - (cell.top + l.cp);
                let hy = cell.top + l.cp;
                draw_icon(cell.left + l.cp + sc(2.0), hy + (head - isz) / 2, isz, it);
                let tr = RECT { left: cell.left + l.cp + sc(2.0) + isz + sc(8.0), top: hy, right: title_right(s, l, vi, &cell, k, cell.right - l.cp - sc(2.0)), bottom: hy + head };
                text(mem, &it.title, tr, col, DT_LEFT);
            }
            View::Icons => {
                let sz = l.cell_w / 2;
                draw_icon(cell.left + (l.cell_w - sz) / 2, cell.top + (l.cell_h - sz) / 2, sz, it);
            }
            View::Titles => {
                let isz = (l.cell_h - sc(6.0)).clamp(sc(16.0), sc(24.0));
                draw_icon(cell.left + sc(10.0), cell.top + (l.cell_h - isz) / 2, isz, it);
                let tr = RECT { left: cell.left + sc(10.0) + isz + sc(10.0), top: cell.top, right: title_right(s, l, vi, &cell, k, cell.right - sc(10.0)), bottom: cell.bottom };
                text(mem, &it.title, tr, col, DT_LEFT);
            }
        }
    }

    // minimise / close buttons on the hovered (else selected) card
    if s.hover.unwrap_or(s.sel) < s.view.len() {
        if let Some(cell) = item_rect(l, s.first_row, s.hover.unwrap_or(s.sel)) {
            let (mr, cr) = card_buttons(l, &cell, k);
            let g = crate::gfx::begin(mem);
            let hot = if s.hover.is_some() { s.hover_btn } else { 0 };
            for (i, r) in [(1u8, mr), (2u8, cr)] {
                let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
                let danger = i == 2 && hot == 2;
                let fill = if danger { rgb(220, 38, 38) } else if hot == i { c.border } else { c.sel };
                crate::gfx::bordered(g, x, y, w, h, 6.0 * k, crate::gfx::argb(c.border, 255), crate::gfx::argb(fill, 255));
                let ink = crate::gfx::argb(if danger { rgb(255, 255, 255) } else { c.text }, 255);
                let (cx, cy, d) = (x + w / 2.0, y + h / 2.0, 4.0 * k);
                if i == 1 {
                    crate::gfx::line(g, cx - d, cy, cx + d, cy, 1.5 * k, ink);
                } else {
                    crate::gfx::line(g, cx - d, cy - d, cx + d, cy + d, 1.5 * k, ink);
                    crate::gfx::line(g, cx - d, cy + d, cx + d, cy - d, 1.5 * k, ink);
                }
            }
            crate::gfx::end(g);
        }
    }

    let bar = RECT { left: l.pad, top: h - l.bar, right: w - l.pad, bottom: h - sc(8.0) };
    if s.view.is_empty() && !s.items.is_empty() {
        let r = RECT { left: 0, top: 0, right: w, bottom: h - l.bar };
        let nm: Vec<u16> = "일치하는 창이 없습니다".encode_utf16().collect();
        text(mem, &nm, r, c.dim, DT_CENTER);
    }
    if !s.searching && l.mode == View::Icons {
        if let Some(&ii) = s.view.get(s.sel) {
            text(mem, &s.items[ii].title, bar, c.text, DT_CENTER);
        }
    }

    SelectObject(mem, old_font);
}

// ───────────────────────── window proc ─────────────────────────

/// Create the search box (hidden until needed). Call once after the overlay exists.
pub unsafe fn init(hwnd: HWND, hinst: HINSTANCE) {
    let edit = CreateWindowExW(
        0, wide("EDIT").as_ptr(), null(),
        WS_CHILD | 0x80 /* ES_AUTOHSCROLL */,
        0, 0, 10, 10, hwnd, IDC_EDIT as HMENU, hinst, null(),
    );
    SendMessageW(edit, 0x1501 /* EM_SETCUEBANNER */, 1, wide("창 검색\u{2026}").as_ptr() as isize);
    ST.with(|c| c.borrow_mut().edit = edit);
}

unsafe fn tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, CMD_SETTINGS, wide("설정\u{2026}").as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_QUIT, wide("bifrost 종료").as_ptr());
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null());
    DestroyMenu(menu);
    match cmd as usize {
        CMD_QUIT => PostQuitMessage(0),
        CMD_SETTINGS => crate::settings_ui::open(),
        _ => {}
    }
}

pub unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NEXT => {
            ST.with(|c| {
                let s = &mut *c.borrow_mut();
                if s.items.is_empty() { begin(hwnd, s, wp == 1, false) } else { step(hwnd, s, wp == 1) }
            });
            0
        }
        WM_TOGGLE_ALL => {
            ST.with(|c| toggle_all(hwnd, &mut c.borrow_mut(), wp == 1));
            0
        }
        WM_TIMER if wp == TIMER_SHOW => {
            ST.with(|c| show(hwnd, &mut c.borrow_mut()));
            0
        }
        WM_COMMIT | WM_CANCEL => {
            ST.with(|c| finish(hwnd, &mut c.borrow_mut(), msg == WM_COMMIT));
            0
        }
        WM_MIN_SEL => {
            ST.with(|c| minimize_selected(hwnd, &mut c.borrow_mut()));
            0
        }
        WM_CLOSE_SEL => {
            ST.with(|c| close_selected(hwnd, &mut c.borrow_mut()));
            0
        }
        WM_SEARCH => {
            ST.with(|c| start_search(hwnd, &mut c.borrow_mut(), wp as u16));
            0
        }
        WM_COMMAND if (wp & 0xFFFF) == IDC_EDIT && (wp >> 16) == 0x0300 /* EN_CHANGE */ => {
            ST.with(|c| {
                if let Ok(mut s) = c.try_borrow_mut() {
                    if s.searching {
                        refilter(hwnd, &mut s);
                    }
                }
            });
            0
        }
        WM_CTLCOLOREDIT => {
            ST.with(|c| match c.try_borrow() {
                Ok(s) if !s.edit_brush.is_null() => {
                    SetTextColor(wp as HDC, s.colors.text);
                    SetBkColor(wp as HDC, s.colors.panel);
                    s.edit_brush as LRESULT
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            })
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            ST.with(|c| {
                let s = &mut *c.borrow_mut();
                if !s.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut t);
                    s.tracking = true;
                }
                let hv = hit_test(s, x, y);
                let (old_h, old_b) = (s.hover, s.hover_btn);
                s.hover = hv;
                s.hover_btn = if hv.is_some() { button_hit(s, x, y).map_or(0, |b| b.1) } else { 0 };
                if (old_h, old_b) != (s.hover, s.hover_btn) {
                    InvalidateRect(hwnd, null(), 0);
                }
            });
            0
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            ST.with(|c| {
                let s = &mut *c.borrow_mut();
                s.tracking = false;
                if s.hover.is_some() {
                    s.hover = None;
                    s.hover_btn = 0;
                    InvalidateRect(hwnd, null(), 0);
                }
            });
            0
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            ST.with(|c| {
                let s = &mut *c.borrow_mut();
                if msg == WM_LBUTTONDOWN {
                    if let Some((vi, b)) = button_hit(s, x, y) {
                        s.sel = vi;
                        if b == 1 { minimize_selected(hwnd, s) } else { close_selected(hwnd, s) }
                        s.hover = None;
                        s.hover_btn = 0;
                        return;
                    }
                }
                if let Some(vi) = hit_test(s, x, y) {
                    s.sel = vi;
                    if msg == WM_LBUTTONDOWN { finish(hwnd, s, true) } else { close_selected(hwnd, s) }
                }
            });
            0
        }
        WM_PAINT => {
            ST.with(|c| {
                if let Ok(s) = c.try_borrow() {
                    paint(hwnd, &s)
                } else {
                    ValidateRect(hwnd, null());
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_TRAY => {
            match lp as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(hwnd),
                WM_LBUTTONDBLCLK => crate::settings_ui::open(),
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn resolve_light(t: Theme) -> bool {
    match t {
        Theme::Light => true,
        Theme::Dark => false,
        Theme::System => system_is_light(),
    }
}


unsafe fn ring_round(dc: HDC, r: &RECT, ring: u32, fill: u32, rad: i32, width: i32) {
    let g = crate::gfx::begin(dc);
    let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let rr = rad as f32 / 2.0;
    let t = width as f32;
    crate::gfx::fill_round(g, x, y, w, h, rr, crate::gfx::argb(ring, 255));
    crate::gfx::fill_round(g, x + t, y + t, w - 2.0 * t, h - 2.0 * t, (rr - t).max(0.5), crate::gfx::argb(fill, 255));
    crate::gfx::end(g);
}

unsafe extern "system" fn font_cb(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, lp: LPARAM) -> i32 {
    *(lp as *mut bool) = true;
    0
}

fn font_installed(name: &str) -> bool {
    unsafe {
        let mut lf: LOGFONTW = zeroed();
        lf.lfCharSet = DEFAULT_CHARSET as u8;
        for (d, c) in lf.lfFaceName.iter_mut().zip(name.encode_utf16()) {
            *d = c;
        }
        let dc = GetDC(null_mut());
        let mut found = false;
        EnumFontFamiliesExW(dc, &lf, Some(font_cb), &mut found as *mut bool as LPARAM, 0);
        ReleaseDC(null_mut(), dc);
        found
    }
}

/// UI typeface per docs/BRAND.md: Pretendard or Noto Sans KR (400/700 only), then 맑은 고딕, then Segoe UI.
pub fn ui_face() -> &'static [u16] {
    static FACE: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    FACE.get_or_init(|| {
        for name in ["Pretendard", "Pretendard Variable", "Noto Sans KR", "Malgun Gothic"] {
            if font_installed(name) {
                return wide(name);
            }
        }
        wide("Segoe UI")
    })
}

// ───────────────────────── sharp icons ─────────────────────────

unsafe fn icon_px(h: HICON) -> i32 {
    let mut ii: ICONINFO = zeroed();
    if GetIconInfo(h, &mut ii) == 0 {
        return 0;
    }
    let src = if !ii.hbmColor.is_null() { ii.hbmColor } else { ii.hbmMask };
    let mut bm: BITMAP = zeroed();
    GetObjectW(src, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void);
    if !ii.hbmColor.is_null() {
        DeleteObject(ii.hbmColor);
    }
    if !ii.hbmMask.is_null() {
        DeleteObject(ii.hbmMask);
    }
    bm.bmWidth
}

unsafe fn exe_path(h: HWND) -> Option<Vec<u16>> {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if p.is_null() {
        return None;
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(p);
    (ok != 0).then(|| buf[..len as usize + 1].to_vec())
}

thread_local! { static EXE_IMGS: RefCell<std::collections::HashMap<Vec<u16>, usize>> = RefCell::new(Default::default()); }

/// Highest-resolution icon we can get for a window, as a GDI+ bitmap: the window's own
/// big icon when it is at least 48px, else the exe's 256px icon (cached), else whatever exists.
/// Returns (bitmap, is_shared_cache_entry).
unsafe fn best_image(h: HWND) -> (crate::gfx::Bmp, bool) {
    let mut r: usize = 0;
    SendMessageTimeoutW(h, WM_GETICON, ICON_BIG as usize, 0, SMTO_ABORTIFHUNG, 30, &mut r);
    if r != 0 && icon_px(r as HICON) >= 48 {
        return (crate::gfx::bitmap_from_icon(r as HICON), false);
    }
    if let Some(path) = exe_path(h) {
        let hit = EXE_IMGS.with(|m| m.borrow().get(&path).copied());
        let img = match hit {
            Some(i) => i as crate::gfx::Bmp,
            None => {
                let mut ico: HICON = null_mut();
                let n = PrivateExtractIconsW(path.as_ptr(), 0, 256, 256, &mut ico, null_mut(), 1, 0);
                let img = if n >= 1 && !ico.is_null() {
                    let b = crate::gfx::bitmap_from_icon(ico);
                    DestroyIcon(ico);
                    b
                } else {
                    null_mut()
                };
                EXE_IMGS.with(|m| m.borrow_mut().insert(path, img as usize));
                img
            }
        };
        if !img.is_null() {
            return (img, true);
        }
    }
    if r != 0 {
        return (crate::gfx::bitmap_from_icon(r as HICON), false);
    }
    (null_mut(), false)
}

// ───────────────────────── offscreen rendering (docs/screenshots) ─────────────────────────

/// A stand-in for a live DWM preview: a miniature, recognisable app window
/// (only used for the README renderings; the real app shows the live window).
unsafe fn demo_thumb(dc: HDC, b: &RECT, c: &Colors, k: f32, kind: usize) {
    use crate::gfx::{argb, begin, end, fill_ellipse, fill_round, line};
    let dark = c.bg == rgb(9, 9, 11);
    let (x, y, w, h) = (b.left as f32, b.top as f32, (b.right - b.left) as f32, (b.bottom - b.top) as f32);
    let p = 6.0 * k;
    let (bx, by, bw, bh) = (x + p, y + p, w - 2.0 * p, h - 2.0 * p);
    let (body, ink, faint) = if kind == 4 {
        (rgb(12, 12, 12), rgb(204, 204, 204), rgb(118, 118, 118))
    } else if dark {
        (rgb(30, 30, 34), rgb(228, 228, 231), rgb(82, 82, 91))
    } else {
        (rgb(255, 255, 255), rgb(39, 39, 42), rgb(212, 212, 216))
    };
    let a = |col: u32| argb(col, 255);
    let g = begin(dc);
    fill_round(g, bx, by, bw, bh, 4.0 * k, a(body));
    fill_round(g, bx, by, bw, 14.0 * k, 4.0 * k, a(if kind == 4 { rgb(36, 36, 36) } else { c.sel }));
    for i in 0..3 {
        fill_ellipse(g, bx + 6.0 * k + i as f32 * 9.0 * k, by + 4.5 * k, 5.0 * k, 5.0 * k, a(c.dim));
    }
    let (cx, cy, cw, ch) = (bx, by + 14.0 * k, bw, bh - 14.0 * k);

    // small GDI text helper (shapes above are GDI+, text is plain GDI like the real UI)
    let txt = |s: &str, tx: f32, ty: f32, tw: f32, col: u32, face: &[u16], px: f32, weight: i32, center: bool| {
        if s.is_empty() || ty + px * k > cy + ch {
            return;
        }
        let f = CreateFontW(-((px * k) as i32), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
        let old = SelectObject(dc, f);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, col);
        let w16: Vec<u16> = s.encode_utf16().collect();
        let mut r = RECT { left: tx as i32, top: ty as i32, right: (tx + tw) as i32, bottom: (ty + px * k * 1.4) as i32 };
        DrawTextW(dc, w16.as_ptr(), w16.len() as i32, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | if center { DT_CENTER } else { DT_LEFT });
        SelectObject(dc, old);
        DeleteObject(f);
    };
    let face = ui_face();
    let mono = wide("Consolas");

    match kind {
        0 => {
            // 메모장
            let lines = ["Bifrost 사용 메모", "", "\u{2022} Alt+Tab: 보이는 창만 전환", "\u{2022} 글자를 입력하면 바로 검색", "\u{2022} Delete: 선택한 창 닫기", "\u{2022} 설정은 트레이 아이콘에서", "", "TODO", "- 미리보기 크기 확인", "- 단축키 바꿔 보기"];
            for (i, l) in lines.iter().enumerate() {
                txt(l, cx + 10.0 * k, cy + 8.0 * k + i as f32 * 15.0 * k, cw - 16.0 * k, ink, face, 11.0, if i == 0 { 700 } else { 400 }, false);
            }
        }
        1 => {
            // 작업 관리자: process table + CPU graph
            let lw = cw * 0.58;
            txt("프로세스", cx + 10.0 * k, cy + 6.0 * k, lw, c.dim, face, 10.0, 400, false);
            txt("CPU", cx + lw - 70.0 * k, cy + 6.0 * k, 30.0 * k, c.dim, face, 10.0, 400, false);
            let rows = [("Chrome", "4.1%"), ("Code", "2.3%"), ("Bifrost", "0.0%"), ("Explorer", "0.4%"), ("Discord", "1.2%"), ("Steam", "0.8%")];
            for (i, (n, v)) in rows.iter().enumerate() {
                let ry = cy + 22.0 * k + i as f32 * 15.0 * k;
                if i == 2 {
                    fill_round(g, cx + 6.0 * k, ry - 2.0 * k, lw - 4.0 * k, 15.0 * k, 3.0 * k, a(c.sel));
                }
                txt(n, cx + 10.0 * k, ry, lw - 80.0 * k, ink, face, 10.0, 400, false);
                txt(v, cx + lw - 70.0 * k, ry, 40.0 * k, ink, face, 10.0, 400, false);
            }
            let (gx, gy, gw, gh) = (cx + lw + 10.0 * k, cy + 8.0 * k, cw - lw - 20.0 * k, ch - 20.0 * k);
            fill_round(g, gx, gy, gw, gh, 4.0 * k, a(if dark { rgb(24, 24, 27) } else { rgb(244, 244, 245) }));
            let pts = [0.3, 0.5, 0.4, 0.7, 0.55, 0.8, 0.6, 0.65, 0.9, 0.7];
            for i in 0..pts.len() - 1 {
                let (x1, x2) = (gx + 6.0 * k + (gw - 12.0 * k) * i as f32 / 9.0, gx + 6.0 * k + (gw - 12.0 * k) * (i + 1) as f32 / 9.0);
                let (y1, y2) = (gy + gh - 6.0 * k - (gh - 12.0 * k) * pts[i], gy + gh - 6.0 * k - (gh - 12.0 * k) * pts[i + 1]);
                line(g, x1, y1, x2, y2, 1.6 * k, a(c.accent));
            }
        }
        2 => {
            // 그림판
            let cols = [(239, 68, 68), (249, 115, 22), (250, 204, 21), (34, 197, 94), (59, 130, 246), (139, 92, 246), (236, 72, 153), (39, 39, 42)];
            for (i, (r, gg, bb)) in cols.iter().enumerate() {
                fill_ellipse(g, cx + 8.0 * k + i as f32 * 14.0 * k, cy + 5.0 * k, 9.0 * k, 9.0 * k, a(rgb(*r, *gg, *bb)));
            }
            let (px, py, pw, ph) = (cx + 8.0 * k, cy + 20.0 * k, cw - 16.0 * k, ch - 28.0 * k);
            fill_round(g, px, py, pw, ph, 3.0 * k, a(rgb(255, 255, 255)));
            fill_ellipse(g, px + pw * 0.12, py + ph * 0.18, pw * 0.26, ph * 0.5, argb(rgb(239, 68, 68), 230));
            fill_round(g, px + pw * 0.34, py + ph * 0.32, pw * 0.32, ph * 0.46, 6.0 * k, argb(rgb(59, 130, 246), 220));
            fill_ellipse(g, px + pw * 0.62, py + ph * 0.12, pw * 0.22, pw * 0.22, argb(rgb(250, 204, 21), 235));
            for i in 0..24 {
                let (t1, t2) = (i as f32 / 24.0, (i + 1) as f32 / 24.0);
                let f = |t: f32| (px + pw * (0.08 + 0.84 * t), py + ph * (0.82 - 0.1 * (t * 12.0).sin()));
                let ((x1, y1), (x2, y2)) = (f(t1), f(t2));
                line(g, x1, y1, x2, y2, 3.0 * k, a(rgb(34, 197, 94)));
            }
        }
        3 => {
            // 파일 탐색기
            let sw = cw * 0.27;
            fill_round(g, cx + 4.0 * k, cy + 4.0 * k, sw, ch - 8.0 * k, 3.0 * k, a(if dark { rgb(24, 24, 27) } else { rgb(244, 244, 245) }));
            for (i, n) in ["빠른 실행", "바탕 화면", "문서", "다운로드", "이 PC"].iter().enumerate() {
                fill_round(g, cx + 10.0 * k, cy + 12.0 * k + i as f32 * 16.0 * k, 8.0 * k, 8.0 * k, 2.0 * k, a(if i == 0 { c.accent } else { faint }));
                txt(n, cx + 22.0 * k, cy + 9.0 * k + i as f32 * 16.0 * k, sw - 22.0 * k, ink, face, 9.0, 400, false);
            }
            let names = ["문서", "사진", "다운로드", "프로젝트", "음악", "동영상"];
            let (gx0, cell_w, cell_h) = (cx + sw + 14.0 * k, (cw - sw - 22.0 * k) / 3.0, (ch - 14.0 * k) / 2.0);
            for (i, n) in names.iter().enumerate() {
                let (fx, fy) = (gx0 + (i % 3) as f32 * cell_w, cy + 10.0 * k + (i / 3) as f32 * cell_h);
                let (iw, ih) = (34.0 * k, 24.0 * k);
                let ox = fx + (cell_w - iw) / 2.0;
                fill_round(g, ox, fy, iw * 0.45, 7.0 * k, 2.0 * k, a(rgb(234, 179, 8)));
                fill_round(g, ox, fy + 4.0 * k, iw, ih, 3.0 * k, a(rgb(250, 204, 21)));
                txt(n, fx, fy + ih + 7.0 * k, cell_w, ink, face, 9.0, 400, true);
            }
        }
        4 => {
            // 명령 프롬프트
            let lines = [
                ("C:\\dev\\bifrost>cargo build --release", ink),
                ("   Compiling bifrost v0.1.0", ink),
                ("    Finished `release` profile", rgb(22, 198, 12)),
                ("", ink),
                ("C:\\dev\\bifrost>bifrost.exe", ink),
                ("C:\\dev\\bifrost>_", ink),
            ];
            for (i, (l, col)) in lines.iter().enumerate() {
                txt(l, cx + 8.0 * k, cy + 8.0 * k + i as f32 * 14.0 * k, cw - 12.0 * k, *col, &mono, 10.0, 400, false);
            }
        }
        _ => {
            // 레지스트리 편집기
            let tw = cw * 0.42;
            let tree = [("HKEY_CURRENT_USER", 0), ("Software", 1), ("Microsoft", 2), ("bifrost", 2), ("Classes", 1)];
            for (i, (n, d)) in tree.iter().enumerate() {
                let ty = cy + 7.0 * k + i as f32 * 14.0 * k;
                if *n == "bifrost" {
                    fill_round(g, cx + 4.0 * k, ty - 1.0 * k, tw - 6.0 * k, 14.0 * k, 3.0 * k, a(c.sel));
                }
                txt(n, cx + 10.0 * k + *d as f32 * 10.0 * k, ty, tw - 14.0 * k, ink, face, 9.0, 400, false);
            }
            line(g, cx + tw, cy + 4.0 * k, cx + tw, cy + ch - 4.0 * k, 1.0 * k, a(faint));
            txt("이름", cx + tw + 8.0 * k, cy + 6.0 * k, 60.0 * k, c.dim, face, 9.0, 400, false);
            txt("종류", cx + tw + 70.0 * k, cy + 6.0 * k, 60.0 * k, c.dim, face, 9.0, 400, false);
            let rows = [("(기본값)", "REG_SZ"), ("view", "REG_SZ"), ("theme", "REG_SZ"), ("close_key", "REG_SZ"), ("auto_scale", "REG_SZ")];
            for (i, (n, t)) in rows.iter().enumerate() {
                let ry = cy + 22.0 * k + i as f32 * 14.0 * k;
                txt(n, cx + tw + 8.0 * k, ry, 60.0 * k, ink, face, 9.0, 400, false);
                txt(t, cx + tw + 70.0 * k, ry, 60.0 * k, ink, face, 9.0, 400, false);
            }
        }
    }
    end(g);
}

/// `bifrost --render-switcher out.bmp [--light] [--view thumbs|icons|titles]`
pub fn render_demo(path: &str, light: bool, view: View, scale: f32) {
    unsafe {
        let mut s = State::new();
        s.cfg.view = view;
        s.cfg.theme = if light { Theme::Light } else { Theme::Dark };
        s.scale = scale;
        s.demo = true;
        s.font = CreateFontW(-((15.0 * scale) as i32), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, ui_face().as_ptr());
        refresh_colors(&mut s);
        let apps = [
            ("README.md - 메모장", "C:\\Windows\\System32\\notepad.exe"),
            ("작업 관리자", "C:\\Windows\\System32\\Taskmgr.exe"),
            ("그림판", "C:\\Windows\\System32\\mspaint.exe"),
            ("파일 탐색기", "C:\\Windows\\explorer.exe"),
            ("명령 프롬프트", "C:\\Windows\\System32\\cmd.exe"),
            ("레지스트리 편집기", "C:\\Windows\\regedit.exe"),
        ];
        for (title, exe) in apps {
            let mut ico: HICON = null_mut();
            let n = PrivateExtractIconsW(wide(exe).as_ptr(), 0, 256, 256, &mut ico, null_mut(), 1, 0);
            let img = if n >= 1 && !ico.is_null() {
                let b = crate::gfx::bitmap_from_icon(ico);
                DestroyIcon(ico);
                b
            } else {
                null_mut()
            };
            s.items.push(Item { hwnd: null_mut(), title: title.encode_utf16().collect(), icon: null_mut(), owned_icon: false,
                                img, img_cached: true, thumb: 0, minimized: false });
        }
        let n = s.items.len();
        s.view = (0..n).collect();
        s.sel = 1;
        s.visible = true;
        s.lay = compute_layout(&s.cfg, n, 1280, 720, scale, false);
        let (w, h) = (s.lay.w, s.lay.h);
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        draw(mem, w, h, &s);
        SelectObject(mem, old);
        crate::gfx::save_bmp(mem, bmp, w, h, path);
    }
}

/// Right edge for a card's title text: stops before the buttons when they are shown.
fn title_right(s: &State, l: &Layout, vi: usize, cell: &RECT, k: f32, default: i32) -> i32 {
    if vi == s.hover.unwrap_or(s.sel) {
        default.min(card_buttons(l, cell, k).0.left - (6.0 * k) as i32)
    } else {
        default
    }
}
