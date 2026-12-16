//! bifrost — an Alt+Tab switcher with live previews that, by default, lists
//! only windows that are actually on screen.
#![windows_subsystem = "windows"]

mod gfx;
mod hook;
mod settings;
mod settings_ui;
mod switcher;

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use switcher::{wide, OVERLAY, WM_TRAY};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--render-switcher") {
        let light = args.iter().any(|a| a == "--light");
        let view = match args.iter().position(|a| a == "--view").and_then(|j| args.get(j + 1)).map(|s| s.as_str()) {
            Some("icons") => settings::View::Icons,
            Some("titles") => settings::View::Titles,
            _ => settings::View::Thumbs,
        };
        let scale: f32 = args.iter().position(|a| a == "--scale").and_then(|j| args.get(j + 1)).and_then(|s| s.parse().ok()).unwrap_or(1.0);
        switcher::render_demo(args.get(i + 1).map_or("switcher.bmp", |s| s.as_str()), light, view, scale);
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--render-settings") {
        let light = args.iter().any(|a| a == "--light");
        settings_ui::render_to_bmp(args.get(i + 1).map_or("settings.bmp", |s| s.as_str()), light);
        return;
    }
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide("bifrost-single-instance").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinst = GetModuleHandleW(null());
        let class = wide("BifrostOverlay");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(switcher::wndproc),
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
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide("bifrost").as_ptr(),
            WS_POPUP,
            0, 0, 10, 10,
            null_mut(), null_mut(), hinst, null(),
        );
        OVERLAY.store(hwnd, Ordering::Relaxed);
        switcher::init(hwnd, hinst);
        switcher::set_settings(settings::Settings::load());

        // Tray icon: double-click = settings, right-click = menu.
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        let icon = LoadImageW(
            hinst, 1 as *const u16, IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR,
        );
        nid.hIcon = if icon.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { icon as _ };
        for (d, s) in nid.szTip.iter_mut().zip("bifrost".encode_utf16()) {
            *d = s;
        }
        Shell_NotifyIconW(NIM_ADD, &nid);

        if std::env::args().any(|a| a == "--settings") {
            settings_ui::open();
        }

        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook::proc), hinst, 0);
        if hook.is_null() {
            Shell_NotifyIconW(NIM_DELETE, &nid);
            return;
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(hook);
        Shell_NotifyIconW(NIM_DELETE, &nid);
        CloseHandle(mutex);
    }
}
