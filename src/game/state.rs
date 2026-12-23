//! 钓鱼核心状态机（零 Windows API 依赖，可独立单元测试）。
//!
//! 闭环：`Idle（等鱼） -> Biting（咬钩） -> Reeling（3 秒张力条拉扯） -> Caught（弹出鱼获） / Escaped（脱钩） -> Idle`。

use crate::game::sprites::CatchItem;
#[cfg(test)]
use crate::game::sprites::mock_catch;

/// 挂机态 8 FPS
pub const IDLE_FRAME_MS: u32 = 125;
/// 咬钩/拉扯态 30 FPS
pub const ACTIVE_FRAME_MS: u32 = 33;
/// 结算展示态 10 FPS
pub const SETTLE_FRAME_MS: u32 = 100;

/// 咬钩响应窗口（毫秒）
const BITING_WINDOW_MS: u32 = 3000;
/// 拉扯最长持续时间（毫秒）
const REEL_MAX_DURATION_MS: u32 = 4500;
/// 鱼获卡片展示时间（毫秒）
const CAUGHT_DISPLAY_MS: u32 = 5500;
/// 脱钩气泡提示时间（毫秒）
const ESCAPED_DISPLAY_MS: u32 = 1600;

/// 状态机对外发出的事件（由 OS 层响应弹窗创建/销毁）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameEvent {
    None,
    ShowCatchPopup(Box<CatchItem>),
    CloseCatchPopup,
}

/// 钓鱼状态枚举
#[derive(Debug, Clone)]
pub enum FishingPhase {
    Idle {
        elapsed_ms: u32,
        wait_target_ms: u32,
    },
    Biting {
        elapsed_ms: u32,
        window_ms: u32,
    },
    Reeling {
        elapsed_ms: u32,
        /// 当前张力 0.0..=1.0
        tension: f32,
        /// 绿色安全区下界
        sweet_min: f32,
        /// 绿色安全区上界
        sweet_max: f32,
        /// 收杆进度 0.0..=1.0（满 1.0 即上钩）
        progress: f32,
        /// 连续危险时长（过松或爆红），超限则脱钩
        danger_ms: u32,
        /// 是否处于按住拉扯状态
        holding: bool,
        /// 快捷盲操键单次点按冲量剩余时长（毫秒）
        pulse_ms: u32,
    },
    Caught {
        elapsed_ms: u32,
        display_ms: u32,
        item: Box<CatchItem>,
    },
    Escaped {
        elapsed_ms: u32,
        display_ms: u32,
    },
}

/// 钓鱼核心游戏状态机
pub struct FishingGame {
    phase: FishingPhase,
    rng_state: u64,
    total_catches: u64,
}

impl FishingGame {
    pub fn new(initial_seed: u64) -> Self {
        let mut game = Self {
            phase: FishingPhase::Idle {
                elapsed_ms: 0,
                wait_target_ms: 5000,
            },
            rng_state: initial_seed.max(1),
            total_catches: 0,
        };
        let wait_ms = game.next_wait_ms();
        game.phase = FishingPhase::Idle {
            elapsed_ms: 0,
            wait_target_ms: wait_ms,
        };
        game
    }

    pub fn phase(&self) -> &FishingPhase {
        &self.phase
    }

    pub fn total_catches(&self) -> u64 {
        self.total_catches
    }

    /// 根据当前状态返回自适应渲染定时器间隔（毫秒）
    pub fn recommended_frame_interval_ms(&self) -> u32 {
        match self.phase {
            FishingPhase::Idle { .. } => IDLE_FRAME_MS,
            FishingPhase::Biting { .. } | FishingPhase::Reeling { .. } => ACTIVE_FRAME_MS,
            FishingPhase::Caught { .. } | FishingPhase::Escaped { .. } => SETTLE_FRAME_MS,
        }
    }

    /// 是否应拦截鼠标左键用于垂钓交互（而非拖动窗口）
    pub fn captures_left_click(&self) -> bool {
        matches!(
            self.phase,
            FishingPhase::Biting { .. } | FishingPhase::Reeling { .. }
        )
    }

    /// 鼠标左键按下：咬钩时立即开拉，拉扯态则按住提张力
    pub fn on_pointer_down(&mut self) -> GameEvent {
        match &mut self.phase {
            FishingPhase::Biting { .. } => {
                self.start_reeling(true);
                GameEvent::None
            }
            FishingPhase::Reeling { holding, .. } => {
                *holding = true;
                GameEvent::None
            }
            _ => GameEvent::None,
        }
    }

    /// 鼠标左键松开：拉扯态松线
    pub fn on_pointer_up(&mut self) {
        if let FishingPhase::Reeling { holding, .. } = &mut self.phase {
            *holding = false;
        }
    }

