//! 零 Windows API 依赖的 120×90 逻辑像素画布与 Premultiplied BGRA 渲染器。
//!
//! - `OverlayRenderer`: 渲染常驻透明小窗（小渔夫、鱼竿、浮漂、咬钩感叹号、3 秒张力条）。
//! - `CatchCardRenderer`: 渲染独立 `CatchPopup` 浮窗的像素风卡片底图与 16×16 鱼获图标。

use serde::{Deserialize, Serialize};

use crate::game::sprites::{CatchItem, draw_sprite_16x16};
use crate::game::state::{FishingGame, FishingPhase};

/// 常驻钓鱼画布逻辑宽度
pub const LOGICAL_WIDTH: usize = 120;
/// 常驻钓鱼画布逻辑高度
pub const LOGICAL_HEIGHT: usize = 90;

/// 鱼获弹出卡片逻辑宽度
pub const POPUP_LOGICAL_WIDTH: usize = 156;
/// 鱼获弹出卡片逻辑高度
pub const POPUP_LOGICAL_HEIGHT: usize = 74;

/// RGBA8 颜色（非预乘）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// 转换为 Windows `UpdateLayeredWindow` 要求的 Premultiplied BGRA 4 字节序列
    #[inline]
    pub const fn to_premultiplied_bgra(self) -> [u8; 4] {
        let a = self.a as u16;
        let b = ((self.b as u16 * a + 127) / 255) as u8;
        let g = ((self.g as u16 * a + 127) / 255) as u8;
        let r = ((self.r as u16 * a + 127) / 255) as u8;
        [b, g, r, self.a]
    }
}

/// 逻辑像素画布
pub struct PixelCanvas {
    width: usize,
    height: usize,
    pixels: Vec<Rgba>,
}

