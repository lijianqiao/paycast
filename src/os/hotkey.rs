//! 全局快捷键注册（运行于主线程 Win32 消息循环，通过 WM_HOTKEY 接收）。
//!
//! 默认使用 `Ctrl + Alt + H`（老板键隐身）与 `Ctrl + Alt + F`（快捷收杆），
//! 避免 `Alt + Shift` 误触 Windows 默认输入法切换。

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};

/// 老板键一键隐身/恢复 ID
pub const HOTKEY_BOSS_HIDE: i32 = 1;
/// 快捷盲操收杆 ID（M2 接入状态机）
pub const HOTKEY_QUICK_REEL: i32 = 2;

/// 为目标窗口注册全局快捷键
pub fn register_global_hotkeys(hwnd: HWND) {
    let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;

    // SAFETY: hwnd 为当前线程拥有的有效窗口句柄。
    unsafe {
        if let Err(err) = RegisterHotKey(hwnd, HOTKEY_BOSS_HIDE, modifiers, u32::from(b'H')) {
            tracing::warn!("注册老板键 Ctrl+Alt+H 失败（可能已被其他软件占用）: {err}");
        } else {
            tracing::info!("已注册全局老板键: Ctrl+Alt+H");
        }

        if let Err(err) = RegisterHotKey(hwnd, HOTKEY_QUICK_REEL, modifiers, u32::from(b'F')) {
            tracing::warn!("注册快捷收杆键 Ctrl+Alt+F 失败（可能已被其他软件占用）: {err}");
        } else {
            tracing::info!("已注册全局快捷收杆键: Ctrl+Alt+F");
        }
    }
}

/// 注销全局快捷键
pub fn unregister_global_hotkeys(hwnd: HWND) {
    // SAFETY: 与 register_global_hotkeys 成对调用。
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_BOSS_HIDE);
        let _ = UnregisterHotKey(hwnd, HOTKEY_QUICK_REEL);
    }
}
