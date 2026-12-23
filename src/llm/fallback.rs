//! 断网、未配置 Key、限流或解码失败时的本地兜底像素鱼库。

use crate::game::sprites::{CatchItem, mock_catch};

/// 从本地兜底鱼库获取一条像素海货，确保垂钓永不报错中断
pub fn fallback_catch(seed: u64) -> CatchItem {
    mock_catch(seed)
}
