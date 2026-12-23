//! 纯 Win32 `WS_EX_LAYERED` + `UpdateLayeredWindow` 常驻透明像素小窗。
//!
//! 特性：
//! - 原生 Per-Pixel Alpha 合成（Premultiplied BGRA），无黑底/灰边；
//! - `alpha == 0` 区域由 Windows 合成器原生鼠标穿透，零轮询、零点穿延迟；
//! - `WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE` 不占任务栏与 Alt+Tab，点击不抢工作窗口焦点；
//! - 隐藏或全屏避让时彻底销毁渲染定时器（0 FPS）。

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use anyhow::{Context, Result};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, KillTimer, MSG,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOSIZE, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_CAPTURECHANGED, WM_COMMAND, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use crate::game::renderer::{LOGICAL_HEIGHT, LOGICAL_WIDTH, OverlayRenderer};
use crate::os::{hotkey, privacy, taskbar, tray};

const TIMER_RENDER_ID: usize = 1;
const TIMER_FULLSCREEN_ID: usize = 2;

/// 挂机态 8 FPS（125ms 一帧）
const IDLE_RENDER_INTERVAL_MS: u32 = 125;
/// 全屏/演示模式低频检测间隔（1.5s）
const FULLSCREEN_CHECK_INTERVAL_MS: u32 = 1500;

struct OverlayState {
    hwnd: HWND,
    taskbar_created_msg: u32,
    renderer: OverlayRenderer,
    bgra_buf: Vec<u8>,
    frame: u64,
    scale: usize,
    pos_x: i32,
    pos_y: i32,
    manually_hidden: bool,
    fullscreen_hidden: bool,
    capture_excluded: bool,
    render_timer_active: bool,
    dragging: bool,
    drag_start_cursor_x: i32,
    drag_start_win_x: i32,
}

impl OverlayState {
    fn new(hwnd: HWND, taskbar_created_msg: u32) -> Self {
        let scale = taskbar::integer_scale_for_window(hwnd);
        let win_w = (LOGICAL_WIDTH * scale) as i32;
        let win_h = (LOGICAL_HEIGHT * scale) as i32;
        let (pos_x, pos_y) = taskbar::dock_position_for_window(hwnd, win_w, win_h, None);

        Self {
            hwnd,
            taskbar_created_msg,
            renderer: OverlayRenderer::new(),
            bgra_buf: Vec::with_capacity(win_w as usize * win_h as usize * 4),
            frame: 0,
            scale,
            pos_x,
            pos_y,
            manually_hidden: false,
            fullscreen_hidden: false,
            capture_excluded: false,
            render_timer_active: false,
            dragging: false,
            drag_start_cursor_x: 0,
            drag_start_win_x: 0,
        }
    }

    fn window_size(&self) -> (i32, i32) {
        (
            (LOGICAL_WIDTH * self.scale) as i32,
            (LOGICAL_HEIGHT * self.scale) as i32,
        )
    }

    fn is_effectively_visible(&self) -> bool {
        !self.manually_hidden && !self.fullscreen_hidden
    }

