//! LLM 结构化 JSON Schema Prompt 构建器（支持原型染色默认模式与纯手绘进阶模式）。

use crate::game::sprites::SPRITE_IDS;

/// 像素海货生成模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationMode {
    /// 默认模式：本地精选 16×16 轮廓原型 + LLM 动态配色与荒诞文案
    ArchetypeColoring,
    /// 进阶模式：由 LLM 直接输出 16×16 字符像素矩阵
    FreehandMatrix,
}

impl GenerationMode {
    /// M4 设置页保存配置时调用
    #[allow(dead_code)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ArchetypeColoring => "archetype",
            Self::FreehandMatrix => "freehand",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "freehand" | "matrix" => Self::FreehandMatrix,
            _ => Self::ArchetypeColoring,
        }
    }
}

/// 根据生成模式与本地脱敏后的抽象职场标签，构建 `(system_prompt, user_prompt)`
pub fn build_prompt(mode: GenerationMode, context_tag: &str) -> (String, String) {
    let sprite_list = SPRITE_IDS.join(", ");
    let safe_tag = match context_tag.trim() {
        "" => "general",
        tag => tag,
    };

    let system = match mode {
        GenerationMode::ArchetypeColoring => format!(
            "你是桌面摸鱼钓鱼游戏《带薪甩竿》的海货设计师。\
             请严格只输出一个 JSON 对象，不要包含任何多余解释。\
             要求：\
             1. name 为 6~14 字幽默职场/奇幻海货名；\
             2. rarity 必须是 common/rare/epic/legendary 之一；\
             3. weight_g 为 10~9999 的整数；\
             4. flavor_text 为 18~45 字轻松幽默的职场图鉴文案；\
             5. sprite_id 必须从 [{sprite_list}] 中选一个最贴合的原型；\
             6. palette 为 5 个元素数组：索引 0 固定 \"transparent\"，索引 1 固定深色描边如 \"#1A1C2C\"，索引 2~4 为鲜明协调的 #RRGGBB 配色；\
             7. 不需要输出 matrix 字段。"
        ),
        GenerationMode::FreehandMatrix => format!(
            "你是桌面摸鱼钓鱼游戏《带薪甩竿》的像素美术设计师。\
             请严格只输出一个 JSON 对象，不要包含任何多余解释。\
             要求：\
             1. name 为 6~14 字幽默职场/奇幻海货名；\
             2. rarity 必须是 common/rare/epic/legendary 之一；\
             3. weight_g 为 10~9999 的整数；\
             4. flavor_text 为 18~45 字轻松幽默的职场图鉴文案；\
             5. visual_concept 先用一句话描述剪影与配色；\
             6. palette 为 5 个元素数组：索引 0 固定 \"transparent\"，索引 1 固定深色描边如 \"#1A1C2C\"，索引 2~4 为 #RRGGBB；\
             7. matrix 为严格 16 行×16 列的字符串数组，仅使用 0~4 字符，轮廓清晰居中；\
             8. sprite_id 填 \"llm_freehand\"（或从 [{sprite_list}] 选备用）。"
        ),
    };

    let user = format!(
        "请为当前摸鱼场景标签 `{safe_tag}` 现场创作一条独一无二的像素海货，直接返回 JSON。"
    );

    (system, user)
}
