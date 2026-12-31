//! Custom-drawn, instantly-applying settings window (GDI+ shapes, GDI text).

use std::cell::{Cell, RefCell};
use std::time::Instant;
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{self, argb};
use crate::settings::*;
use crate::switcher::{current_settings, resolve_light, set_settings, ui_face, wide};

pub static WND: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

// control ids
const VIEW: u8 = 0;
const AUTO: u8 = 1;
const MINI: u8 = 2;
const MON: u8 = 3;
const THEME: u8 = 4;
const TRIG: u8 = 5;
const CLOSE: u8 = 6;
const START: u8 = 7;
const MINK: u8 = 8;
const ALLK: u8 = 9;
const CHIP: u8 = 100; // "part" id of a dropdown chip
const WM_MOUSELEAVE: u32 = 0x02A3;

struct RowDef {
    id: u8,
    label: &'static str,
}

const CARDS: &[(&str, &[RowDef])] = &[
    ("화면", &[
        RowDef { id: VIEW, label: "보기 방식" },
        RowDef { id: AUTO, label: "창이 많으면 미리보기 자동 축소" },
        RowDef { id: MINI, label: "최소화한 창 포함" },
        RowDef { id: MON, label: "현재 모니터의 창만 표시" },
        RowDef { id: THEME, label: "테마" },
    ]),
    ("단축키", &[
        RowDef { id: TRIG, label: "전환 단축키" },
        RowDef { id: ALLK, label: "전체 보기 (최소화 창 포함)" },
        RowDef { id: CLOSE, label: "선택한 창 닫기" },
        RowDef { id: MINK, label: "선택한 창 최소화" },
    ]),
    ("일반", &[RowDef { id: START, label: "Windows 시작 시 자동 실행" }]),
];

fn segs(id: u8) -> &'static [&'static str] {
    match id {
        VIEW => &["미리보기", "아이콘", "제목"],
        THEME => &["시스템", "라이트", "다크"],
        TRIG => &["Alt", "Ctrl"],
        _ => &[],
    }
}

