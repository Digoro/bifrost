//! Low-level keyboard hook: swallows the trigger combo and drives the overlay
//! through window messages (the hook itself does no real work).

use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::switcher::*;

const MARK: usize = 0xB1F2057; // dwExtraInfo tag on our own injected keys

/// The "all" key is being held: auto-repeat must not flip the toggle back and forth.
static ALL_HELD: AtomicBool = AtomicBool::new(false);

unsafe fn post(msg: u32, wp: usize) {
    let h = OVERLAY.load(Relaxed);
    if !h.is_null() {
        PostMessageW(h, msg, wp, 0);
    }
}

fn pressed(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// Press+release an unassigned key so releasing a lone Alt is not treated as
/// a "focus the menu bar" gesture by the foreground app.
unsafe fn inject_dummy_key() {
    let mk = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: 0xE8, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: MARK },
        },
    };
    let inputs = [mk(0), mk(KEYEVENTF_KEYUP)];
    SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
}

/// First typed character for the search box. Left empty for Korean layouts,
/// where the raw key would be the wrong jamo; the user just types again.
unsafe fn first_char(vk: u16) -> u16 {
    let tid = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
    let lang = (GetKeyboardLayout(tid) as usize) & 0x3FF;
    if lang != 0x12 && (matches!(vk, 0x30..=0x39 | 0x41..=0x5A)) {
        (vk as u8).to_ascii_lowercase() as u16
    } else {
        0
    }
}

pub unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != MARK {
            let down = wp == WM_KEYDOWN as usize || wp == WM_SYSKEYDOWN as usize;
            let up = wp == WM_KEYUP as usize || wp == WM_SYSKEYUP as usize;
            let vk = k.vkCode as u16;
            let mode = MODE.load(Relaxed);
            let ctrl_trigger = TRIG_MOD.load(Relaxed) == 1;
            let (tkey, ckey, mkey) = (TRIG_KEY.load(Relaxed), CLOSE_KEY.load(Relaxed), MIN_KEY.load(Relaxed));
            let akey = ALL_KEY.load(Relaxed);
            let alt = k.flags & LLKHF_ALTDOWN != 0;
            let shift = pressed(VK_SHIFT) as usize;
            let combo = if ctrl_trigger { pressed(VK_CONTROL) && !alt } else { alt && !pressed(VK_CONTROL) };

            if vk == akey && up {
                ALL_HELD.store(false, Relaxed);
            }

            if vk == tkey {
                if down {
                    if mode == 2 {
                        post(WM_NEXT, shift);
                        return 1;
                    }
                    if mode == 1 || combo {
                        if mode == 0 {
                            MODE.store(1, Relaxed);
                            inject_dummy_key();
                        }
                        post(WM_NEXT, shift);
                        return 1;
                    }
                } else if up && mode != 0 {
                    return 1;
                }
            } else if mode == 0 && down && vk == akey && combo {
                MODE.store(1, Relaxed);
                ALL_HELD.store(true, Relaxed);
                inject_dummy_key();
                post(WM_TOGGLE_ALL, shift);
                return 1;
            } else if mode == 1 {
                let trigger_mod_up = if ctrl_trigger {
                    matches!(vk, VK_LCONTROL | VK_RCONTROL | VK_CONTROL)
                } else {
                    matches!(vk, VK_LMENU | VK_RMENU | VK_MENU)
                };
                if up && trigger_mod_up {
                    MODE.store(0, Relaxed);
                    post(WM_COMMIT, 0);
                } else if down {
                    match vk {
                        VK_ESCAPE => {
                            MODE.store(0, Relaxed);
                            post(WM_CANCEL, 0);
                            return 1;
                        }
                        VK_LEFT | VK_UP => {
                            post(WM_NEXT, 1);
                            return 1;
                        }
                        VK_RIGHT | VK_DOWN => {
                            post(WM_NEXT, 0);
                            return 1;
                        }
                        _ if vk == mkey && vk != ckey => {
                            post(WM_MIN_SEL, 0);
                            return 1;
                        }
                        _ if vk == ckey => {
                            post(WM_CLOSE_SEL, 0);
                            return 1;
                        }
                        _ if vk == akey => {
                            if !ALL_HELD.swap(true, Relaxed) {
                                post(WM_TOGGLE_ALL, shift);
                            }
                            return 1;
                        }
                        0x30..=0x39 | 0x41..=0x5A | VK_OEM_2 => {
                            MODE.store(2, Relaxed);
                            post(WM_SEARCH, first_char(vk) as usize);
                            return 1;
                        }
                        _ => {}
                    }
                } else if up && (vk == ckey || vk == mkey || vk == akey || matches!(vk, VK_ESCAPE | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)) {
                    return 1;
                }
            } else if mode == 2 && down {
                match vk {
                    VK_ESCAPE => {
                        MODE.store(0, Relaxed);
                        post(WM_CANCEL, 0);
                        return 1;
                    }
                    VK_RETURN => {
                        MODE.store(0, Relaxed);
                        post(WM_COMMIT, 0);
                        return 1;
                    }
                    VK_UP => {
                        post(WM_NEXT, 1);
                        return 1;
                    }
                    VK_DOWN => {
                        post(WM_NEXT, 0);
                        return 1;
                    }
                    VK_TAB => {
                        post(WM_NEXT, shift);
                        return 1;
                    }
                    _ => {}
                }
            }
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}


