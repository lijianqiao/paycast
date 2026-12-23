//! 本地精选 16×16 像素海货原型与兜底鱼获数据（零 Windows API 依赖）。

use serde::{Deserialize, Serialize};

use crate::game::renderer::{PixelCanvas, Rgba};

/// 稀有度分级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rarity {
    Common,
    Rare,
    Epic,
    Legendary,
}

impl Rarity {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Common => "普通",
            Self::Rare => "稀有",
            Self::Epic => "史诗",
            Self::Legendary => "传说",
        }
    }

    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Common => "common",
            Self::Rare => "rare",
            Self::Epic => "epic",
            Self::Legendary => "legendary",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rare" | "稀有" => Self::Rare,
            "epic" | "史诗" => Self::Epic,
            "legendary" | "传说" => Self::Legendary,
            _ => Self::Common,
        }
    }

    /// 稀有度主题色（用于浮窗边框与徽章）
    pub const fn accent_rgba(self) -> Rgba {
        match self {
            Self::Common => Rgba::new(148, 176, 194, 255),
            Self::Rare => Rgba::new(65, 166, 246, 255),
            Self::Epic => Rgba::new(192, 118, 255, 255),
            Self::Legendary => Rgba::new(255, 205, 117, 255),
        }
    }

    /// GDI COLORREF (0x00BBGGRR) 主题色
    pub const fn accent_colorref(self) -> u32 {
        let c = self.accent_rgba();
        ((c.b as u32) << 16) | ((c.g as u32) << 8) | (c.r as u32)
    }
}

/// 一条完整的鱼获信息（本地兜底、LLM 生成、SQLite 持久化共用结构）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatchItem {
    pub name: String,
    pub rarity: Rarity,
    pub weight_g: u32,
    pub flavor_text: String,
    pub sprite_id: String,
    pub palette: Vec<Rgba>,
    pub matrix: [String; 16],
}

/// 内置像素原型 ID 列表（供 LLM 原型染色模式选用）
pub const SPRITE_IDS: [&str; 5] = [
    "clownfish_01",
    "crab_01",
    "jellyfish_01",
    "koi_01",
    "bottle_01",
];

const CLOWNFISH_MATRIX: [&str; 16] = [
    "0000000000000000",
    "0000000000000000",
    "0000001111000000",
    "0000112222110000",
    "0001223222221000",
    "0112233222212100",
    "1212233224222210",
    "1222233222222210",
    "1212233222222100",
    "0112233222221000",
    "0001223222110000",
    "0000112221000000",
    "0000001110000000",
    "0000000000000000",
    "0000000000000000",
    "0000000000000000",
];

const CRAB_MATRIX: [&str; 16] = [
    "0000000000000000",
    "0011000000001100",
    "0122100000012210",
    "0121001101101210",
    "0012114101412100",
    "0001222222221000",
    "0012233333322100",
    "0122233333322210",
    "0112222222222110",
    "1011222222221101",
    "1001112222111001",
    "0101011111101010",
    "0010010000100100",
    "0000000000000000",
    "0000000000000000",
    "0000000000000000",
];

const JELLYFISH_MATRIX: [&str; 16] = [
    "0000000000000000",
    "0000011111100000",
    "0001122332211000",
    "0012233443322100",
    "0122332222332210",
    "0122212222122210",
    "0122222222222210",
    "0011111111111100",
    "0001310121013100",
    "0013100131001310",
    "0012101310012100",
    "0001310121013100",
    "0001210013101210",
    "0000100001000100",
    "0000000000000000",
    "0000000000000000",
];

const KOI_MATRIX: [&str; 16] = [
    "0000000000000000",
    "0000000111000000",
    "0000011222110000",
    "0001122442221000",
    "0112223322222100",
    "1242223322212210",
    "1222222222222210",
    "1242222442222210",
    "0112222222222100",
    "0001122332211000",
    "0000011222100000",
    "0000000111000000",
    "0000000000000000",
    "0000000000000000",
    "0000000000000000",
    "0000000000000000",
];

const BOTTLE_MATRIX: [&str; 16] = [
    "0000000000000000",
    "0000001111000000",
    "0000001331000000",
    "0000001331000000",
    "0000011221100000",
    "0000122222210000",
    "0001224444221000",
    "0001224144221000",
    "0001224444221000",
    "0001224114221000",
    "0001224444221000",
    "0001222222221000",
    "0000122222210000",
    "0000011111100000",
    "0000000000000000",
    "0000000000000000",
];

