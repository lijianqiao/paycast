//! LLM 结构化 JSON 与 16×16 像素矩阵严格校验、自动修补与解码器（零 Windows API 依赖）。

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::game::renderer::Rgba;
use crate::game::sprites::{CatchItem, Rarity, sprite_matrix_by_id};

/// 默认安全调色板（索引 0 透明、1 深色描边、2~4 亮色）
const DEFAULT_PALETTE: [Rgba; 5] = [
    Rgba::TRANSPARENT,
    Rgba::new(26, 28, 44, 255),
    Rgba::new(65, 166, 246, 255),
    Rgba::new(115, 239, 247, 255),
    Rgba::new(255, 205, 117, 255),
];

#[derive(Debug, Deserialize)]
struct RawLlmFish {
    name: String,
    rarity: String,
    weight_g: Option<u32>,
    flavor_text: String,
    sprite_id: Option<String>,
    palette: Option<Vec<String>>,
    matrix: Option<Vec<String>>,
}

/// 从 LLM 原始回复中剥离 Markdown 代码块或前后废话，提取 JSON 对象并解码为合法 `CatchItem`
pub fn decode_llm_response(raw_text: &str) -> Result<CatchItem> {
    let json_str = extract_json_object(raw_text).context("LLM 响应中未找到有效 JSON 对象")?;
    let parsed: RawLlmFish = serde_json::from_str(json_str).context("解析 LLM JSON 失败")?;

    let name = parsed.name.trim();
    let flavor_text = parsed.flavor_text.trim();
    if name.is_empty() || flavor_text.is_empty() {
        bail!("LLM 返回的名称或图鉴文案为空");
    }

    let rarity = Rarity::from_str_lossy(&parsed.rarity);
    let weight_g = parsed.weight_g.unwrap_or(200).clamp(1, 99_999);
    let palette = sanitize_palette(parsed.palette.as_deref());

    // 优先判断：若提供有效自定义 16×16 矩阵则校验修补，否则按 sprite_id 匹配本地精选原型轮廓
    let (sprite_id, matrix) = if let Some(raw_matrix) = parsed.matrix.as_deref()
        && !raw_matrix.is_empty()
    {
        let repaired = repair_matrix_16x16(raw_matrix, palette.len())?;
        (
            parsed
                .sprite_id
                .unwrap_or_else(|| "llm_freehand".to_string()),
            repaired,
        )
    } else {
        let id = parsed
            .sprite_id
            .as_deref()
            .unwrap_or("clownfish_01")
            .trim()
            .to_string();
        let template = sprite_matrix_by_id(&id)
            .or_else(|| sprite_matrix_by_id("clownfish_01"))
            .context("内置像素原型缺失")?;
        (id, clamp_matrix_indices(template, palette.len()))
    };

    Ok(CatchItem {
        name: name.chars().take(24).collect(),
        rarity,
        weight_g,
        flavor_text: flavor_text.chars().take(80).collect(),
        sprite_id,
        palette,
        matrix,
    })
}

/// 剥离 ```json ... ``` 包裹并定位最外层 `{ ... }`
fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    Some(&trimmed[start..=end])
}

/// 校验与修补调色板：索引 0 固定透明，索引 1 优先深色描边，上限 16 色
fn sanitize_palette(raw: Option<&[String]>) -> Vec<Rgba> {
    let mut palette = Vec::with_capacity(6);
    palette.push(Rgba::TRANSPARENT);

    if let Some(colors) = raw {
        for (idx, item) in colors.iter().enumerate().take(16) {
            if idx == 0 {
                continue;
            }
            if let Some(rgba) = parse_hex_color(item) {
                palette.push(rgba);
            }
        }
    }

    // 至少补足 5 色，防止原型矩阵中出现 1~4 索引越界
    while palette.len() < DEFAULT_PALETTE.len() {
        palette.push(DEFAULT_PALETTE[palette.len()]);
    }

    palette
}

fn parse_hex_color(raw: &str) -> Option<Rgba> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("transparent") {
        return Some(Rgba::TRANSPARENT);
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Rgba::new(r, g, b, 255));
    }
    if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
        return Some(Rgba::new(r, g, b, a));
    }
    None
}

