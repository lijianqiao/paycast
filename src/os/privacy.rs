//! 职场防社死隐私模块：
//! 1. 防截屏/防共享屏幕隐身（WDA_EXCLUDEFROMCAPTURE）
//! 2. 全屏应用与演示模式自动避让检测（SHQueryUserNotificationState）

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

/// 设置窗口是否对截屏、录屏及会议共享屏幕隐身（仅本机肉眼可见）
pub fn set_capture_excluded(hwnd: HWND, excluded: bool) -> bool {
    let affinity = if excluded {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    // SAFETY: hwnd 为当前线程拥有的有效窗口句柄。
    match unsafe { SetWindowDisplayAffinity(hwnd, affinity) } {
        Ok(()) => {
            tracing::info!("防截屏/共享屏幕隐身状态已切换为: {excluded}");
            true
        }
        Err(err) => {
            tracing::warn!("设置 SetWindowDisplayAffinity 失败: {err}");
            false
        }
    }
}

/// 检测当前是否处于全屏游戏、全屏视频或 PPT 演示状态
pub fn should_auto_hide_for_fullscreen() -> bool {
    // SAFETY: SHQueryUserNotificationState 为只读系统状态查询。
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        ),
        Err(_) => false,
    }
}