    /// 快捷收杆键（Ctrl+Alt+F）或单次轻点：支持无需鼠标的盲操收杆
    pub fn on_quick_reel(&mut self) -> GameEvent {
        match &mut self.phase {
            FishingPhase::Idle { .. } => {
                // 挂机态按快捷收杆：视为轻抖鱼竿加速聚鱼（缩短等待时间）
                let remaining = match self.phase {
                    FishingPhase::Idle {
                        elapsed_ms,
                        wait_target_ms,
                    } => wait_target_ms.saturating_sub(elapsed_ms),
                    _ => 0,
                };
                if remaining > 1200 {
                    self.phase = FishingPhase::Idle {
                        elapsed_ms: 0,
                        wait_target_ms: 1000,
                    };
                }
                GameEvent::None
            }
            FishingPhase::Biting { .. } => {
                self.start_reeling(false);
                if let FishingPhase::Reeling { pulse_ms, .. } = &mut self.phase {
                    *pulse_ms = 140;
                }
                GameEvent::None
            }
            FishingPhase::Reeling { pulse_ms, .. } => {
                *pulse_ms = (*pulse_ms + 140).min(240);
                GameEvent::None
            }
            FishingPhase::Caught { .. } => {
                self.enter_idle();
                GameEvent::CloseCatchPopup
            }
            FishingPhase::Escaped { .. } => {
                self.enter_idle();
                GameEvent::None
            }
        }
    }

    /// 用户手动关闭鱼获浮窗时提前恢复挂机等鱼
    pub fn on_popup_dismissed(&mut self) {
        if matches!(self.phase, FishingPhase::Caught { .. }) {
            self.enter_idle();
        }
    }

    /// 推进状态机时间 `dt_ms` 毫秒（使用内置 Mock 鱼获，适合离线单测）
    #[cfg(test)]
    pub fn tick(&mut self, dt_ms: u32) -> GameEvent {
        self.tick_with_provider(dt_ms, mock_catch)
    }

    /// 推进状态机时间 `dt_ms` 毫秒；收杆瞬间调用 `catch_provider` 实现 0ms 弹出预生成鱼获
    pub fn tick_with_provider<F>(&mut self, dt_ms: u32, mut catch_provider: F) -> GameEvent
    where
        F: FnMut(u64) -> CatchItem,
    {
        match &mut self.phase {
            FishingPhase::Idle {
                elapsed_ms,
                wait_target_ms,
            } => {
                *elapsed_ms = elapsed_ms.saturating_add(dt_ms);
                if *elapsed_ms >= *wait_target_ms {
                    self.phase = FishingPhase::Biting {
                        elapsed_ms: 0,
                        window_ms: BITING_WINDOW_MS,
                    };
                }
                GameEvent::None
            }
            FishingPhase::Biting {
                elapsed_ms,
                window_ms,
            } => {
                *elapsed_ms = elapsed_ms.saturating_add(dt_ms);
                if *elapsed_ms >= *window_ms {
                    self.enter_escaped();
                }
                GameEvent::None
            }
            FishingPhase::Reeling {
                elapsed_ms,
                tension,
                sweet_min,
                sweet_max,
                progress,
                danger_ms,
                holding,
                pulse_ms,
            } => {
                *elapsed_ms = elapsed_ms.saturating_add(dt_ms);
                let dt_s = dt_ms as f32 / 1000.0;

                // 处理盲操键的短暂冲量
                let pulling = *holding || *pulse_ms > 0;
                *pulse_ms = pulse_ms.saturating_sub(dt_ms);

                // 张力物理：拉扯上升，松手回落，鱼儿随机轻微挣扎
                let fish_wiggle = ((*elapsed_ms as f32 * 0.008).sin()) * 0.10;
                let delta = if pulling { 0.58 } else { -0.44 } + fish_wiggle;
                *tension = (*tension + delta * dt_s).clamp(0.0, 1.0);

                // 绿色安全区在 3 秒内轻微漂移，提升拉扯手感
                let center = 0.52 + ((*elapsed_ms as f32 * 0.0022).sin()) * 0.12;
                *sweet_min = (center - 0.19).clamp(0.15, 0.60);
                *sweet_max = (center + 0.19).clamp(0.40, 0.88);

                // 在绿色安全区内快速推进收杆进度（约 2.6~3.0 秒收杆）
                if *tension >= *sweet_min && *tension <= *sweet_max {
                    *progress = (*progress + dt_s * 0.38).min(1.0);
                    *danger_ms = danger_ms.saturating_sub(dt_ms);
                } else if *tension <= 0.04 || *tension >= 0.96 {
                    *danger_ms = danger_ms.saturating_add(dt_ms);
                    *progress = (*progress - dt_s * 0.08).max(0.0);
                } else {
                    // 非安全区但未爆红：缓慢推进，降低挫败感
                    *progress = (*progress + dt_s * 0.12).min(1.0);
                    *danger_ms = danger_ms.saturating_sub(dt_ms / 2);
                }

                if *progress >= 1.0 {
                    self.total_catches = self.total_catches.saturating_add(1);
                    let seed = self.next_rand();
                    let item = Box::new(catch_provider(seed));
                    self.phase = FishingPhase::Caught {
                        elapsed_ms: 0,
                        display_ms: CAUGHT_DISPLAY_MS,
                        item: item.clone(),
                    };
                    return GameEvent::ShowCatchPopup(item);
                }

                if *danger_ms >= 900 || *elapsed_ms >= REEL_MAX_DURATION_MS {
                    self.enter_escaped();
                }
                GameEvent::None
            }
            FishingPhase::Caught {
                elapsed_ms,
                display_ms,
                ..
            } => {
                *elapsed_ms = elapsed_ms.saturating_add(dt_ms);
                if *elapsed_ms >= *display_ms {
                    self.enter_idle();
                    return GameEvent::CloseCatchPopup;
                }
                GameEvent::None
            }
            FishingPhase::Escaped {
                elapsed_ms,
                display_ms,
            } => {
                *elapsed_ms = elapsed_ms.saturating_add(dt_ms);
                if *elapsed_ms >= *display_ms {
                    self.enter_idle();
                }
                GameEvent::None
            }
        }
    }