/// 校验并修补 16×16 像素矩阵：允许轻微缺行/缺列自动补 '0'，若几乎全空或严重损坏则拒绝
fn repair_matrix_16x16(rows: &[String], palette_len: usize) -> Result<[String; 16]> {
    if rows.len() < 12 {
        bail!("像素矩阵行数严重不足（{} < 12），触发降级", rows.len());
    }

    let mut out = std::array::from_fn(|_| "0000000000000000".to_string());
    let mut non_zero_pixels = 0usize;

    for (r_idx, row) in rows.iter().take(16).enumerate() {
        let mut repaired = String::with_capacity(16);
        for ch in row.trim().chars().take(16) {
            let safe_ch = match ch.to_digit(16) {
                Some(0) => '0',
                Some(d) if (d as usize) < palette_len => {
                    non_zero_pixels += 1;
                    char::from_digit(d, 16).unwrap_or('1')
                }
                Some(_) => {
                    non_zero_pixels += 1;
                    char::from_digit((palette_len - 1) as u32, 16).unwrap_or('1')
                }
                None => '0',
            };
            repaired.push(safe_ch);
        }
        while repaired.len() < 16 {
            repaired.push('0');
        }
        out[r_idx] = repaired;
    }

    if non_zero_pixels < 12 {
        bail!("像素矩阵有效像素过少（{non_zero_pixels}），触发降级");
    }

    Ok(out)
}

fn clamp_matrix_indices(mut matrix: [String; 16], palette_len: usize) -> [String; 16] {
    let max_idx = (palette_len.saturating_sub(1)) as u32;
    for row in &mut matrix {
        let clamped: String = row
            .chars()
            .map(|ch| match ch.to_digit(16) {
                Some(0) => '0',
                Some(d) => char::from_digit(d.min(max_idx), 16).unwrap_or('1'),
                None => '0',
            })
            .collect();
        *row = clamped;
    }
    matrix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_markdown_wrapped_archetype_coloring_response() {
        let raw = r##"好的，这是本次钓起的鱼获：
```json
{
  "name": "周五准点下班赛博水母",
  "rarity": "epic",
  "weight_g": 520,
  "flavor_text": "每逢周五 17:59 便会发出柔和的绿光，催促你合上笔记本。",
  "sprite_id": "jellyfish_01",
  "palette": ["transparent", "#1A1C2C", "#73EFF7", "#EF7D57", "#FFCD75"]
}
```"##;

        let item = decode_llm_response(raw).expect("应能剥离代码块并成功解码");
        assert_eq!(item.name, "周五准点下班赛博水母");
        assert_eq!(item.rarity, Rarity::Epic);
        assert_eq!(item.weight_g, 520);
        assert_eq!(item.sprite_id, "jellyfish_01");
        assert_eq!(item.palette[0], Rgba::TRANSPARENT);
        assert_eq!(item.palette[2], Rgba::new(115, 239, 247, 255));
        assert_eq!(item.matrix.len(), 16);
    }

    #[test]
    fn repairs_short_freehand_matrix_and_clamps_out_of_range_indices() {
        let raw = r##"{
          "name": "缺一行的测试像素鱼",
          "rarity": "rare",
          "weight_g": 123,
          "flavor_text": "虽然少了一行但依然顽强存活。",
          "palette": ["transparent", "#1A1C2C", "#3B5DC9"],
          "matrix": [
            "000011111100000",
            "000122222210000",
            "001222992221000",
            "001222222221000",
            "000122222210000",
            "000011111100000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000"
          ]
        }"##;

        let item = decode_llm_response(raw).expect("轻微缺行缺列应自动补齐");
        assert_eq!(item.matrix.len(), 16);
        assert!(item.matrix.iter().all(|row| row.len() == 16));
        assert!(!item.matrix[2].contains('9'));
    }

    #[test]
    fn rejects_broken_json_cleanly() {
        assert!(decode_llm_response("not a json payload").is_err());
    }
}
