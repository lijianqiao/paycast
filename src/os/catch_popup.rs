//! 独立短生命周期鱼获弹出浮窗 (`CatchPopup`)。
//!
//! - 采用纯 Win32 `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE`，
//!   绝不抢工作窗口焦点，也不受常驻 240×180 小窗边界裁剪。
//! - 收杆成功时创建，倒计时结束或用户点击卡片后立即销毁释放。

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, GetDC, ReleaseDC,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, PostMessageW, RegisterClassExW, SW_SHOWNOACTIVATE, SetWindowLongPtrW,
    ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use crate::game::renderer::{CatchCardRenderer, POPUP_LOGICAL_HEIGHT, POPUP_LOGICAL_WIDTH};
use crate::game::sprites::CatchItem;
use crate::os::{privacy, taskbar};

/// 通知主窗用户已手动点击关闭鱼获浮窗
pub const WM_POPUP_DISMISSED: u32 = WM_APP + 2;

const FONT_WEIGHT_NORMAL: i32 = 400;
const FONT_WEIGHT_BOLD: i32 = 700;
const DEFAULT_CHARSET_VAL: u32 = 1;
const CLEARTYPE_QUALITY_VAL: u32 = 5;

static POPUP_CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

fn ensure_popup_class_registered(hinstance: HINSTANCE) -> bool {
    *POPUP_CLASS_REGISTERED.get_or_init(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("PayCastCatchPopupClass"),
            ..Default::default()
        };
        // SAFETY: 仅在进程生命周期内注册一次窗口类。
        unsafe { RegisterClassExW(&wc) != 0 }
    })
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP | WM_RBUTTONUP => {
            // SAFETY: GWLP_USERDATA 存储主窗口 HWND（isize），点击卡片即通知主窗销毁自己。
            let owner_raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if owner_raw != 0 {
                let owner = HWND(owner_raw as *mut c_void);
                unsafe {
                    let _ = PostMessageW(owner, WM_POPUP_DISMISSED, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 独立鱼获弹出浮窗句柄（Drop 时自动销毁释放内存）
pub struct CatchPopup {
    hwnd: HWND,
}

impl CatchPopup {
    /// 在常驻渔夫小窗上方创建并展示鱼获卡片
    pub fn show(
        owner_hwnd: HWND,
        anchor_x: i32,
        anchor_y: i32,
        anchor_w: i32,
        scale: usize,
        capture_excluded: bool,
        item: &CatchItem,
    ) -> Option<Self> {
        // SAFETY: 按 Win32 分层窗口规范创建独立无焦点浮窗并提交图文位图。
        unsafe {
            let hmodule = GetModuleHandleW(None).ok()?;
            let hinstance: HINSTANCE = hmodule.into();
            if !ensure_popup_class_registered(hinstance) {
                tracing::warn!("注册 CatchPopup 窗口类失败");
                return None;
            }

            let win_w = (POPUP_LOGICAL_WIDTH * scale) as i32;
            let win_h = (POPUP_LOGICAL_HEIGHT * scale) as i32;
            let (pos_x, pos_y) = taskbar::popup_position_above_anchor(
                owner_hwnd, anchor_x, anchor_y, anchor_w, win_w, win_h,
            );

            let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex_style,
                w!("PayCastCatchPopupClass"),
                w!("带薪甩竿鱼获"),
                WS_POPUP,
                pos_x,
                pos_y,
                win_w,
                win_h,
                None,
                None,
                hinstance,
                None,
            )
            .ok()?;

            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner_hwnd.0 as isize);

            if capture_excluded {
                privacy::set_capture_excluded(hwnd, true);
            }

            present_catch_card(hwnd, pos_x, pos_y, scale, item);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            Some(Self { hwnd })
        }
    }

    pub fn set_capture_excluded(&self, excluded: bool) {
        privacy::set_capture_excluded(self.hwnd, excluded);
    }
}

impl Drop for CatchPopup {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            // SAFETY: CatchPopup 独占其 HWND 生命周期，Drop 时直接销毁释放资源。
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// 绘制像素卡片底图 + GDI 锐利中文文案，并修正 GDI 写入后的 Alpha 通道
fn present_catch_card(hwnd: HWND, pos_x: i32, pos_y: i32, scale: usize, item: &CatchItem) {
    let win_w = (POPUP_LOGICAL_WIDTH * scale) as i32;
    let win_h = (POPUP_LOGICAL_HEIGHT * scale) as i32;

    let mut card_renderer = CatchCardRenderer::new();
    let mut bgra_buf = Vec::with_capacity(win_w as usize * win_h as usize * 4);
    card_renderer.render_card_bg(item, scale, &mut bgra_buf);

    // SAFETY: 所有 GDI 对象均在函数内成对创建与释放，文本区域 Alpha 修正严格限定在缓冲边界内。
    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(screen_dc);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: win_w,
                biHeight: -win_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        if let Ok(hbitmap) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                std::ptr::copy_nonoverlapping(bgra_buf.as_ptr(), bits as *mut u8, bgra_buf.len());

                let old_bmp = SelectObject(mem_dc, hbitmap);
                let _ = SetBkMode(mem_dc, TRANSPARENT);

                let s = scale as i32;
                let title_font = CreateFontW(
                    -(9 * s),
                    0,
                    0,
                    0,
                    FONT_WEIGHT_BOLD,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET_VAL,
                    0,
                    0,
                    CLEARTYPE_QUALITY_VAL,
                    0,
                    w!("Microsoft YaHei UI"),
                );
                let badge_font = CreateFontW(
                    -(6 * s),
                    0,
                    0,
                    0,
                    FONT_WEIGHT_BOLD,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET_VAL,
                    0,
                    0,
                    CLEARTYPE_QUALITY_VAL,
                    0,
                    w!("Microsoft YaHei UI"),
                );
                let body_font = CreateFontW(
                    -(6 * s),
                    0,
                    0,
                    0,
                    FONT_WEIGHT_NORMAL,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET_VAL,
                    0,
                    0,
                    CLEARTYPE_QUALITY_VAL,
                    0,
                    w!("Microsoft YaHei UI"),
                );

                // 1. 顶部主标题：鱼获名称
                let old_font = SelectObject(mem_dc, title_font);
                let _ = SetTextColor(mem_dc, COLORREF(0x00F8FAFC));
                let mut title_rect = RECT {
                    left: 64 * s,
                    top: 8 * s,
                    right: (POPUP_LOGICAL_WIDTH as i32 - 8) * s,
                    bottom: 23 * s,
                };
                let mut title_u16: Vec<u16> = item.name.encode_utf16().collect();
                let _ = DrawTextW(
                    mem_dc,
                    &mut title_u16,
                    &mut title_rect,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );

                // 2. 稀有度胶囊标签（居中对齐在底图 64..90, 26..37 胶囊内）
                let _ = SelectObject(mem_dc, badge_font);
                let _ = SetTextColor(mem_dc, COLORREF(item.rarity.accent_colorref()));
                let mut badge_rect = RECT {
                    left: 67 * s,
                    top: 27 * s,
                    right: 89 * s,
                    bottom: 36 * s,
                };
                let mut badge_u16: Vec<u16> = item.rarity.label_zh().encode_utf16().collect();
                let _ = DrawTextW(
                    mem_dc,
                    &mut badge_u16,
                    &mut badge_rect,
                    DT_LEFT | DT_SINGLELINE | DT_NOPREFIX,
                );

                // 3. 克重信息（胶囊右侧）
                let _ = SelectObject(mem_dc, body_font);
                let _ = SetTextColor(mem_dc, COLORREF(0x00A8B3C8));
                let weight_str = format!("{} g", item.weight_g);
                let mut weight_rect = RECT {
                    left: 95 * s,
                    top: 27 * s,
                    right: (POPUP_LOGICAL_WIDTH as i32 - 8) * s,
                    bottom: 36 * s,
                };
                let mut weight_u16: Vec<u16> = weight_str.encode_utf16().collect();
                let _ = DrawTextW(
                    mem_dc,
                    &mut weight_u16,
                    &mut weight_rect,
                    DT_LEFT | DT_SINGLELINE | DT_NOPREFIX,
                );

                // 4. 职场荒诞图鉴文案（宽松留白、自动换行）
                let _ = SetTextColor(mem_dc, COLORREF(0x00CBD5E1));
                let mut desc_rect = RECT {
                    left: 64 * s,
                    top: 42 * s,
                    right: (POPUP_LOGICAL_WIDTH as i32 - 9) * s,
                    bottom: (POPUP_LOGICAL_HEIGHT as i32 - 6) * s,
                };
                let mut desc_u16: Vec<u16> = item.flavor_text.encode_utf16().collect();
                let _ = DrawTextW(
                    mem_dc,
                    &mut desc_u16,
                    &mut desc_rect,
                    DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
                );

                let _ = SelectObject(mem_dc, old_font);
                let _ = DeleteObject(title_font);
                let _ = DeleteObject(badge_font);
                let _ = DeleteObject(body_font);

                // 将文字渲染覆盖区域内的像素 Alpha 恢复为 255，保留外围 4px 透明圆角
                let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, bgra_buf.len());
                let pad = 4 * scale;
                let w_usize = win_w as usize;
                let h_usize = win_h as usize;
                for y in pad..h_usize.saturating_sub(pad) {
                    let row = y * w_usize * 4;
                    for x in (60 * scale)..w_usize.saturating_sub(pad) {
                        pixels[row + x * 4 + 3] = 255;
                    }
                }

                let pt_dst = POINT { x: pos_x, y: pos_y };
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

                let _ = UpdateLayeredWindow(
                    hwnd,
                    screen_dc,
                    Some(&pt_dst),
                    Some(&size),
                    mem_dc,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );

                let _ = SelectObject(mem_dc, old_bmp);
            }
            let _ = DeleteObject(hbitmap);
        }

        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}