    fn start_reeling(&mut self, holding: bool) {
        self.phase = FishingPhase::Reeling {
            elapsed_ms: 0,
            tension: 0.45,
            sweet_min: 0.33,
            sweet_max: 0.71,
            progress: 0.0,
            danger_ms: 0,
            holding,
            pulse_ms: 0,
        };
    }

    fn enter_escaped(&mut self) {
        self.phase = FishingPhase::Escaped {
            elapsed_ms: 0,
            display_ms: ESCAPED_DISPLAY_MS,
        };
    }

    fn enter_idle(&mut self) {
        let wait_target_ms = self.next_wait_ms();
        self.phase = FishingPhase::Idle {
            elapsed_ms: 0,
            wait_target_ms,
        };
    }

    fn next_rand(&mut self) -> u64 {
        // 轻量 LCG 伪随机，零外部依赖
        self.rng_state = self
            .rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.rng_state
    }

    fn next_wait_ms(&mut self) -> u32 {
        // 4.5s ~ 8.5s 等鱼节奏，适合随手摸鱼体验
        4500 + ((self.next_rand() >> 32) as u32 % 4000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_fishing_loop_from_idle_to_caught_and_back() {
        let mut game = FishingGame::new(42);
        assert_eq!(game.recommended_frame_interval_ms(), IDLE_FRAME_MS);

        // 推进直到咬钩
        for _ in 0..100 {
            game.tick(125);
            if matches!(game.phase(), FishingPhase::Biting { .. }) {
                break;
            }
        }
        assert!(matches!(game.phase(), FishingPhase::Biting { .. }));
        assert_eq!(game.recommended_frame_interval_ms(), ACTIVE_FRAME_MS);

        // 点击开始拉扯
        game.on_pointer_down();
        assert!(matches!(game.phase(), FishingPhase::Reeling { .. }));

        // 模拟在安全区内交替拉扯直至上钩
        let mut caught_event = GameEvent::None;
        for _ in 0..150 {
            if let FishingPhase::Reeling {
                tension,
                sweet_min,
                sweet_max,
                ..
            } = *game.phase()
            {
                let mid = (sweet_min + sweet_max) * 0.5;
                if tension < mid {
                    game.on_pointer_down();
                } else {
                    game.on_pointer_up();
                }
            }
            let ev = game.tick(33);
            if matches!(ev, GameEvent::ShowCatchPopup(_)) {
                caught_event = ev;
                break;
            }
        }

        assert!(matches!(caught_event, GameEvent::ShowCatchPopup(_)));
        assert_eq!(game.total_catches(), 1);
        assert_eq!(game.recommended_frame_interval_ms(), SETTLE_FRAME_MS);

        // 展示超时后应通知关闭浮窗并回到 Idle
        let mut closed = false;
        for _ in 0..80 {
            if matches!(game.tick(100), GameEvent::CloseCatchPopup) {
                closed = true;
                break;
            }
        }
        assert!(closed);
        assert!(matches!(game.phase(), FishingPhase::Idle { .. }));
    }

    #[test]
    fn biting_timeout_leads_to_escaped_then_idle() {
        let mut game = FishingGame::new(7);
        game.tick(10_000);
        assert!(matches!(game.phase(), FishingPhase::Biting { .. }));

        game.tick(BITING_WINDOW_MS + 100);
        assert!(matches!(game.phase(), FishingPhase::Escaped { .. }));

        game.tick(ESCAPED_DISPLAY_MS + 100);
        assert!(matches!(game.phase(), FishingPhase::Idle { .. }));
    }

    #[test]
    fn quick_reel_blind_operation_works_without_mouse() {
        let mut game = FishingGame::new(99);
        game.tick(10_000);
        assert!(matches!(game.phase(), FishingPhase::Biting { .. }));

        // 按一次快捷收杆键进入拉扯
        game.on_quick_reel();
        assert!(matches!(game.phase(), FishingPhase::Reeling { .. }));

        let mut caught = false;
        for step in 0..150 {
            // 模拟每秒约 2.5 次轻点 Ctrl+Alt+F（每 396ms 点一次）
            if step > 0 && step % 12 == 0 {
                game.on_quick_reel();
            }
            if matches!(game.tick(33), GameEvent::ShowCatchPopup(_)) {
                caught = true;
                break;
            }
        }
        assert!(caught);
    }
}