    fn sync_visibility_and_timer(&mut self) {
        let visible = self.is_effectively_visible();
        // SAFETY: self.hwnd 为当前线程拥有的有效分层窗口句柄。
        unsafe {
            if visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                if !self.render_timer_active {
                    let _ = SetTimer(self.hwnd, TIMER_RENDER_ID, IDLE_RENDER_INTERVAL_MS, None);
                    self.render_timer_active = true;
                }
            } else {
                if self.render_timer_active {
                    let _ = KillTimer(self.hwnd, TIMER_RENDER_ID);
                    self.render_timer_active = false;
                }
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        if visible {
            self.render_and_present();
        }
    }

    fn redock(&mut self, keep_preferred_x: bool) {
        self.scale = taskbar::integer_scale_for_window(self.hwnd);
        let (win_w, win_h) = self.window_size();
        let preferred_x = keep_preferred_x.then_some(self.pos_x);
        let (x, y) = taskbar::dock_position_for_window(self.hwnd, win_w, win_h, preferred_x);
        self.pos_x = x;
        self.pos_y = y;

        // SAFETY: 仅调整位置与置顶状态，不激活窗口。
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                self.pos_x,
                self.pos_y,
                win_w,
                win_h,
                SWP_NOACTIVATE,
            );
        }
        if self.is_effectively_visible() {
            self.render_and_present();
        }
    }

    fn toggle_boss_hide(&mut self) {
        self.manually_hidden = !self.manually_hidden;
        tracing::info!(
            "老板键切换小窗状态: {}",
            if self.manually_hidden {
                "已隐身 (0 FPS)"
            } else {
                "已恢复显示"
            }
        );
        self.sync_visibility_and_timer();
    }

    fn toggle_capture_excluded(&mut self) {
        let target = !self.capture_excluded;
        if privacy::set_capture_excluded(self.hwnd, target) {
            self.capture_excluded = target;
        }
    }

    fn check_fullscreen_auto_hide(&mut self) {
        let fullscreen = privacy::should_auto_hide_for_fullscreen();
        if fullscreen != self.fullscreen_hidden {
            self.fullscreen_hidden = fullscreen;
            tracing::info!(
                "全屏/演示状态变化: {}",
                if fullscreen {
                    "自动避让隐藏"
                } else {
                    "退出全屏，恢复显示"
                }
            );
            self.sync_visibility_and_timer();
        }
    }

    /// 渲染当前帧并通过 `UpdateLayeredWindow` 提交预乘 BGRA 位图
    fn render_and_present(&mut self) {
        let (win_w, win_h) = self.window_size();
        self.renderer
            .render_frame(self.frame, self.scale, &mut self.bgra_buf);

        // SAFETY: 所有 GDI 对象均在函数内成对创建与释放，指针拷贝长度严格匹配 DIBSection 字节数。
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: win_w,
                    // 负高度表示 top-down DIB，与渲染器行序一致
                    biHeight: -win_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut c_void = std::ptr::null_mut();
            if let Ok(hbitmap) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                if !bits.is_null() {
                    std::ptr::copy_nonoverlapping(
                        self.bgra_buf.as_ptr(),
                        bits as *mut u8,
                        self.bgra_buf.len(),
                    );

                    let old_obj = SelectObject(mem_dc, hbitmap);
                    let pt_dst = POINT {
                        x: self.pos_x,
                        y: self.pos_y,
                    };
                    let size = SIZE {
                        cx: win_w,
                        cy: win_h,
                    };
                    let pt_src = POINT { x: 0, y: 0 };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };

                    if let Err(err) = UpdateLayeredWindow(
                        self.hwnd,
                        screen_dc,
                        Some(&pt_dst),
                        Some(&size),
                        mem_dc,
                        Some(&pt_src),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    ) {
                        tracing::debug!("UpdateLayeredWindow 调用返回错误: {err}");
                    }

                    let _ = SelectObject(mem_dc, old_obj);
                }
                let _ = DeleteObject(hbitmap);
            }

            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
        }
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if self.taskbar_created_msg != 0 && msg == self.taskbar_created_msg {
            tracing::info!("检测到 Explorer 任务栏重建，恢复托盘图标与贴边对齐");
            tray::add_tray_icon(self.hwnd);
            self.redock(true);
            return Some(LRESULT(0));
        }

        match msg {
            WM_TIMER => {
                match wparam.0 {
                    TIMER_RENDER_ID => {
                        if self.is_effectively_visible() {
                            self.frame = self.frame.wrapping_add(1);
                            self.render_and_present();
                        }
                    }
                    TIMER_FULLSCREEN_ID => {
                        self.check_fullscreen_auto_hide();
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_HOTKEY => {
                match wparam.0 as i32 {
                    hotkey::HOTKEY_BOSS_HIDE => self.toggle_boss_hide(),
                    hotkey::HOTKEY_QUICK_REEL => {
                        tracing::info!("收到快捷收杆热键 Ctrl+Alt+F（M2 将接入钓鱼状态机）");
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                tracing::info!("检测到 DPI 或显示器布局变化，重新贴边对齐");
                self.redock(true);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let mut pt = POINT::default();
                // SAFETY: 读取当前光标屏幕坐标并捕获鼠标，用于沿任务栏水平拖动。
                unsafe {
                    let _ = GetCursorPos(&mut pt);
                    let _ = SetCapture(self.hwnd);
                }
                self.dragging = true;
                self.drag_start_cursor_x = pt.x;
                self.drag_start_win_x = self.pos_x;
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if self.dragging {
                    let mut pt = POINT::default();
                    // SAFETY: 获取拖动过程中的光标屏幕坐标。
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    let (win_w, win_h) = self.window_size();
                    let desired_x = self.drag_start_win_x + (pt.x - self.drag_start_cursor_x);
                    let (clamped_x, clamped_y) =
                        taskbar::clamp_drag_position(self.hwnd, desired_x, win_w, win_h);
                    if clamped_x != self.pos_x || clamped_y != self.pos_y {
                        self.pos_x = clamped_x;
                        self.pos_y = clamped_y;
                        // SAFETY: 仅平移窗口位置，保持置顶且不抢焦点。
                        unsafe {
                            let _ = SetWindowPos(
                                self.hwnd,
                                HWND_TOPMOST,
                                self.pos_x,
                                self.pos_y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if self.dragging {
                    self.dragging = false;
                    // SAFETY: 释放鼠标捕获。
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                tray::show_tray_menu(
                    self.hwnd,
                    self.is_effectively_visible(),
                    self.capture_excluded,
                );
                Some(LRESULT(0))
            }
            tray::WM_TRAY_CALLBACK => {
                match lparam.0 as u32 {
                    WM_RBUTTONUP => {
                        tray::show_tray_menu(
                            self.hwnd,
                            self.is_effectively_visible(),
                            self.capture_excluded,
                        );
                    }
                    WM_LBUTTONDBLCLK => {
                        self.toggle_boss_hide();
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_COMMAND => {
                let cmd_id = wparam.0 & 0xFFFF;
                match cmd_id {
                    tray::CMD_TOGGLE_VISIBLE => self.toggle_boss_hide(),
                    tray::CMD_TOGGLE_CAPTURE_HIDE => self.toggle_capture_excluded(),
                    tray::CMD_REDOCK_TASKBAR => self.redock(false),
                    tray::CMD_EXIT => {
                        // SAFETY: 请求销毁主窗口并触发 WM_DESTROY 退出消息循环。
                        unsafe {
                            let _ = DestroyWindow(self.hwnd);
                        }
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                // SAFETY: 清理定时器、全局快捷键与托盘图标，并退出消息循环。
                unsafe {
                    if self.render_timer_active {
                        let _ = KillTimer(self.hwnd, TIMER_RENDER_ID);
                        self.render_timer_active = false;
                    }
                    let _ = KillTimer(self.hwnd, TIMER_FULLSCREEN_ID);
                    hotkey::unregister_global_hotkeys(self.hwnd);
                    tray::remove_tray_icon(self.hwnd);
                    PostQuitMessage(0);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// Win32 窗口过程：严格捕获 panic，确保绝不跨 FFI 边界展开
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA 仅在窗口存活期间指向 run_overlay_loop 创建的 OverlayState。
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut OverlayState;
    if !ptr.is_null() {
        let result = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: 单线程 Win32 消息循环内唯一可变访问，无并发竞争。
            let state = unsafe { &mut *ptr };
            state.handle_message(msg, wparam, lparam)
        }));

        match result {
            Ok(Some(lres)) => return lres,
            Ok(None) => {}
            Err(_) => {
                tracing::error!("Win32 窗口回调捕获到异常 panic，已隔离以防止跨 FFI 崩溃");
            }
        }
    }

    // SAFETY: 未拦截的消息交回系统默认窗口过程处理。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 启动常驻透明分层小窗与 Win32 主消息循环
pub fn run_overlay_loop() -> Result<()> {
    let class_name = w!("PayCastFishingOverlayClass");

    // SAFETY: 按 Win32 规范注册窗口类、创建分层置顶窗、绑定状态并运行主消息循环，
    // 退出循环后置空 GWLP_USERDATA 再回收 Box<OverlayState>。
    unsafe {
        let hmodule = GetModuleHandleW(None).context("获取当前模块句柄失败")?;
        let hinstance: HINSTANCE = hmodule.into();
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };

        if RegisterClassExW(&wc) == 0 {
            anyhow::bail!("注册 Win32 窗口类失败");
        }

        let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            class_name,
            w!("带薪甩竿"),
            WS_POPUP,
            0,
            0,
            (LOGICAL_WIDTH * 2) as i32,
            (LOGICAL_HEIGHT * 2) as i32,
            None,
            None,
            hinstance,
            None,
        )
        .context("创建常驻分层透明窗口失败")?;

        let state = Box::new(OverlayState::new(hwnd, taskbar_created_msg));
        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        // 初始化托盘、全局快捷键与低频全屏避让定时器
        tray::add_tray_icon(hwnd);
        hotkey::register_global_hotkeys(hwnd);
        let _ = SetTimer(
            hwnd,
            TIMER_FULLSCREEN_ID,
            FULLSCREEN_CHECK_INTERVAL_MS,
            None,
        );

        // 首次贴边定位、绘制首帧并显示
        {
            let state_ref = &mut *state_ptr;
            state_ref.redock(true);
            state_ref.sync_visibility_and_timer();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // 消息循环结束后安全释放状态对象
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(state_ptr));
    }

    Ok(())
}