/// 按原型 ID 获取精选 16×16 像素轮廓矩阵
pub fn sprite_matrix_by_id(id: &str) -> Option<[String; 16]> {
    let rows = match id.trim().to_ascii_lowercase().as_str() {
        "clownfish_01" => &CLOWNFISH_MATRIX,
        "crab_01" => &CRAB_MATRIX,
        "jellyfish_01" => &JELLYFISH_MATRIX,
        "koi_01" => &KOI_MATRIX,
        "bottle_01" => &BOTTLE_MATRIX,
        _ => return None,
    };
    Some(rows.map(String::from))
}

/// 在逻辑画布上按整数倍率绘制 16×16 像素海货
pub fn draw_sprite_16x16(
    canvas: &mut PixelCanvas,
    origin_x: i32,
    origin_y: i32,
    pixel_size: i32,
    item: &CatchItem,
) {
    let size = pixel_size.max(1);
    for (row_idx, row) in item.matrix.iter().enumerate() {
        for (col_idx, ch) in row.chars().enumerate().take(16) {
            let Some(color_idx) = ch.to_digit(16) else {
                continue;
            };
            if color_idx == 0 {
                continue;
            }
            if let Some(&color) = item.palette.get(color_idx as usize) {
                canvas.fill_rect(
                    origin_x + (col_idx as i32) * size,
                    origin_y + (row_idx as i32) * size,
                    size,
                    size,
                    color,
                );
            }
        }
    }
}

/// 本地兜底像素鱼库：覆盖 4 种稀有度与职场摸鱼文案
pub fn mock_catch(seed: u64) -> CatchItem {
    let idx = (seed.wrapping_mul(6364136223846793005).wrapping_add(1) >> 32) as usize % 5;
    match idx {
        0 => CatchItem {
            name: "早八冰美式小丑鱼".to_string(),
            rarity: Rarity::Common,
            weight_g: 185,
            flavor_text: "游速取决于咖啡因浓度，上午十点前拒绝回应任何会议邀请。".to_string(),
            sprite_id: "clownfish_01".to_string(),
            palette: vec![
                Rgba::TRANSPARENT,
                Rgba::new(26, 28, 44, 255),
                Rgba::new(239, 125, 87, 255),
                Rgba::new(244, 244, 244, 255),
                Rgba::new(255, 205, 117, 255),
            ],
            matrix: CLOWNFISH_MATRIX.map(String::from),
        },
        1 => CatchItem {
            name: "需求变更变色蟹".to_string(),
            rarity: Rarity::Rare,
            weight_g: 320,
            flavor_text: "擅长横着走并把上线前最后一小时的方案推倒重来。".to_string(),
            sprite_id: "crab_01".to_string(),
            palette: vec![
                Rgba::TRANSPARENT,
                Rgba::new(26, 28, 44, 255),
                Rgba::new(230, 72, 46, 255),
                Rgba::new(255, 160, 102, 255),
                Rgba::new(244, 244, 244, 255),
            ],
            matrix: CRAB_MATRIX.map(String::from),
        },
        2 => CatchItem {
            name: "眼圈发黑的 502 荧光水母".to_string(),
            rarity: Rarity::Epic,
            weight_g: 404,
            flavor_text: "常年栖息在网关超时边缘，周五下午五点后会发出微弱的下班信号。".to_string(),
            sprite_id: "jellyfish_01".to_string(),
            palette: vec![
                Rgba::TRANSPARENT,
                Rgba::new(26, 28, 44, 255),
                Rgba::new(142, 71, 214, 255),
                Rgba::new(115, 239, 247, 255),
                Rgba::new(244, 244, 244, 255),
            ],
            matrix: JELLYFISH_MATRIX.map(String::from),
        },
        3 => CatchItem {
            name: "带薪摸鱼黄金锦鲤".to_string(),
            rarity: Rarity::Legendary,
            weight_g: 888,
            flavor_text: "传说只要在发薪日前钓起它，本月就能准点下班且零线上告警。".to_string(),
            sprite_id: "koi_01".to_string(),
            palette: vec![
                Rgba::TRANSPARENT,
                Rgba::new(26, 28, 44, 255),
                Rgba::new(255, 205, 117, 255),
                Rgba::new(239, 125, 87, 255),
                Rgba::new(255, 248, 220, 255),
            ],
            matrix: KOI_MATRIX.map(String::from),
        },
        _ => CatchItem {
            name: "祖传未注释漂流瓶".to_string(),
            rarity: Rarity::Rare,
            weight_g: 256,
            flavor_text: "瓶中纸条只写着一行字：千万别删这行代码，我也不知道它为什么能跑。"
                .to_string(),
            sprite_id: "bottle_01".to_string(),
            palette: vec![
                Rgba::TRANSPARENT,
                Rgba::new(26, 28, 44, 255),
                Rgba::new(115, 239, 247, 255),
                Rgba::new(167, 102, 54, 255),
                Rgba::new(255, 236, 198, 255),
            ],
            matrix: BOTTLE_MATRIX.map(String::from),
        },
    }
}