/// shadcn/ui "zinc" tokens.
struct Palette {
    bg: u32,         // background / card
    border: u32,     // border
    muted: u32,      // muted / accent (hover, tab list)
    input: u32,      // input border, switch track (off)
    fg: u32,         // foreground
    dim: u32,        // muted-foreground
    primary: u32,
    tab_on: u32,
    tab_border: u32,
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

fn palette(light: bool) -> Palette {
    if light {
        Palette { bg: rgb(255, 255, 255), border: rgb(228, 228, 231), muted: rgb(244, 244, 245), input: rgb(228, 228, 231),
                  fg: rgb(9, 9, 11), dim: rgb(113, 113, 122), primary: rgb(37, 48, 245),
                  tab_on: rgb(255, 255, 255), tab_border: rgb(228, 228, 231) }
    } else {
        Palette { bg: rgb(9, 9, 11), border: rgb(39, 39, 42), muted: rgb(39, 39, 42), input: rgb(63, 63, 70),
                  fg: rgb(250, 250, 250), dim: rgb(161, 161, 170), primary: rgb(122, 134, 255),
                  tab_on: rgb(63, 63, 70), tab_border: rgb(63, 63, 70) }
    }
}

struct Ui {
    k: f32,
    cfg: Settings,
    start: bool,
    hover: Option<(u8, u8)>,
    f_body: HFONT,
    f_bold: HFONT,
    f_small: HFONT,
    tracking: bool,
    capture: Option<u8>, // shortcut row waiting for a key press
}

thread_local! { static UI: RefCell<Option<Ui>> = const { RefCell::new(None) }; }

// ───────────────────────── geometry ─────────────────────────

const ROW_H: f32 = 46.0;
const VIEW_H: f32 = 140.0; // the view-mode picker is a row of preview tiles
const MARGIN: f32 = 24.0;
const WIDTH: f32 = 480.0;

struct Geo {
    labels: Vec<(&'static str, RECT)>,    // section labels
    cards: Vec<RECT>,                      // card backgrounds
    rows: Vec<(u8, &'static str, RECT, bool)>, // id, label, rect, first-in-card
    footer: RECT,
    height: i32,
}

fn geometry(k: f32) -> Geo {
    let s = |v: f32| (v * k) as i32;
    let mut y = s(88.0);
    let mut g = Geo { labels: vec![], cards: vec![], rows: vec![], footer: RECT { left: 0, top: 0, right: 0, bottom: 0 }, height: 0 };
    let (l, r) = (s(MARGIN), s(WIDTH - MARGIN));
    for (label, rows) in CARDS {
        g.labels.push((label, RECT { left: l + s(4.0), top: y, right: r, bottom: y + s(20.0) }));
        y += s(26.0);
        let top = y;
        for (i, row) in rows.iter().enumerate() {
            let rh = s(if row.id == VIEW { VIEW_H } else { ROW_H });
            g.rows.push((row.id, row.label, RECT { left: l, top: y, right: r, bottom: y + rh }, i == 0));
            y += rh;
        }
        g.cards.push(RECT { left: l, top, right: r, bottom: y });
        y += s(18.0);
    }
    g.footer = RECT { left: l + s(4.0), top: y - s(4.0), right: r, bottom: y + s(36.0) };
    g.height = y + s(44.0);
    g
}

fn ctl_rects(id: u8, row: &RECT, k: f32) -> Vec<(u8, RECT)> {
    let s = |v: f32| (v * k) as i32;
    let right = row.right - s(16.0);
    let cy = (row.top + row.bottom) / 2;
    let mk = |x: i32, w: i32, h: i32| RECT { left: x, top: cy - h / 2, right: x + w, bottom: cy - h / 2 + h };
    match id {
        VIEW => {
            // three preview tiles under the label
            let gap = s(10.0);
            let inner = (row.right - row.left) - 2 * s(16.0);
            let w = (inner - 2 * gap) / 3;
            let top = row.top + s(46.0);
            (0..3)
                .map(|i| {
                    let left = row.left + s(16.0) + i * (w + gap);
                    (i as u8, RECT { left, top, right: left + w, bottom: top + s(80.0) })
                })
                .collect()
        }
        THEME => {
            let w = s(76.0);
            let x0 = right - w * 3;
            (0..3).map(|i| (i as u8, mk(x0 + w * i, w, s(32.0)))).collect()
        }
        TRIG => {
            let w = s(54.0);
            let x0 = right - w * 2;
            let mut v: Vec<(u8, RECT)> = (0..2).map(|i| (i as u8, mk(x0 + w * i, w, s(32.0)))).collect();
            v.push((CHIP, mk(x0 - s(8.0) - s(92.0), s(92.0), s(32.0))));
            v
        }
        CLOSE | MINK | ALLK => vec![(CHIP, mk(right - s(116.0), s(116.0), s(32.0)))],
        _ => vec![(0, mk(right - s(44.0), s(44.0), s(24.0)))], // toggle
    }
}

fn value(id: u8, ui: &Ui) -> usize {
    let c = &ui.cfg;
    match id {
        VIEW => c.view as usize,
        THEME => c.theme as usize,
        TRIG => (c.trigger_mod == Modifier::Ctrl) as usize,
        AUTO => c.auto_scale as usize,
        MINI => c.include_minimized as usize,
        MON => c.monitor_only as usize,
        START => ui.start as usize,
        _ => 0,
    }
}

// ───────────────────────── window ─────────────────────────

unsafe fn font(px: f32, weight: i32) -> HFONT {
    CreateFontW(-(px as i32), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0,
                CLEARTYPE_QUALITY as u32, 0, ui_face().as_ptr())
}

pub fn open() {
    unsafe {
        let existing = WND.load(Ordering::Relaxed);
        if !existing.is_null() {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
            return;
        }
        let hinst = GetModuleHandleW(null());
        let class = wide("BifrostSettings");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: LoadIconW(hinst, 1 as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);

        let k = GetDpiForSystem() as f32 / 96.0;
        UI.with(|u| {
            *u.borrow_mut() = Some(Ui {
                k,
                cfg: current_settings(),
                start: autostart_get(),
                hover: None,
                f_body: font(14.0 * k, 400),
                f_bold: font(14.0 * k, 700),
                f_small: font(13.0 * k, 400),
                tracking: false, capture: None,
            })
        });

        let g = geometry(k);
        let mut r = RECT { left: 0, top: 0, right: (WIDTH * k) as i32, bottom: g.height };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        AdjustWindowRectEx(&mut r, style, 0, 0);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let y = ((GetSystemMetrics(SM_CYSCREEN) - h) / 2).max(0);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("bifrost 설정").as_ptr(), style, x, y, w, h,
                                   null_mut(), null_mut(), hinst, null());
        WND.store(hwnd, Ordering::Relaxed);
        update_title_bar(hwnd, resolve_light(current_settings().theme));
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

const WM_PICK: u32 = WM_APP + 10; // menu → settings window: wparam = control id, lparam = key

/// Persist + apply a changed setting immediately.
unsafe fn commit(hwnd: HWND, ui: &mut Ui) {
    ui.cfg.save();
    set_settings(ui.cfg.clone());
    autostart_set(ui.start);
    update_title_bar(hwnd, resolve_light(ui.cfg.theme));
    InvalidateRect(hwnd, null(), 0);
}

// ───────────────────────── dropdown menu (shadcn "select" content) ─────────────────────────

const ITEM_H: f32 = 32.0;
const MENU_PAD: f32 = 4.0;

struct Menu {
    owner: HWND,
    kind: u8,
    items: &'static [(&'static str, u16)],
    cur: u16,
    hover: Option<usize>,
    k: f32,
    light: bool,
    font: HFONT,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static LAST_CLOSE: Cell<Option<(u8, Instant)>> = const { Cell::new(None) };
}

unsafe fn open_menu(owner: HWND, kind: u8, items: &'static [(&'static str, u16)], cur: u16, chip: &RECT, k: f32, light: bool) {
    // A click on the chip that dismissed the menu must not immediately reopen it.
    if let Some((kd, t)) = LAST_CLOSE.with(|l| l.get()) {
        if kd == kind && t.elapsed().as_millis() < 300 {
            return;
        }
    }
    let s = |v: f32| (v * k) as i32;
    let hinst = GetModuleHandleW(null());
    let class = wide("BifrostMenu");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(menu_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
    };
    RegisterClassW(&wc);

    let (w, h) = (chip.right - chip.left, items.len() as i32 * s(ITEM_H) + 2 * s(MENU_PAD));
    let mut pt = POINT { x: chip.left, y: chip.bottom + s(4.0) };
    ClientToScreen(owner, &mut pt);
    MENU.with(|m| *m.borrow_mut() = Some(Menu { owner, kind, items, cur, hover: None, k, light, font: font(14.0 * k, 400) }));
    let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, class.as_ptr(), null(), WS_POPUP, pt.x, pt.y, w, h,
                               owner, null_mut(), hinst, null());
    let pref: i32 = 2; // DWMWCP_ROUND (Windows 11)
    if DwmSetWindowAttribute(hwnd, 33, &pref as *const _ as _, 4) != 0 {
        let r = s(10.0);
        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r), 1);
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
}

