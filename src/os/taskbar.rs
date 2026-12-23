//! 多屏、异构 DPI 与任务栏自动隐藏场景下的窗口贴边坐标计算。

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};

/// 启用进程级 Per-Monitor DPI Awareness V2
pub fn enable_per_monitor_dpi_awareness() {
    // SAFETY: 在创建任何窗口前调用，失败时仅记录警告并继续运行。
    unsafe {
        if let Err(err) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        {
            tracing::warn!("启用 Per-Monitor DPI V2 失败（可能已在清单中声明）: {err}");
        }
    }
}

/// 根据窗口当前 DPI 计算整数倍像素缩放系数（96 DPI -> 2x，144+ DPI -> 3x，192+ DPI -> 4x）
pub fn integer_scale_for_window(hwnd: HWND) -> usize {
    // SAFETY: GetDpiForWindow 接受有效 HWND；若返回 0 则回退到标准 96 DPI。
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let effective_dpi = if dpi == 0 { 96 } else { dpi };
    integer_scale_for_dpi(effective_dpi)
}

/// 纯函数：将 DPI 映射为锐利整数缩放倍率
pub const fn integer_scale_for_dpi(dpi: u32) -> usize {
    // 逻辑画布为 120×90，在 100% (96 DPI) 下默认 2x = 240×180
    let scaled = (dpi * 2 + 48) / 96;
    if scaled < 2 { 2 } else { scaled as usize }
}

/// 检测系统任务栏是否开启了“自动隐藏”
pub fn is_taskbar_auto_hide() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: APPBARDATA 已正确初始化 cbSize。
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    (state & (ABS_AUTOHIDE as usize)) != 0
}

/// 获取指定窗口所在显示器的物理边界与工作区，计算贴合任务栏顶边（或自动隐藏底边）的左上角坐标
pub fn dock_position_for_window(
    hwnd: HWND,
    win_w: i32,
    win_h: i32,
    preferred_x: Option<i32>,
) -> (i32, i32) {
    let auto_hide = is_taskbar_auto_hide();

    // SAFETY: MonitorFromWindow / GetMonitorInfoW 均传入已初始化结构体。
    let (monitor_rect, work_rect) = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            (info.rcMonitor, info.rcWork)
        } else {
            let fallback = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            };
            (fallback, fallback)
        }
    };

    compute_dock_position(
        monitor_rect,
        work_rect,
        win_w,
        win_h,
        auto_hide,
        preferred_x,
    )
}

/// 将水平拖动后的 X 坐标钳位在当前显示器工作区范围内，并保持底部贴边 Y 坐标
pub fn clamp_drag_position(hwnd: HWND, desired_x: i32, win_w: i32, win_h: i32) -> (i32, i32) {
    dock_position_for_window(hwnd, win_w, win_h, Some(desired_x))
}

/// 计算悬浮在常驻渔夫小窗正上方的独立鱼获浮窗坐标，并钳位在当前显示器工作区内防裁剪
pub fn popup_position_above_anchor(
    hwnd: HWND,
    anchor_x: i32,
    anchor_y: i32,
    anchor_w: i32,
    popup_w: i32,
    popup_h: i32,
) -> (i32, i32) {
    // SAFETY: MonitorFromWindow / GetMonitorInfoW 均传入已初始化结构体。
    let work_rect = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    };

    compute_popup_position(work_rect, anchor_x, anchor_y, anchor_w, popup_w, popup_h)
}

/// 纯函数计算鱼获浮窗坐标，便于离线单元测试
pub fn compute_popup_position(
    work_rect: RECT,
    anchor_x: i32,
    anchor_y: i32,
    anchor_w: i32,
    popup_w: i32,
    popup_h: i32,
) -> (i32, i32) {
    let min_x = work_rect.left + 8;
    let max_x = (work_rect.right - popup_w - 8).max(min_x);
    let centered_x = anchor_x + (anchor_w - popup_w) / 2;
    let x = centered_x.clamp(min_x, max_x);

    let min_y = work_rect.top + 8;
    let desired_y = anchor_y - popup_h - 6;
    let y = desired_y.max(min_y);

    (x, y)
}

/// 纯函数计算贴边位置，便于离线单元测试
pub fn compute_dock_position(
    monitor_rect: RECT,
    work_rect: RECT,
    win_w: i32,
    win_h: i32,
    auto_hide: bool,
    preferred_x: Option<i32>,
) -> (i32, i32) {
    // 若开启任务栏自动隐藏，则直接贴合显示器底边，避免渔夫悬空
    let dock_bottom = if auto_hide {
        monitor_rect.bottom
    } else {
        work_rect.bottom
    };

    let min_x = work_rect.left;
    let max_x = (work_rect.right - win_w).max(min_x);
    let default_x = (work_rect.right - win_w - 160).clamp(min_x, max_x);
    let x = preferred_x.unwrap_or(default_x).clamp(min_x, max_x);
    let y = dock_bottom - win_h;

    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_maps_to_expected_integer_scale() {
        assert_eq!(integer_scale_for_dpi(96), 2);
        assert_eq!(integer_scale_for_dpi(120), 3);
        assert_eq!(integer_scale_for_dpi(144), 3);
        assert_eq!(integer_scale_for_dpi(192), 4);
    }

    #[test]
    fn dock_position_respects_work_area_and_auto_hide() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032, // 底部 48px 任务栏
        };

        // 普通模式：底部对齐 work.bottom (1032)
        let (x, y) = compute_dock_position(monitor, work, 240, 180, false, Some(1000));
        assert_eq!((x, y), (1000, 1032 - 180));

        // 自动隐藏任务栏模式：底部对齐 monitor.bottom (1080)
        let (_, y_auto) = compute_dock_position(monitor, work, 240, 180, true, Some(1000));
        assert_eq!(y_auto, 1080 - 180);

        // 越界拖动时自动钳位到显示器内
        let (x_clamped, _) = compute_dock_position(monitor, work, 240, 180, false, Some(9999));
        assert_eq!(x_clamped, 1920 - 240);
    }

    #[test]
    fn popup_position_stays_clamped_within_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        // 渔夫靠右边缘时，独立鱼获浮窗自动向左收敛，绝不被屏幕裁掉
        let (x, y) = compute_popup_position(work, 1680, 852, 240, 312, 148);
        assert_eq!(x, 1920 - 312 - 8);
        assert_eq!(y, 852 - 148 - 6);
    }
}
