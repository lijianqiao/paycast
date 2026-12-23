//! 系统托盘图标与右键菜单（支持 Explorer 重启后通过 TaskbarCreated 自动重建）。

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION, LoadIconW,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SetForegroundWindow, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP,
};
use windows::core::w;

/// 托盘回调消息号
pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;

/// 托盘菜单命令 ID
pub const CMD_OPEN_ENCYCLOPEDIA: usize = 1000;
pub const CMD_TOGGLE_VISIBLE: usize = 1001;
pub const CMD_TOGGLE_CAPTURE_HIDE: usize = 1002;
pub const CMD_REDOCK_TASKBAR: usize = 1003;
pub const CMD_TOGGLE_MUTE: usize = 1004;
pub const CMD_TOGGLE_EASTER_EGG: usize = 1005;
pub const CMD_EXIT: usize = 1099;

const TRAY_ICON_ID: u32 = 1;

fn build_notify_icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        ..Default::default()
    };

    // SAFETY: 使用系统默认应用图标占位，无需外部 .ico 文件
    if let Ok(icon) = unsafe { LoadIconW(None, IDI_APPLICATION) } {
        nid.hIcon = icon;
    }

    let tip: Vec<u16> = "带薪甩竿 (PayCast) - Ctrl+Alt+H 一键隐身"
        .encode_utf16()
        .collect();
    let copy_len = tip.len().min(nid.szTip.len().saturating_sub(1));
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

    nid
}

/// 添加或重建系统托盘图标
pub fn add_tray_icon(hwnd: HWND) {
    let nid = build_notify_icon_data(hwnd);
    // SAFETY: nid 已正确初始化 cbSize 与有效 HWND。
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
    if !ok {
        tracing::warn!("添加系统托盘图标失败");
    }
}

/// 移除系统托盘图标
pub fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    // SAFETY: nid 已正确初始化 cbSize 与有效 HWND。
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// 在光标位置弹出托盘右键菜单
pub fn show_tray_menu(
    hwnd: HWND,
    visible: bool,
    capture_excluded: bool,
    muted: bool,
    easter_egg: bool,
) {
    // SAFETY: 所有菜单句柄均在函数结束前 DestroyMenu 释放。
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_ENCYCLOPEDIA, w!("打开图鉴与设置"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        let visible_label = if visible {
            w!("隐藏渔夫 (Ctrl+Alt+H)")
        } else {
            w!("显示渔夫 (Ctrl+Alt+H)")
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_VISIBLE, visible_label);

        let capture_flags = MF_STRING
            | if capture_excluded {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let _ = AppendMenuW(
            menu,
            capture_flags,
            CMD_TOGGLE_CAPTURE_HIDE,
            w!("防截屏/共享屏幕隐身"),
        );

        let mute_flags = MF_STRING | if muted { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, mute_flags, CMD_TOGGLE_MUTE, w!("静音 8-bit 音效"));

        let egg_flags = MF_STRING | if easter_egg { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(
            menu,
            egg_flags,
            CMD_TOGGLE_EASTER_EGG,
            w!("职场彩蛋（本地脱敏）"),
        );

        let _ = AppendMenuW(menu, MF_STRING, CMD_REDOCK_TASKBAR, w!("重新贴边对齐"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("退出带薪甩竿"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);

        // Win32 托盘菜单规范：弹出前先置前，确保点击空白处时菜单能正确关闭
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}
