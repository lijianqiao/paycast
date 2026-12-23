//! 零 Windows API 依赖的像素艺术渲染器（Premultiplied BGRA 输出）。
//!
//! - `OverlayRenderer`: 120×90 精致像素风小渔夫、自然弯曲竹竿、水光涟漪与胶囊张力条。
//! - `CatchCardRenderer`: 184×80 现代极简暗色玻璃风鱼获浮窗底图（柔和渐变、顶边高光、左侧稀有度色条与像素展示框）。

use serde::{Deserialize, Serialize};

use crate::game::sprites::{CatchItem, draw_sprite_16x16};
use crate::game::state::{FishingGame, FishingPhase};

/// 常驻钓鱼画布逻辑宽度
pub const LOGICAL_WIDTH: usize = 120;
/// 常驻钓鱼画布逻辑高度
pub const LOGICAL_HEIGHT: usize = 90;

/// 独立鱼获弹出卡片逻辑宽度
pub const POPUP_LOGICAL_WIDTH: usize = 184;
/// 独立鱼获弹出卡片逻辑高度
pub const POPUP_LOGICAL_HEIGHT: usize = 80;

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

    /// 线性插值两种颜色（用于细腻渐变）
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
        Self::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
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

    /// 绘制圆角矩形（半径 r 逻辑像素）
    pub fn fill_rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, color: Rgba) {
        let r = r.min(w / 2).min(h / 2).max(0);
        for dy in 0..h {
            for dx in 0..w {
                if inside_rounded_rect(dx, dy, w, h, r) {
                    self.set_pixel(x + dx, y + dy, color);
                }
            }
        }
    }

    /// 绘制直线（Bresenham 算法）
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

    /// 绘制二次贝塞尔曲线（用于自然弯曲的竹制鱼竿与柔和鱼线）
    pub fn draw_quad_bezier(
        &mut self,
        p0: (f32, f32),
        p1: (f32, f32),
        p2: (f32, f32),
        steps: usize,
        color: Rgba,
    ) {
        let steps = steps.max(4);
        let mut prev = (p0.0.round() as i32, p0.1.round() as i32);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let inv = 1.0 - t;
            let x = inv * inv * p0.0 + 2.0 * inv * t * p1.0 + t * t * p2.0;
            let y = inv * inv * p0.1 + 2.0 * inv * t * p1.1 + t * t * p2.1;
            let cur = (x.round() as i32, y.round() as i32);
            self.draw_line(prev.0, prev.1, cur.0, cur.1, color);
            prev = cur;
        }
    }

    /// 按字符精灵图绘制带调色板的精致像素角色
    pub fn draw_sprite_rows(&mut self, origin_x: i32, origin_y: i32, rows: &[&str], pal: &[Rgba]) {
        for (ry, row) in rows.iter().enumerate() {
            for (rx, ch) in row.chars().enumerate() {
                if let Some(idx) = ch.to_digit(16)
                    && idx > 0
                    && let Some(&c) = pal.get(idx as usize)
                {
                    self.set_pixel(origin_x + rx as i32, origin_y + ry as i32, c);
                }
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

fn inside_rounded_rect(dx: i32, dy: i32, w: i32, h: i32, r: i32) -> bool {
    if r <= 0 {
        return true;
    }
    let cx = if dx < r {
        r - dx
    } else if dx >= w - r {
        dx - (w - r - 1)
    } else {
        0
    };
    let cy = if dy < r {
        r - dy
    } else if dy >= h - r {
        dy - (h - r - 1)
    } else {
        0
    };
    cx * cx + cy * cy <= r * r
}

/// 精致 22×26 像素渔夫精灵图（草帽+红丝带+温柔侧脸+牛仔背带工装+坐木箱垂钓）
/// 调色板索引:
/// 0: 透明, 1: 深蓝黑描边, 2: 草帽亮金, 3: 草帽暖棕, 4: 红丝带,
/// 5: 肤色, 6: 腮红/阴影, 7: 浅米衬衫, 8: 靛蓝背带裤, 9: 深蓝裤影,
/// A: 木箱浅棕, B: 木箱深棕, C: 小靴子
const FISHERMAN_SPRITE: [&str; 26] = [
    "0000000111111100000000",
    "0000011222223311000000",
    "0000122222233333100000",
    "0000144444444444100000",
    "0111122222222333111100",
    "1222222222222233333310",
    "0111111111111111111100",
    "0000165555555510000000",
    "0000165555515510000000",
    "0000165555555610000000",
    "0000016555555100000000",
    "0000001111111000000000",
    "0000017787778100000000",
    "0000177787778710000000",
    "0000177888888751000000",
    "0000177888888551000000",
    "0000199888888810000000",
    "0000199888888881000000",
    "0001199988888888100000",
    "001AA11199999118810000",
    "001ABAA111111101810000",
    "001AABAA1BB10001C10000",
    "001ABAAA1AB10001CC1000",
    "001AABAA1BA10000110000",
    "001BBBBB1BB10000000000",
    "0001111111100000000000",
];

/// 身后精致 12×13 像素编织竹鱼篓（带高光与小鱼尾探头）
const BASKET_SPRITE: [&str; 13] = [
    "000111111000",
    "001322223100",
    "011111111110",
    "012323232310",
    "123232323231",
    "132323232321",
    "123232323231",
    "132323232321",
    "123232323231",
    "013232323310",
    "012323232310",
    "001333333100",
    "000111111000",
];

/// 常驻小窗像素渲染器（驱动全状态动画与精致胶囊张力条）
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

        let fisherman_pal = [
            Rgba::TRANSPARENT,
            Rgba::new(24, 26, 40, 255),    // 1: 柔和深蓝黑描边
            Rgba::new(248, 212, 128, 255), // 2: 草帽亮金
            Rgba::new(214, 156, 78, 255),  // 3: 草帽暖棕阴影
            Rgba::new(232, 92, 82, 255),   // 4: 红丝带
            Rgba::new(255, 220, 190, 255), // 5: 温暖肤色
            Rgba::new(238, 174, 146, 255), // 6: 腮红/脸颊影
            Rgba::new(244, 240, 230, 255), // 7: 米白衬衫
            Rgba::new(72, 118, 214, 255),  // 8: 靛蓝牛仔背带裤
            Rgba::new(48, 80, 158, 255),   // 9: 裤身暗部
            Rgba::new(196, 140, 84, 255),  // A: 木箱浅棕
            Rgba::new(146, 94, 52, 255),   // B: 木箱深棕
            Rgba::new(66, 74, 102, 255),   // C: 小靴子
        ];

        let basket_pal = [
            Rgba::TRANSPARENT,
            Rgba::new(24, 26, 40, 255),
            Rgba::new(216, 166, 102, 255),
            Rgba::new(166, 114, 62, 255),
        ];

        let rod_light = Rgba::new(212, 164, 98, 255);
        let rod_dark = Rgba::new(124, 82, 42, 255);
        let line_color = Rgba::new(226, 244, 255, 190);
        let bobber_red = Rgba::new(238, 86, 72, 255);
        let bobber_white = Rgba::new(248, 250, 255, 255);
        let outline = Rgba::new(24, 26, 40, 255);
        let water_bright = Rgba::new(136, 240, 248, 210);
        let water_soft = Rgba::new(82, 188, 232, 145);
        let splash = Rgba::new(242, 252, 255, 235);

        // 底部轻柔接触阴影（让小人稳稳“坐”在任务栏上）
        let shadow = Rgba::new(12, 14, 24, 120);
        self.canvas.fill_rect(10, 89, 34, 1, shadow);

        // 1. 身后的编织像素鱼篓（点击打开图鉴热区 x=10..22）
        self.canvas
            .draw_sprite_rows(10, 77, &BASKET_SPRITE, &basket_pal);
        // 鱼篓里若已有收获，画一条可爱的小蓝鱼尾探出来
        if game.total_catches() > 0 {
            let tail_bob = if frame.is_multiple_of(6) { 0 } else { 1 };
            self.canvas
                .fill_rect(14, 75 + tail_bob, 4, 2, Rgba::new(92, 225, 230, 255));
            self.canvas.set_pixel(15, 74 + tail_bob, outline);
        }

        // 2. 渔夫主体（拉扯态轻微后仰发力）
        let (lean_x, rod_ctrl, rod_tip) = match game.phase() {
            FishingPhase::Reeling { holding, .. } => {
                if *holding {
                    (-2, (62.0, 42.0), (78.0, 50.0))
                } else {
                    (-1, (64.0, 46.0), (82.0, 50.0))
                }
            }
            FishingPhase::Biting { .. } => (0, (64.0, 48.0), (84.0, 52.0)),
            FishingPhase::Caught { .. } => (-1, (56.0, 40.0), (72.0, 42.0)),
            _ => (0, (64.0, 52.0), (86.0, 50.0)),
        };

        self.canvas
            .draw_sprite_rows(22 + lean_x, 64, &FISHERMAN_SPRITE, &fisherman_pal);

        // 3. 自然弯曲的竹制鱼竿（双色高光 + 暗边）
        let hand = ((37 + lean_x) as f32, 78.0);
        self.canvas.draw_quad_bezier(
            (hand.0, hand.1 + 1.0),
            (rod_ctrl.0, rod_ctrl.1 + 1.0),
            (rod_tip.0, rod_tip.1 + 1.0),
            18,
            rod_dark,
        );
        self.canvas
            .draw_quad_bezier(hand, rod_ctrl, rod_tip, 18, rod_light);

        let tip_x = rod_tip.0.round() as i32;
        let tip_y = rod_tip.1.round() as i32;

        // 4. 按状态绘制柔和垂线、浮漂、水花气泡与胶囊张力条
        match game.phase() {
            FishingPhase::Idle { .. } => {
                let bob_offset = match frame % 8 {
                    0 | 1 => 0,
                    2 | 3 => 1,
                    4 | 5 => 0,
                    _ => -1,
                };
                let bob_y = 85 + bob_offset;
                self.canvas.draw_quad_bezier(
                    (tip_x as f32, (tip_y + 1) as f32),
                    ((tip_x + 4) as f32, 72.0),
                    (96.0, (bob_y - 2) as f32),
                    12,
                    line_color,
                );

                // 精致红白浮漂
                self.canvas.fill_rect(94, bob_y - 2, 5, 5, outline);
                self.canvas.fill_rect(95, bob_y - 1, 3, 2, bobber_red);
                self.canvas.fill_rect(95, bob_y + 1, 3, 1, bobber_white);
                self.canvas.set_pixel(96, bob_y - 3, bobber_white);

                // 两层柔和动态水波纹
                let ripple = (frame % 6) as i32;
                self.canvas
                    .fill_rect(91 - ripple / 2, 88, 11 + ripple, 1, water_bright);
                self.canvas
                    .fill_rect(88 - ripple / 2, 89, 17 + ripple, 1, water_soft);
            }
            FishingPhase::Biting { .. } => {
                let shake = if frame.is_multiple_of(2) { 2 } else { -1 };
                let bob_y = 86 + shake;
                self.canvas
                    .draw_line(tip_x, tip_y + 1, 96, bob_y - 1, line_color);
                self.canvas.fill_rect(94, bob_y - 1, 5, 4, outline);
                self.canvas.fill_rect(95, bob_y, 3, 2, bobber_red);

                // 跃动水花
                self.canvas
                    .fill_rect(88, 85 - (frame % 3) as i32, 3, 2, splash);
                self.canvas
                    .fill_rect(101, 84 - ((frame + 1) % 3) as i32, 3, 2, splash);
                self.canvas.fill_rect(86, 88, 20, 1, water_bright);
                self.canvas.fill_rect(84, 89, 24, 1, water_soft);

                // 精致圆角像素提示气泡 `!`
                let ay = 41 - (frame % 2) as i32;
                self.canvas.fill_rounded_rect(26, ay, 13, 14, 3, outline);
                self.canvas
                    .fill_rounded_rect(27, ay + 1, 11, 12, 2, Rgba::new(255, 214, 110, 255));
                // 底部小尾巴
                self.canvas.fill_rect(31, ay + 14, 3, 2, outline);
                self.canvas
                    .set_pixel(32, ay + 14, Rgba::new(255, 214, 110, 255));
                // 红色感叹号
                self.canvas.fill_rect(31, ay + 3, 3, 5, bobber_red);
                self.canvas.fill_rect(31, ay + 9, 3, 2, bobber_red);
            }
            FishingPhase::Reeling {
                tension,
                sweet_min,
                sweet_max,
                progress,
                ..
            } => {
                let struggle_x = 96 + ((frame % 5) as i32 - 2);
                self.canvas
                    .draw_line(tip_x, tip_y + 1, struggle_x, 86, line_color);
                self.canvas
                    .fill_rect(struggle_x - 8, 88, 17, 1, water_bright);
                self.canvas
                    .fill_rect(struggle_x - 10, 89, 21, 1, water_soft);
                self.canvas
                    .fill_rect(struggle_x - 5, 83 - (frame % 3) as i32, 3, 3, splash);
                self.canvas
                    .fill_rect(struggle_x + 4, 84 - ((frame + 1) % 3) as i32, 3, 2, splash);

                self.draw_tension_bar(*tension, *sweet_min, *sweet_max, *progress);
            }
            FishingPhase::Caught { item, .. } => {
                // 柔和星光闪耀粒子
                let star = item.rarity.accent_rgba();
                let dy = (frame % 2) as i32;
                self.canvas.fill_rect(44, 54 - dy, 5, 1, star);
                self.canvas.fill_rect(46, 52 - dy, 1, 5, star);
                self.canvas.fill_rect(54, 48 + dy, 3, 1, bobber_white);
                self.canvas.fill_rect(55, 47 + dy, 1, 3, bobber_white);
                self.canvas.fill_rect(88, 88, 16, 1, water_soft);
            }
            FishingPhase::Escaped { .. } => {
                let ripple = (frame % 8) as i32;
                self.canvas
                    .fill_rect(88 - ripple, 88, 16 + ripple * 2, 1, water_soft);

                // 极简灰色气泡 `...`
                self.canvas.fill_rounded_rect(22, 46, 21, 10, 3, outline);
                self.canvas
                    .fill_rounded_rect(23, 47, 19, 8, 2, Rgba::new(36, 41, 58, 240));
                let dot = Rgba::new(190, 202, 224, 255);
                self.canvas.fill_rect(27, 50, 2, 2, dot);
                self.canvas.fill_rect(32, 50, 2, 2, dot);
                self.canvas.fill_rect(37, 50, 2, 2, dot);
            }
        }

        self.canvas.upscale_to_premultiplied_bgra(scale, out);
    }

    fn draw_tension_bar(&mut self, tension: f32, sweet_min: f32, sweet_max: f32, progress: f32) {
        let panel_border = Rgba::new(48, 56, 84, 235);
        let panel_bg = Rgba::new(20, 23, 36, 235);
        let track_bg = Rgba::new(34, 40, 62, 255);
        let sweet_color = Rgba::new(62, 206, 134, 255);
        let sweet_hi = Rgba::new(132, 242, 184, 255);
        let danger_color = Rgba::new(236, 86, 78, 230);
        let pointer_bg = Rgba::new(24, 26, 40, 255);
        let pointer_fg = Rgba::new(255, 255, 255, 255);
        let prog_fill = Rgba::new(92, 225, 230, 255);

        // 紧凑玻璃胶囊底板
        self.canvas
            .fill_rounded_rect(14, 16, 92, 20, 4, panel_border);
        self.canvas.fill_rounded_rect(15, 17, 90, 18, 3, panel_bg);

        let bar_x = 19;
        let bar_y = 20;
        let bar_w = 82;
        let bar_h = 7;

        self.canvas
            .fill_rounded_rect(bar_x, bar_y, bar_w, bar_h, 2, track_bg);

        // 左右两端危险区
        self.canvas.fill_rect(bar_x, bar_y, 3, bar_h, danger_color);
        self.canvas
            .fill_rect(bar_x + bar_w - 3, bar_y, 3, bar_h, danger_color);

        // 绿色安全区（带 1px 顶部高光）
        let sx0 = bar_x + (sweet_min.clamp(0.0, 1.0) * bar_w as f32) as i32;
        let sx1 = bar_x + (sweet_max.clamp(0.0, 1.0) * bar_w as f32) as i32;
        let sw = (sx1 - sx0).max(2);
        self.canvas.fill_rect(sx0, bar_y, sw, bar_h, sweet_color);
        self.canvas.fill_rect(sx0, bar_y, sw, 1, sweet_hi);

        // 白色高亮游标
        let px = bar_x + (tension.clamp(0.0, 1.0) * (bar_w - 3) as f32) as i32;
        self.canvas
            .fill_rounded_rect(px - 1, bar_y - 2, 5, bar_h + 4, 1, pointer_bg);
        self.canvas
            .fill_rect(px, bar_y - 1, 3, bar_h + 2, pointer_fg);

        // 底部纤细收杆进度条
        let py = bar_y + bar_h + 3;
        self.canvas.fill_rect(bar_x, py, bar_w, 2, track_bg);
        let fill_w = (progress.clamp(0.0, 1.0) * bar_w as f32) as i32;
        if fill_w > 0 {
            self.canvas.fill_rect(bar_x, py, fill_w, 2, prog_fill);
        }
    }
}

/// 独立 `CatchPopup` 浮窗的现代极简暗色玻璃风底图渲染器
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

    /// 渲染暗色玻璃渐变、顶边高光、左侧 3px 稀有度色条与柔光像素展示框
    pub fn render_card_bg(&mut self, item: &CatchItem, scale: usize, out: &mut Vec<u8>) {
        self.canvas.clear();

        let w = POPUP_LOGICAL_WIDTH as i32;
        let h = POPUP_LOGICAL_HEIGHT as i32;
        let outer_border = Rgba::new(46, 54, 80, 255);
        let top_bg = Rgba::new(28, 33, 52, 255);
        let bot_bg = Rgba::new(19, 22, 36, 255);
        let top_specular = Rgba::new(84, 98, 138, 255);
        let accent = item.rarity.accent_rgba();

        // 1. 4px 圆角暗色玻璃外框与垂直渐变底板
        self.canvas.fill_rounded_rect(0, 0, w, h, 4, outer_border);
        for dy in 1..(h - 1) {
            let t = dy as f32 / (h - 2).max(1) as f32;
            let row_color = Rgba::lerp(top_bg, bot_bg, t);
            for dx in 1..(w - 1) {
                if inside_rounded_rect(dx - 1, dy - 1, w - 2, h - 2, 3) {
                    self.canvas.set_pixel(dx, dy, row_color);
                }
            }
        }
        // 顶部 1px 玻璃高光细线
        self.canvas.fill_rect(4, 1, w - 8, 1, top_specular);

        // 2. 左侧 3px 稀有度光条（克制高级，替代刺眼的整圈霓虹框）
        self.canvas.fill_rounded_rect(4, 10, 3, h - 20, 1, accent);

        // 3. 左侧像素鱼获收藏展柜（逻辑 44×44，柔和微光底色）
        let frame_bg = Rgba::lerp(Rgba::new(26, 30, 48, 255), accent, 0.12);
        let frame_border = Rgba::lerp(outer_border, accent, 0.45);
        self.canvas
            .fill_rounded_rect(12, 18, 44, 44, 4, frame_border);
        self.canvas.fill_rounded_rect(13, 19, 42, 42, 3, frame_bg);

        // 居中绘制 2x 放大的 16×16 像素海货（32×32）
        draw_sprite_16x16(&mut self.canvas, 18, 24, 2, item);

        // 右侧稀有度小胶囊背景（与 GDI 文字精准对齐）
        let pill_bg = Rgba::lerp(top_bg, accent, 0.22);
        self.canvas.fill_rounded_rect(64, 26, 26, 11, 3, pill_bg);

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
        // 四角 (0, 0) 为透明圆角
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
    }
}
