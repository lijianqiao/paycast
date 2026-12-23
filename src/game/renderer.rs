//! 零 Windows API 依赖的 120×90 逻辑像素画布与 Premultiplied BGRA 渲染器。
//!
//! 输出格式直接兼容 Windows `UpdateLayeredWindow` 所需的 32 位预乘 Alpha BGRA 位图，
//! 透明像素（alpha == 0）自动触发 Windows 原生像素级鼠标穿透。

/// 逻辑画布宽度（像素）
pub const LOGICAL_WIDTH: usize = 120;
/// 逻辑画布高度（像素）
pub const LOGICAL_HEIGHT: usize = 90;

/// RGBA8 颜色（非预乘）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// M1 验证用占位渲染器：在画布底部绘制像素小渔夫、鱼竿与轻微上下浮动的浮漂，
/// 其余大面积区域保持完全透明（alpha == 0），用于验证任务栏贴边与原生像素级穿透。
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

    /// 渲染第 `frame` 帧并写入目标 Premultiplied BGRA 缓冲区
    pub fn render_frame(&mut self, frame: u64, scale: usize, out: &mut Vec<u8>) {
        self.canvas.clear();

        let outline = Rgba::new(26, 28, 44, 255);
        let hat = Rgba::new(239, 125, 87, 255);
        let hat_brim = Rgba::new(255, 205, 117, 255);
        let skin = Rgba::new(255, 214, 176, 255);
        let coat = Rgba::new(59, 93, 201, 255);
        let boots = Rgba::new(65, 166, 246, 255);
        let rod = Rgba::new(167, 102, 54, 255);
        let line = Rgba::new(224, 240, 255, 200);
        let bobber_red = Rgba::new(230, 72, 46, 255);
        let bobber_white = Rgba::new(244, 244, 244, 255);
        let water = Rgba::new(115, 239, 247, 180);
        let basket = Rgba::new(177, 116, 65, 255);

        // 地面位置：紧贴画布最底边 y = 89（即任务栏顶边）
        // 1. 渔夫小凳子 / 腿部
        self.canvas.fill_rect(26, 84, 12, 6, outline);
        self.canvas.fill_rect(27, 85, 10, 4, boots);

        // 2. 身体（蓝色工装）
        self.canvas.fill_rect(24, 72, 13, 13, outline);
        self.canvas.fill_rect(25, 73, 11, 11, coat);

        // 3. 头部与草帽
        self.canvas.fill_rect(26, 62, 10, 10, outline);
        self.canvas.fill_rect(27, 63, 8, 8, skin);
        self.canvas.set_pixel(32, 66, outline); // 眼睛
        self.canvas.fill_rect(23, 60, 16, 3, outline);
        self.canvas.fill_rect(24, 61, 14, 1, hat_brim);
        self.canvas.fill_rect(26, 56, 10, 5, outline);
        self.canvas.fill_rect(27, 57, 8, 3, hat);

        // 4. 身后的像素鱼篓
        self.canvas.fill_rect(12, 79, 10, 11, outline);
        self.canvas.fill_rect(13, 80, 8, 9, basket);
        self.canvas.fill_rect(14, 83, 6, 1, outline);
        self.canvas.fill_rect(14, 86, 6, 1, outline);

        // 5. 鱼竿（从手部斜向右上方伸出）
        self.canvas.draw_line(35, 76, 84, 52, rod);
        self.canvas.draw_line(35, 77, 84, 53, outline);

        // 6. 浮漂（缓慢上下起伏）与水波纹
        let bob_offset = match frame % 8 {
            0 | 1 => 0,
            2 | 3 => 1,
            4 | 5 => 0,
            _ => -1,
        };
        let bob_y = 85 + bob_offset;
        self.canvas.draw_line(84, 53, 94, bob_y - 2, line);

        // 浮漂主体
        self.canvas.fill_rect(92, bob_y - 2, 5, 5, outline);
        self.canvas.fill_rect(93, bob_y - 1, 3, 2, bobber_red);
        self.canvas.fill_rect(93, bob_y + 1, 3, 1, bobber_white);

        // 底部微弱水波纹
        let ripple_expand = (frame % 6) as i32;
        self.canvas
            .fill_rect(88 - ripple_expand / 2, 88, 13 + ripple_expand, 1, water);

        self.canvas.upscale_to_premultiplied_bgra(scale, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplied_bgra_preserves_transparent_and_opaque() {
        assert_eq!(Rgba::TRANSPARENT.to_premultiplied_bgra(), [0, 0, 0, 0]);
        assert_eq!(
            Rgba::new(255, 128, 64, 255).to_premultiplied_bgra(),
            [64, 128, 255, 255]
        );
        // 半透明白色 (a = 128) 预乘后应约等于 128
        let half = Rgba::new(255, 255, 255, 128).to_premultiplied_bgra();
        assert_eq!(half, [128, 128, 128, 128]);
    }

    #[test]
    fn overlay_renderer_produces_expected_buffer_size_and_transparency() {
        let mut renderer = OverlayRenderer::new();
        let mut buf = Vec::new();
        renderer.render_frame(0, 2, &mut buf);

        let expected_len = (LOGICAL_WIDTH * 2) * (LOGICAL_HEIGHT * 2) * 4;
        assert_eq!(buf.len(), expected_len);
        // 左上角 (0, 0) 必须完全透明以保证鼠标穿透
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
    }
}