unsafe fn menu_pick(hwnd: HWND, idx: usize) {
    let picked = MENU.with(|m| m.borrow().as_ref().and_then(|m| m.items.get(idx).map(|it| (m.owner, m.kind, it.1))));
    if let Some((owner, kind, vk)) = picked {
        PostMessageW(owner, WM_PICK, kind as usize, vk as isize);
    }
    DestroyWindow(hwnd);
}

unsafe fn menu_item_at(m: &Menu, y: i32) -> Option<usize> {
    let s = |v: f32| (v * m.k) as i32;
    let rel = y - s(MENU_PAD);
    (rel >= 0 && (rel / s(ITEM_H)) < m.items.len() as i32).then(|| (rel / s(ITEM_H)) as usize)
}

unsafe fn menu_paint(hwnd: HWND, m: &Menu) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
    let old = SelectObject(mem, bmp);
    SetBkMode(mem, TRANSPARENT as i32);
    let p = palette(m.light);
    let k = m.k;
    let s = |v: f32| (v * k) as i32;
    let b = CreateSolidBrush(p.bg);
    FillRect(mem, &rc, b);
    DeleteObject(b);
    let g = gfx::begin(mem);
    gfx::bordered(g, 0.0, 0.0, rc.right as f32, rc.bottom as f32, 8.0 * k, argb(p.border, 255), argb(p.bg, 255));
    for (i, (name, vk)) in m.items.iter().enumerate() {
        let r = RECT { left: s(MENU_PAD), top: s(MENU_PAD) + i as i32 * s(ITEM_H), right: rc.right - s(MENU_PAD), bottom: s(MENU_PAD) + (i as i32 + 1) * s(ITEM_H) };
        if m.hover == Some(i) {
            gfx::fill_round(g, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32, 5.0 * k, argb(p.muted, 255));
        }
        text(mem, m.font, name, RECT { left: r.left + s(10.0), top: r.top, right: r.right - s(30.0), bottom: r.bottom }, p.fg, DT_LEFT | DT_VCENTER);
        if *vk == m.cur {
            let (cx, cy) = (r.right as f32 - 16.0 * k, (r.top + r.bottom) as f32 / 2.0);
            gfx::line(g, cx - 4.0 * k, cy, cx - 1.5 * k, cy + 3.0 * k, 1.6 * k, argb(p.fg, 255));
            gfx::line(g, cx - 1.5 * k, cy + 3.0 * k, cx + 4.0 * k, cy - 3.5 * k, 1.6 * k, argb(p.fg, 255));
        }
    }
    gfx::end(g);
    BitBlt(hdc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
    match msg {
        WM_PAINT => {
            MENU.with(|m| {
                if let Ok(g) = m.try_borrow() {
                    if let Some(m) = g.as_ref() {
                        menu_paint(hwnd, m);
                    }
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            MENU.with(|m| {
                if let Some(m) = m.borrow_mut().as_mut() {
                    let h = menu_item_at(m, y);
                    if h != m.hover {
                        m.hover = h;
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            if let Some(i) = MENU.with(|m| m.borrow().as_ref().and_then(|m| menu_item_at(m, y))) {
                menu_pick(hwnd, i);
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            let hover = MENU.with(|m| m.borrow().as_ref().and_then(|m| m.hover));
            match vk {
                VK_ESCAPE => {
                    DestroyWindow(hwnd);
                }
                VK_RETURN => {
                    if let Some(i) = hover {
                        menu_pick(hwnd, i);
                    }
                }
                VK_UP | VK_DOWN => MENU.with(|m| {
                    if let Some(m) = m.borrow_mut().as_mut() {
                        let n = m.items.len();
                        m.hover = Some(match (m.hover, vk == VK_DOWN) {
                            (None, true) => 0,
                            (None, false) => n - 1,
                            (Some(i), true) => (i + 1) % n,
                            (Some(i), false) => (i + n - 1) % n,
                        });
                        InvalidateRect(hwnd, null(), 0);
                    }
                }),
                _ => {}
            }
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) == 0 => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let taken = MENU.with(|m| m.borrow_mut().take());
            if let Some(m) = taken {
                DeleteObject(m.font);
                LAST_CLOSE.with(|l| l.set(Some((m.kind, Instant::now()))));
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn hit(ui: &Ui, x: i32, y: i32) -> Option<(u8, u8, RECT)> {
    for (id, _, row, _) in geometry(ui.k).rows {
        for (part, r) in ctl_rects(id, &row, ui.k) {
            if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
                return Some((id, part, r));
            }
        }
    }
    None
}

unsafe fn click(hwnd: HWND, ui: &mut Ui, x: i32, y: i32) {
    let Some((id, part, rect)) = hit(ui, x, y) else { return };
    let light = resolve_light(ui.cfg.theme);
    match (id, part) {
        (VIEW, p) => ui.cfg.view = [View::Thumbs, View::Icons, View::Titles][p as usize],
        (THEME, p) => ui.cfg.theme = [Theme::System, Theme::Light, Theme::Dark][p as usize],
        (TRIG, CHIP) => return open_menu(hwnd, TRIG, TRIGGER_KEYS, ui.cfg.trigger_key, &rect, ui.k, light),
        (TRIG, p) => ui.cfg.trigger_mod = if p == 1 { Modifier::Ctrl } else { Modifier::Alt },
        (CLOSE, _) => return open_menu(hwnd, CLOSE, CLOSE_KEYS, ui.cfg.close_key, &rect, ui.k, light),
        (MINK, _) => return open_menu(hwnd, MINK, MIN_KEYS, ui.cfg.minimize_key, &rect, ui.k, light),
        (ALLK, _) => return open_menu(hwnd, ALLK, ALL_KEYS, ui.cfg.all_key, &rect, ui.k, light),
        (AUTO, _) => ui.cfg.auto_scale = !ui.cfg.auto_scale,
        (MINI, _) => ui.cfg.include_minimized = !ui.cfg.include_minimized,
        (MON, _) => ui.cfg.monitor_only = !ui.cfg.monitor_only,
        (START, _) => ui.start = !ui.start,
        _ => return,
    }
    commit(hwnd, ui);
}

// ───────────────────────── painting ─────────────────────────

unsafe fn text(dc: HDC, f: HFONT, t: &str, mut r: RECT, color: u32, flags: u32) {
    let w: Vec<u16> = t.encode_utf16().collect();
    let old = SelectObject(dc, f);
    SetTextColor(dc, color);
    DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, flags | if flags & DT_WORDBREAK != 0 { 0 } else { DT_SINGLELINE | DT_END_ELLIPSIS } | DT_NOPREFIX);
    SelectObject(dc, old);
}

unsafe fn paint(hwnd: HWND, ui: &Ui) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
    let old = SelectObject(mem, bmp);
    draw(mem, rc, ui);
    BitBlt(hdc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

/// Debug aid: `bifrost --render-settings out.bmp` draws the settings UI offscreen.
pub fn render_to_bmp(path: &str, light: bool) {
    unsafe {
        let k = 1.0;
        let mut cfg = Settings::default();
        cfg.theme = if light { Theme::Light } else { Theme::Dark };
        let ui = Ui { k, cfg, start: true, hover: None, f_body: font(14.0, 400), f_bold: font(14.0, 700),
                      f_small: font(13.0, 400), tracking: false, capture: None };
        let (w, h) = (WIDTH as i32, geometry(k).height);
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        draw(mem, RECT { left: 0, top: 0, right: w, bottom: h }, &ui);
        SelectObject(mem, old);
        gfx::save_bmp(mem, bmp, w, h, path);
    }
}

unsafe fn draw(mem: HDC, rc: RECT, ui: &Ui) {
    SetBkMode(mem, TRANSPARENT as i32);
    let light = resolve_light(ui.cfg.theme);
    let p = palette(light);
    let k = ui.k;
    let s = |v: f32| (v * k) as i32;
    let b = CreateSolidBrush(p.bg);
    FillRect(mem, &rc, b);
    DeleteObject(b);

    let g = gfx::begin(mem);
    let geo = geometry(k);
    let hairline = |r: &RECT| {
        let b = CreateSolidBrush(p.border);
        FillRect(mem, r, b);
        DeleteObject(b);
    };

    // header: horizontal brand logo (mark + outlined Outfit SemiBold wordmark from docs/bifrost/logo.svg)
    let hs = s(52.0);
    let (ix, iy) = (s(MARGIN - 4.0), s(18.0));
    gfx::draw_mark(g, ix as f32, iy as f32, hs as f32); // vector, stays sharp at any DPI
    // logo.svg: viewBox 128 tall, wordmark path translated by (156, 89.2); #10272E, white on dark
    let sc = hs as f32 / 128.0;
    let word = if light { rgb(16, 39, 46) } else { rgb(255, 255, 255) };
    // wordmark nudged up so wordmark + tagline are centred on the mark
    let lift = 7.0 * k;
    gfx::fill_svg_path(g, wordmark_path(), ix as f32 + 156.0 * sc, iy as f32 + 89.2 * sc - lift, sc, argb(word, 255));

    // tagline under the wordmark: product family style ("Alt+Tab" in the brand colour)
    let (tx, ty) = (ix + (156.0 * sc) as i32, iy + (89.2 * sc - lift) as i32 + s(6.0));
    let old = SelectObject(mem, ui.f_small);
    let mut sz: SIZE = zeroed();
    let lead: Vec<u16> = "Alt+Tab ".encode_utf16().collect();
    GetTextExtentPoint32W(mem, lead.as_ptr(), lead.len() as i32, &mut sz);
    SelectObject(mem, old);
    let line = |left: i32| RECT { left, top: ty, right: s(WIDTH), bottom: ty + s(18.0) };
    text(mem, ui.f_small, "Alt+Tab", line(tx), p.primary, DT_LEFT | DT_VCENTER);
    text(mem, ui.f_small, "확장", line(tx + sz.cx), p.dim, DT_LEFT | DT_VCENTER);

    for (label, r) in &geo.labels {
        text(mem, ui.f_bold, label, *r, p.fg, DT_LEFT | DT_VCENTER);
    }
    for c in &geo.cards {
        gfx::bordered(g, c.left as f32, c.top as f32, (c.right - c.left) as f32, (c.bottom - c.top) as f32, 10.0 * k, argb(p.border, 255), argb(p.bg, 255));
    }

    for (id, label, row, first) in &geo.rows {
        if !first {
            hairline(&RECT { left: row.left + 1, top: row.top, right: row.right - 1, bottom: row.top + 1 });
        }
        let label_rect = if *id == VIEW {
            RECT { left: row.left + s(16.0), top: row.top + s(14.0), right: row.right - s(16.0), bottom: row.top + s(40.0) }
        } else {
            RECT { left: row.left + s(16.0), top: row.top, right: row.right - s(16.0), bottom: row.bottom }
        };
        text(mem, ui.f_body, label, label_rect, p.fg, DT_LEFT | DT_VCENTER);
        let parts = ctl_rects(*id, row, k);
        let val = value(*id, ui);
        let hov = |part: u8| ui.hover == Some((*id, part));
        let f = |r: &RECT| (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);

        match *id {
            THEME | TRIG => {
                // segmented control (shadcn "tabs")
                let seg: Vec<&(u8, RECT)> = parts.iter().filter(|(pt, _)| *pt != CHIP).collect();
                let (a, z) = (seg[0].1, seg[seg.len() - 1].1);
                gfx::fill_round(g, a.left as f32, a.top as f32, (z.right - a.left) as f32, (a.bottom - a.top) as f32, 8.0 * k, argb(p.muted, 255));
                for (i, (pt, r)) in seg.iter().enumerate() {
                    let on = i == val;
                    let inset = 3.0 * k;
                    let (x, y, w, h) = (r.left as f32 + inset, r.top as f32 + inset, (r.right - r.left) as f32 - 2.0 * inset, (r.bottom - r.top) as f32 - 2.0 * inset);
                    if on {
                        gfx::bordered(g, x, y, w, h, 6.0 * k, argb(p.tab_border, 255), argb(p.tab_on, 255));
                    }
                    let col = if on || hov(*pt) { p.fg } else { p.dim };
                    text(mem, ui.f_small, segs(*id)[i], *r, col, DT_CENTER | DT_VCENTER);
                }
            }
            _ => {}
        }
        for (pt, r) in &parts {
            if *id == VIEW {
                view_tile(mem, g, ui, &p, *pt as usize, r, val == *pt as usize, hov(*pt));
                continue;
            }
            let (x, y, w, h) = f(r);
            if *pt == CHIP {
                // select trigger: outlined, chevron on the right
                let bg = if hov(CHIP) { p.muted } else { p.bg };
                gfx::bordered(g, x, y, w, h, 6.0 * k, argb(p.input, 255), argb(bg, 255));
                let vk = match *id { TRIG => ui.cfg.trigger_key, MINK => ui.cfg.minimize_key, ALLK => ui.cfg.all_key, _ => ui.cfg.close_key };
                let capturing = ui.capture == Some(*id);
                let label = if capturing { "키를 누르세요".to_string() } else { key_label(vk) };
                text(mem, ui.f_small, &label, RECT { left: r.left + s(12.0), top: r.top, right: r.right - s(28.0), bottom: r.bottom }, if capturing { p.primary } else { p.fg }, DT_LEFT | DT_VCENTER);
                let (cx, cy, d) = (x + w - 16.0 * k, y + h / 2.0, 3.5 * k);
                let c = argb(p.dim, 255);
                gfx::line(g, cx - d, cy - d * 0.5, cx, cy + d * 0.5, 1.4 * k, c);
                gfx::line(g, cx, cy + d * 0.5, cx + d, cy - d * 0.5, 1.4 * k, c);
            } else if !matches!(*id, VIEW | THEME | TRIG) {
                // switch
                let on = val == 1;
                gfx::fill_round(g, x, y, w, h, h / 2.0, argb(if on { p.primary } else { p.input }, 255));
                let d = h - 4.0 * k;
                let kx = if on { x + w - d - 2.0 * k } else { x + 2.0 * k };
                let thumb = if on || light { rgb(255, 255, 255) } else { p.fg };
                gfx::fill_ellipse(g, kx, y + 2.0 * k, d, d, argb(thumb, 255));
            }
        }
    }
    gfx::end(g);

    text(mem, ui.f_small, "변경 사항은 바로 적용됩니다. 전환 화면에서 글자를 입력하면 검색하고, 마우스 가운데 버튼으로 창을 닫습니다.",
         geo.footer, p.dim, DT_LEFT | DT_WORDBREAK);
}

/// One selectable preview tile of the view-mode picker (miniature of the real switcher).
unsafe fn view_tile(mem: HDC, g: gfx::G, ui: &Ui, p: &Palette, i: usize, r: &RECT, selected: bool, hover: bool) {
    let k = ui.k;
    let s = |v: f32| v * k;
    let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let inner = if hover { p.muted } else { p.bg };
    if selected {
        gfx::fill_round(g, x, y, w, h, s(8.0), argb(p.primary, 255));
        gfx::fill_round(g, x + s(2.0), y + s(2.0), w - s(4.0), h - s(4.0), s(6.0), argb(inner, 255));
    } else {
        gfx::bordered(g, x, y, w, h, s(8.0), argb(p.input, 255), argb(inner, 255));
    }
    let (ax, ay, aw, ah) = (x + s(12.0), y + s(12.0), w - s(24.0), s(40.0));
    match i {
        0 => {
            let cw = (aw - s(6.0)) / 2.0;
            for c in 0..2 {
                let cx = ax + c as f32 * (cw + s(6.0));
                if c == 0 {
                    gfx::bordered(g, cx, ay, cw, ah, s(4.0), argb(p.primary, 255), argb(p.muted, 255));
                } else {
                    gfx::fill_round(g, cx, ay, cw, ah, s(4.0), argb(p.muted, 255));
                }
                gfx::fill_ellipse(g, cx + s(4.0), ay + s(4.0), s(5.0), s(5.0), argb(p.dim, 255));
                gfx::fill_round(g, cx + s(12.0), ay + s(5.0), cw * 0.4, s(3.0), s(1.5), argb(p.dim, 255));
                gfx::fill_round(g, cx + s(3.0), ay + s(13.0), cw - s(6.0), ah - s(16.0), s(3.0), argb(p.input, 255));
            }
        }
        1 => {
            let gap = s(5.0);
            let sz = ((aw - 3.0 * gap) / 4.0).min(ah);
            for c in 0..4 {
                let col = if c == 1 { p.primary } else { p.input };
                gfx::fill_round(g, ax + c as f32 * (sz + gap), ay + (ah - sz) / 2.0, sz, sz, s(5.0), argb(col, 255));
            }
        }
        _ => {
            let rh = ah / 3.0;
            for c in 0..3 {
                let ry = ay + c as f32 * rh;
                if c == 0 {
                    gfx::fill_round(g, ax, ry, aw, rh - s(2.0), s(3.0), argb(p.muted, 255));
                }
                let cy = ry + (rh - s(2.0)) / 2.0;
                gfx::fill_ellipse(g, ax + s(4.0), cy - s(2.5), s(5.0), s(5.0), argb(p.dim, 255));
                gfx::fill_round(g, ax + s(13.0), cy - s(1.5), aw * [0.55, 0.4, 0.5][c], s(3.0), s(1.5), argb(p.dim, 255));
            }
        }
    }
    let cap = RECT { left: r.left, top: r.bottom - (26.0 * k) as i32, right: r.right, bottom: r.bottom - (6.0 * k) as i32 };
    text(mem, ui.f_small, segs(VIEW)[i], cap, if selected { p.fg } else { p.dim }, DT_CENTER | DT_VCENTER);
}

// ───────────────────────── window proc ─────────────────────────

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_PAINT => {
            UI.with(|u| {
                if let Some(ui) = u.borrow().as_ref() {
                    paint(hwnd, ui);
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    let h = hit(ui, x, y).map(|(id, p, _)| (id, p));
                    if !ui.tracking {
                        let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        TrackMouseEvent(&mut t);
                        ui.tracking = true;
                    }
                    if h != ui.hover {
                        ui.hover = h;
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            });
            0
        }
        WM_MOUSELEAVE => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    ui.tracking = false;
                    ui.hover = None;
                    InvalidateRect(hwnd, null(), 0);
                }
            });
            0
        }
        WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
            let over = UI.with(|u| u.borrow().as_ref().map_or(false, |ui| ui.hover.is_some()));
            SetCursor(LoadCursorW(null_mut(), if over { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_LBUTTONDOWN => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    if ui.capture.take().is_some() {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    click(hwnd, ui, x, y);
                }
            });
            0
        }
        WM_PICK => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    if lp == 0 {
                        ui.capture = Some(wp as u8); // "직접 지정…": wait for the next key
                        InvalidateRect(hwnd, null(), 0);
                        SetFocus(hwnd);
                    } else {
                    match wp as u8 {
                        TRIG => ui.cfg.trigger_key = lp as u16,
                        CLOSE => ui.cfg.close_key = lp as u16,
                        MINK => ui.cfg.minimize_key = lp as u16,
                        ALLK => ui.cfg.all_key = lp as u16,
                        _ => {}
                    }
                    commit(hwnd, ui);
                    }
                }
            });
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if capturing(hwnd, wp as u16) => 0,
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            DestroyWindow(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().take() {
                    for f in [ui.f_body, ui.f_bold, ui.f_small] {
                        DeleteObject(f);
                    }
                }
            });
            WND.store(null_mut(), Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Makes the native title bar follow the app theme (dark/white; flat colours on Windows 11).
unsafe fn update_title_bar(hwnd: HWND, light: bool) {
    let p = palette(light);
    let dark: i32 = !light as i32;
    DwmSetWindowAttribute(hwnd, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, &dark as *const _ as _, 4);
    DwmSetWindowAttribute(hwnd, 19, &dark as *const _ as _, 4); // pre-20H1 builds
    for (attr, c) in [(35u32, p.bg), (36, p.fg), (34, p.border)] {
        DwmSetWindowAttribute(hwnd, attr, &c as *const _ as _, 4);
    }
    SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
}

/// The wordmark outline: the `d` attribute of the path translated by (156 89.2) in logo.svg.
fn wordmark_path() -> &'static str {
    const SVG: &str = include_str!("../docs/bifrost/logo.svg");
    let at = SVG.find("translate(156 89.2)").unwrap_or(0);
    let rest = &SVG[at..];
    let start = rest.find(" d=\"").map_or(0, |i| i + 4);
    let end = rest[start..].find('"').map_or(0, |i| start + i);
    &rest[start..end]
}

/// Human-readable key name for the chip (falls back to the OS key name).
fn key_label(vk: u16) -> String {
    let n = key_name(vk);
    if !n.starts_with("0x") {
        return n;
    }
    unsafe {
        let sc = MapVirtualKeyW(vk as u32, 0);
        let ext = matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B | 0x5C | 0x6F | 0x90) as i32;
        let mut b = [0u16; 32];
        let len = GetKeyNameTextW(((sc as i32) << 16 | ext << 24) as i32, b.as_mut_ptr(), 32);
        if len > 0 { String::from_utf16_lossy(&b[..len as usize]) } else { n }
    }
}

/// While a shortcut row is waiting for a key, consume the key press. Returns true if handled.
fn capturing(hwnd: HWND, vk: u16) -> bool {
    UI.with(|u| {
        let mut b = u.borrow_mut();
        let Some(ui) = b.as_mut() else { return false };
        let Some(id) = ui.capture else { return false };
        // modifiers alone are not shortcuts; wait for a real key
        if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0x14 | 0x90 | 0x91) {
            return true;
        }
        ui.capture = None;
        // Esc cancels; the trigger key itself would make switching impossible
        if vk != VK_ESCAPE && vk != ui.cfg.trigger_key {
            match id {
                CLOSE => ui.cfg.close_key = vk,
                ALLK => ui.cfg.all_key = vk,
                _ => ui.cfg.minimize_key = vk,
            }
            unsafe { commit(hwnd, ui) };
        } else {
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        true
    })
}