impl PixelCanvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![Rgba::TRANSPARENT; width * height],
        }
    }

    pub fn clear(&mut self) {
        self.pixels.fill(Rgba::TRANSPARENT);
    }

    #[inline]
    pub fn set_pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if x >= 0 && y >= 0 {
            let (ux, uy) = (x as usize, y as usize);
            if ux < self.width && uy < self.height {
                self.pixels[uy * self.width + ux] = color;
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgba) {
        for dy in 0..h {
            for dx in 0..w {
                self.set_pixel(x + dx, y + dy, color);
            }
        }
    }

    /// 绘制空心矩形描边
    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgba) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.fill_rect(x, y, w, 1, color);
        self.fill_rect(x, y + h - 1, w, 1, color);
        self.fill_rect(x, y, 1, h, color);
        self.fill_rect(x + w - 1, y, 1, h, color);
    }

    /// 绘制直线（Bresenham 算法，用于鱼竿和鱼线）
    pub fn draw_line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, color: Rgba) {
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;

        loop {
            self.set_pixel(x0, y0, color);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// 按整数倍最近邻放大，并输出为顶向下（top-down）的 Premultiplied BGRA 缓冲区
    pub fn upscale_to_premultiplied_bgra(&self, scale: usize, out: &mut Vec<u8>) {
        let scale = scale.max(1);
        let dst_w = self.width * scale;
        let dst_h = self.height * scale;
        out.resize(dst_w * dst_h * 4, 0);

        for sy in 0..self.height {
            let row_offset = sy * self.width;
            for sx in 0..self.width {
                let bgra = self.pixels[row_offset + sx].to_premultiplied_bgra();
                for oy in 0..scale {
                    let dy = sy * scale + oy;
                    let dst_row = dy * dst_w * 4;
                    for ox in 0..scale {
                        let dx = sx * scale + ox;
                        let idx = dst_row + dx * 4;
                        out[idx..idx + 4].copy_from_slice(&bgra);
                    }
                }
            }
        }
    }
}

/// 常驻小窗像素渲染器（驱动全状态动画与张力条）
pub struct OverlayRenderer {
    canvas: PixelCanvas,
}

impl Default for OverlayRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayRenderer {
    pub fn new() -> Self {
        Self {
            canvas: PixelCanvas::new(LOGICAL_WIDTH, LOGICAL_HEIGHT),
        }
    }

    /// 根据当前钓鱼状态渲染一帧并写入目标 Premultiplied BGRA 缓冲区
    pub fn render_game(&mut self, game: &FishingGame, frame: u64, scale: usize, out: &mut Vec<u8>) {
        self.canvas.clear();

        let outline = Rgba::new(26, 28, 44, 255);
        let hat = Rgba::new(239, 125, 87, 255);
        let hat_brim = Rgba::new(255, 205, 117, 255);
        let skin = Rgba::new(255, 214, 176, 255);
        let coat = Rgba::new(59, 93, 201, 255);
        let boots = Rgba::new(65, 166, 246, 255);
        let rod = Rgba::new(167, 102, 54, 255);
        let line = Rgba::new(224, 240, 255, 210);
        let bobber_red = Rgba::new(230, 72, 46, 255);
        let bobber_white = Rgba::new(244, 244, 244, 255);
        let water = Rgba::new(115, 239, 247, 195);
        let splash = Rgba::new(240, 250, 255, 235);
        let basket = Rgba::new(177, 116, 65, 255);

        // 拉扯态渔夫后仰发力偏移
        let (lean_x, rod_tip_x, rod_tip_y) = match game.phase() {
            FishingPhase::Reeling { holding, .. } => {
                if *holding {
                    (-3, 76, 46)
                } else {
                    (-1, 80, 49)
                }
            }
            FishingPhase::Biting { .. } => (0, 82, 50),
            FishingPhase::Caught { .. } => (-1, 70, 42),
            _ => (0, 84, 52),
        };

        // 1. 渔夫小凳子 / 腿部（紧贴底边 y = 89）
        self.canvas.fill_rect(26, 84, 12, 6, outline);
        self.canvas.fill_rect(27, 85, 10, 4, boots);

        // 2. 身体（蓝色工装）
        self.canvas.fill_rect(24 + lean_x, 72, 13, 13, outline);
        self.canvas.fill_rect(25 + lean_x, 73, 11, 11, coat);

        // 3. 头部与草帽
        self.canvas.fill_rect(26 + lean_x, 62, 10, 10, outline);
        self.canvas.fill_rect(27 + lean_x, 63, 8, 8, skin);
        self.canvas.set_pixel(32 + lean_x, 66, outline);
        self.canvas.fill_rect(23 + lean_x, 60, 16, 3, outline);
        self.canvas.fill_rect(24 + lean_x, 61, 14, 1, hat_brim);
        self.canvas.fill_rect(26 + lean_x, 56, 10, 5, outline);
        self.canvas.fill_rect(27 + lean_x, 57, 8, 3, hat);

        // 4. 身后的像素鱼篓
        self.canvas.fill_rect(12, 79, 10, 11, outline);
        self.canvas.fill_rect(13, 80, 8, 9, basket);
        self.canvas.fill_rect(14, 83, 6, 1, outline);
        self.canvas.fill_rect(14, 86, 6, 1, outline);

        // 5. 鱼竿
        self.canvas
            .draw_line(35 + lean_x, 76, rod_tip_x, rod_tip_y, rod);
        self.canvas
            .draw_line(35 + lean_x, 77, rod_tip_x, rod_tip_y + 1, outline);

        // 6. 按状态绘制浮漂、水花、感叹号或张力条
        match game.phase() {
            FishingPhase::Idle { .. } => {
                let bob_offset = match frame % 8 {
                    0 | 1 => 0,
                    2 | 3 => 1,
                    4 | 5 => 0,
                    _ => -1,
                };
                let bob_y = 85 + bob_offset;
                self.canvas
                    .draw_line(rod_tip_x, rod_tip_y + 1, 94, bob_y - 2, line);
                self.canvas.fill_rect(92, bob_y - 2, 5, 5, outline);
                self.canvas.fill_rect(93, bob_y - 1, 3, 2, bobber_red);
                self.canvas.fill_rect(93, bob_y + 1, 3, 1, bobber_white);

                let ripple = (frame % 6) as i32;
                self.canvas
                    .fill_rect(88 - ripple / 2, 88, 13 + ripple, 1, water);
            }
            FishingPhase::Biting { .. } => {
                // 浮漂剧烈沉浮 + 水花
                let shake = if frame.is_multiple_of(2) { 2 } else { -1 };
                let bob_y = 86 + shake;
                self.canvas
                    .draw_line(rod_tip_x, rod_tip_y + 1, 94, bob_y - 1, line);
                self.canvas.fill_rect(92, bob_y - 1, 5, 4, outline);
                self.canvas.fill_rect(93, bob_y, 3, 2, bobber_red);

                // 四溅水花
                self.canvas
                    .fill_rect(86, 86 - (frame % 3) as i32, 3, 2, splash);
                self.canvas
                    .fill_rect(99, 85 - ((frame + 1) % 3) as i32, 3, 2, splash);
                self.canvas.fill_rect(84, 88, 20, 1, water);

                // 头顶闪烁像素感叹号 `!`
                let alert_y = 38 - (frame % 2) as i32;
                let alert_bg = Rgba::new(255, 205, 117, 255);
                let alert_fg = Rgba::new(230, 72, 46, 255);
                self.canvas.fill_rect(26, alert_y, 11, 14, outline);
                self.canvas.fill_rect(27, alert_y + 1, 9, 12, alert_bg);
                self.canvas.fill_rect(30, alert_y + 3, 3, 5, alert_fg);
                self.canvas.fill_rect(30, alert_y + 10, 3, 2, alert_fg);
            }
            FishingPhase::Reeling {
                tension,
                sweet_min,
                sweet_max,
                progress,
                ..
            } => {
                // 紧绷的鱼线与激荡水花
                let struggle_x = 94 + ((frame % 5) as i32 - 2);
                self.canvas
                    .draw_line(rod_tip_x, rod_tip_y + 1, struggle_x, 86, line);
                self.canvas.fill_rect(struggle_x - 7, 87, 15, 2, water);
                self.canvas
                    .fill_rect(struggle_x - 4, 83 - (frame % 3) as i32, 3, 3, splash);
                self.canvas
                    .fill_rect(struggle_x + 3, 84 - ((frame + 1) % 3) as i32, 3, 2, splash);

                // 绘制像素张力条（位于画布上方 y = 18..34，绝不遮挡渔夫）
                self.draw_tension_bar(*tension, *sweet_min, *sweet_max, *progress);
            }
            FishingPhase::Caught { item, .. } => {
                // 渔夫举起微缩闪光特效（完整卡片由独立 CatchPopup 展示）
                let star_color = item.rarity.accent_rgba();
                let dy = (frame % 2) as i32;
                self.canvas.fill_rect(42, 54 - dy, 3, 1, star_color);
                self.canvas.fill_rect(43, 53 - dy, 1, 3, star_color);
                self.canvas.fill_rect(50, 48 + dy, 3, 1, star_color);
                self.canvas.fill_rect(51, 47 + dy, 1, 3, star_color);
            }
            FishingPhase::Escaped { .. } => {
                // 水面散开涟漪 + 头顶灰色 `...`
                let ripple = (frame % 8) as i32;
                self.canvas
                    .fill_rect(86 - ripple, 88, 16 + ripple * 2, 1, water);

                let bubble_bg = Rgba::new(40, 44, 62, 235);
                let dot = Rgba::new(190, 200, 216, 255);
                self.canvas.fill_rect(22, 42, 19, 9, outline);
                self.canvas.fill_rect(23, 43, 17, 7, bubble_bg);
                self.canvas.fill_rect(26, 46, 2, 2, dot);
                self.canvas.fill_rect(31, 46, 2, 2, dot);
                self.canvas.fill_rect(36, 46, 2, 2, dot);
            }
        }

        self.canvas.upscale_to_premultiplied_bgra(scale, out);
    }

    fn draw_tension_bar(&mut self, tension: f32, sweet_min: f32, sweet_max: f32, progress: f32) {
        let outline = Rgba::new(26, 28, 44, 255);
        let track_bg = Rgba::new(38, 43, 68, 240);
        let sweet_color = Rgba::new(56, 183, 100, 255);
        let danger_color = Rgba::new(230, 72, 46, 255);
        let pointer_color = Rgba::new(255, 255, 255, 255);
        let prog_bg = Rgba::new(26, 28, 44, 230);
        let prog_fill = Rgba::new(115, 239, 247, 255);

        let bar_x = 18;
        let bar_y = 20;
        let bar_w = 84;
        let bar_h = 8;

        // 外框与轨道
        self.canvas
            .fill_rect(bar_x - 1, bar_y - 1, bar_w + 2, bar_h + 2, outline);
        self.canvas.fill_rect(bar_x, bar_y, bar_w, bar_h, track_bg);

        // 左右两端危险区提示
        self.canvas.fill_rect(bar_x, bar_y, 4, bar_h, danger_color);
        self.canvas
            .fill_rect(bar_x + bar_w - 4, bar_y, 4, bar_h, danger_color);

        // 绿色安全区
        let sx0 = bar_x + (sweet_min.clamp(0.0, 1.0) * bar_w as f32) as i32;
        let sx1 = bar_x + (sweet_max.clamp(0.0, 1.0) * bar_w as f32) as i32;
        self.canvas
            .fill_rect(sx0, bar_y, (sx1 - sx0).max(2), bar_h, sweet_color);

        // 当前张力指针（3px 宽白色亮条）
        let px = bar_x + (tension.clamp(0.0, 1.0) * (bar_w - 3) as f32) as i32;
        self.canvas
            .fill_rect(px - 1, bar_y - 2, 5, bar_h + 4, outline);
        self.canvas
            .fill_rect(px, bar_y - 1, 3, bar_h + 2, pointer_color);

        // 底部收杆进度条
        let py = bar_y + bar_h + 4;
        self.canvas
            .fill_rect(bar_x - 1, py - 1, bar_w + 2, 5, prog_bg);
        let fill_w = (progress.clamp(0.0, 1.0) * bar_w as f32) as i32;
        if fill_w > 0 {
            self.canvas.fill_rect(bar_x, py, fill_w, 3, prog_fill);
        }
    }
}

/// 独立 `CatchPopup` 浮窗的像素风卡片底图渲染器
pub struct CatchCardRenderer {
    canvas: PixelCanvas,
}

impl Default for CatchCardRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl CatchCardRenderer {
    pub fn new() -> Self {
        Self {
            canvas: PixelCanvas::new(POPUP_LOGICAL_WIDTH, POPUP_LOGICAL_HEIGHT),
        }
    }

    /// 渲染带 1px 透明圆角、稀有度彩色描边与左侧 32×32 像素海货的卡片底图
    pub fn render_card_bg(&mut self, item: &CatchItem, scale: usize, out: &mut Vec<u8>) {
        self.canvas.clear();

        let w = POPUP_LOGICAL_WIDTH as i32;
        let h = POPUP_LOGICAL_HEIGHT as i32;
        let bg = Rgba::new(24, 26, 40, 255);
        let inner_panel = Rgba::new(34, 38, 58, 255);
        let outline = Rgba::new(14, 15, 24, 255);
        let accent = item.rarity.accent_rgba();

        // 主体深色背景（四角落留 1 逻辑像素透明形成像素圆角）
        self.canvas.fill_rect(1, 0, w - 2, h, outline);
        self.canvas.fill_rect(0, 1, w, h - 2, outline);
        self.canvas.fill_rect(2, 1, w - 4, h - 2, accent);
        self.canvas.fill_rect(1, 2, w - 2, h - 4, accent);
        self.canvas.fill_rect(2, 2, w - 4, h - 4, bg);

        // 左侧海货展示框（逻辑 38×38）
        self.canvas.fill_rect(7, 18, 38, 38, inner_panel);
        self.canvas.stroke_rect(7, 18, 38, 38, accent);

        // 绘制 2x 逻辑像素放大的 16×16 鱼获（占 32×32）
        draw_sprite_16x16(&mut self.canvas, 10, 21, 2, item);

        // 顶部细装饰条
        self.canvas.fill_rect(52, 22, w - 60, 1, inner_panel);

        self.canvas.upscale_to_premultiplied_bgra(scale, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::sprites::mock_catch;

    #[test]
    fn premultiplied_bgra_preserves_transparent_and_opaque() {
        assert_eq!(Rgba::TRANSPARENT.to_premultiplied_bgra(), [0, 0, 0, 0]);
        assert_eq!(
            Rgba::new(255, 128, 64, 255).to_premultiplied_bgra(),
            [64, 128, 255, 255]
        );
        let half = Rgba::new(255, 255, 255, 128).to_premultiplied_bgra();
        assert_eq!(half, [128, 128, 128, 128]);
    }

    #[test]
    fn overlay_renderer_produces_expected_buffer_size_and_transparency() {
        let game = FishingGame::new(1);
        let mut renderer = OverlayRenderer::new();
        let mut buf = Vec::new();
        renderer.render_game(&game, 0, 2, &mut buf);

        let expected_len = (LOGICAL_WIDTH * 2) * (LOGICAL_HEIGHT * 2) * 4;
        assert_eq!(buf.len(), expected_len);
        // 左上角 (0, 0) 必须完全透明以保证原生像素级鼠标穿透
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn catch_card_renderer_has_rounded_transparent_corners() {
        let item = mock_catch(2);
        let mut renderer = CatchCardRenderer::new();
        let mut buf = Vec::new();
        renderer.render_card_bg(&item, 2, &mut buf);

        let expected_len = (POPUP_LOGICAL_WIDTH * 2) * (POPUP_LOGICAL_HEIGHT * 2) * 4;
        assert_eq!(buf.len(), expected_len);
        // 四角 (0, 0) 为透明像素圆角
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
    }
}
