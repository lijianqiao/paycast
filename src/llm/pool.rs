//! 持久化预生成缓冲池与单线程 Tokio 后台运行时。
//!
//! 职责：
//! - 独立 OS 线程运行 `tokio::runtime::Builder::new_current_thread()`，极低内存占用；
//! - 启动时从 SQLite `prefetch_queue` 恢复未过期鱼获，重启首杆依然 0ms 弹出；
//! - 收杆时主线程无阻塞弹出匹配 `context_tag` 且未过期的鱼获，后台单飞补货并落盘 `catches`。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use tokio::sync::mpsc;

use crate::game::sprites::CatchItem;
use crate::llm::client::LlmClient;
use crate::llm::fallback::fallback_catch;
use crate::storage::db::{LlmConfig, PayCastDb, PrefetchEntry, unix_timestamp_secs};

/// 缓冲池低水位阈值：余量低于此值触发后台静默补货
const PREFETCH_LOW_WATERMARK: usize = 2;
/// 缓冲池目标容量
const PREFETCH_TARGET_CAPACITY: usize = 3;
/// 预生成缓存 TTL（2 小时）
const PREFETCH_TTL_SECS: i64 = 7200;

enum BackendCommand {
    RecordCatch {
        item: Box<CatchItem>,
        context_tag: String,
    },
    ConsumePrefetch {
        id: i64,
    },
    RefillIfNeeded {
        context_tag: String,
    },
}

/// 主线程持有的轻量后台句柄（所有方法均非阻塞，绝不卡顿 Win32 消息循环）
#[derive(Clone)]
pub struct BackendHandle {
    queue: Arc<Mutex<VecDeque<PrefetchEntry>>>,
    tx: mpsc::Sender<BackendCommand>,
}

impl BackendHandle {
    /// 收杆瞬间 0ms 弹出一条鱼获：
    /// 1. 优先匹配当前 `context_tag` 且未过期的缓冲条目；
    /// 2. 次选任意未过期条目；
    /// 3. 队列为空时无缝降级至本地兜底鱼库。
    pub fn pop_catch_for_context(&self, context_tag: &str, fallback_seed: u64) -> CatchItem {
        let now = unix_timestamp_secs();
        let (popped, remaining) = pop_from_queue(&self.queue, context_tag, now);

        if let Some(entry) = popped {
            let _ = self
                .tx
                .try_send(BackendCommand::ConsumePrefetch { id: entry.id });
            if remaining < PREFETCH_LOW_WATERMARK {
                let _ = self.tx.try_send(BackendCommand::RefillIfNeeded {
                    context_tag: context_tag.to_string(),
                });
            }
            entry.item
        } else {
            let _ = self.tx.try_send(BackendCommand::RefillIfNeeded {
                context_tag: context_tag.to_string(),
            });
            fallback_catch(fallback_seed)
        }
    }

    /// 异步落盘本次成功收杆记录（非阻塞）
    pub fn record_catch(&self, item: CatchItem, context_tag: &str) {
        let _ = self.tx.try_send(BackendCommand::RecordCatch {
            item: Box::new(item),
            context_tag: context_tag.to_string(),
        });
    }
}

/// 纯逻辑：从共享队列中清理过期项并按上下文优先级弹出
fn pop_from_queue(
    queue: &Arc<Mutex<VecDeque<PrefetchEntry>>>,
    context_tag: &str,
    now_ts: i64,
) -> (Option<PrefetchEntry>, usize) {
    let Ok(mut guard) = queue.lock() else {
        return (None, 0);
    };

    // 先剔除过期缓存
    guard.retain(|e| e.expires_at > now_ts);

    // 优先寻找匹配 context_tag 的条目
    let exact_pos = guard.iter().position(|e| e.context_tag == context_tag);
    let popped = match exact_pos {
        Some(idx) => guard.remove(idx),
        None => guard.pop_front(),
    };

    (popped, guard.len())
}

/// 启动后台单线程 Tokio 运行时与持久化缓冲池
pub fn spawn_backend_runtime(db_path: PathBuf) -> Result<BackendHandle> {
    let queue = Arc::new(Mutex::new(VecDeque::<PrefetchEntry>::new()));
    let (tx, rx) = mpsc::channel::<BackendCommand>(64);

    let queue_bg = Arc::clone(&queue);
    std::thread::Builder::new()
        .name("paycast-backend".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    tracing::error!("创建单线程 Tokio 运行时失败: {err}");
                    return;
                }
            };

            rt.block_on(run_backend_loop(db_path, queue_bg, rx));
        })
        .context("启动后台运行时线程失败")?;

    Ok(BackendHandle { queue, tx })
}

async fn run_backend_loop(
    db_path: PathBuf,
    queue: Arc<Mutex<VecDeque<PrefetchEntry>>>,
    mut rx: mpsc::Receiver<BackendCommand>,
) {
    let db = match PayCastDb::open(&db_path) {
        Ok(db) => db,
        Err(err) => {
            tracing::error!("打开 SQLite 数据库失败，后台持久化停用: {err}");
            return;
        }
    };

    let cfg = match db.load_effective_llm_config() {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!("加载 LLM 配置失败，将仅使用本地鱼库: {err}");
            LlmConfig::default()
        }
    };

    // 清理过期条目并将有效预生成队列恢复到内存
    let now = unix_timestamp_secs();
    let _ = db.purge_expired_prefetch(now);
    if let Ok(entries) = db.load_valid_prefetch(now) {
        let count = entries.len();
        if let Ok(mut guard) = queue.lock() {
            guard.extend(entries);
        }
        if count > 0 {
            tracing::info!("已从 SQLite 恢复 {count} 条未过期预生成海货（首杆 0ms 可用）");
        }
    }

    let client = match LlmClient::new() {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!("初始化 LLM HTTP 客户端失败: {err}");
            return;
        }
    };

    let mut daily_bucket = now / 86_400;
    let mut daily_calls: u32 = 0;

    // 启动时若已配置 API Key 且余量不足，立即静默预拉取
    if cfg.is_configured() {
        refill_queue(
            &db,
            &client,
            &cfg,
            &queue,
            "general",
            &mut daily_bucket,
            &mut daily_calls,
        )
        .await;
    } else {
        tracing::info!(
            "未检测到 LLM API Key，当前运行在本地像素鱼库模式（可设 PAYCAST_API_KEY 启用 AI 生成）"
        );
    }

    while let Some(cmd) = rx.recv().await {
        match cmd {
            BackendCommand::RecordCatch { item, context_tag } => {
                if let Err(err) = db.record_catch(&item, &context_tag) {
                    tracing::warn!("写入 catches 持久化失败: {err}");
                }
            }
            BackendCommand::ConsumePrefetch { id } => {
                if let Err(err) = db.delete_prefetch(id) {
                    tracing::warn!("删除已消费 prefetch_queue 记录失败: {err}");
                }
            }
            BackendCommand::RefillIfNeeded { context_tag } => {
                if cfg.is_configured() {
                    refill_queue(
                        &db,
                        &client,
                        &cfg,
                        &queue,
                        &context_tag,
                        &mut daily_bucket,
                        &mut daily_calls,
                    )
                    .await;
                }
            }
        }
    }
}

/// 单飞补货：顺序补足到目标容量，同时受每日配额守卫保护
async fn refill_queue(
    db: &PayCastDb,
    client: &LlmClient,
    cfg: &LlmConfig,
    queue: &Arc<Mutex<VecDeque<PrefetchEntry>>>,
    context_tag: &str,
    daily_bucket: &mut i64,
    daily_calls: &mut u32,
) {
    let now = unix_timestamp_secs();
    let current_bucket = now / 86_400;
    if current_bucket != *daily_bucket {
        *daily_bucket = current_bucket;
        *daily_calls = 0;
    }

    let current_len = queue.lock().map(|g| g.len()).unwrap_or(0);
    if current_len >= PREFETCH_LOW_WATERMARK {
        return;
    }

    let need = PREFETCH_TARGET_CAPACITY.saturating_sub(current_len);
    for _ in 0..need {
        if *daily_calls >= cfg.daily_quota {
            tracing::warn!(
                "今日 LLM 配额已达上限 ({})，暂缓补货并自动兜底",
                cfg.daily_quota
            );
            break;
        }

        *daily_calls += 1;
        match client.generate_fish(cfg, context_tag).await {
            Ok(item) => {
                let ts = unix_timestamp_secs();
                match db.enqueue_prefetch(&item, context_tag, ts, PREFETCH_TTL_SECS) {
                    Ok(id) => {
                        let entry = PrefetchEntry {
                            id,
                            item,
                            context_tag: context_tag.to_string(),
                            expires_at: ts + PREFETCH_TTL_SECS,
                        };
                        if let Ok(mut guard) = queue.lock() {
                            guard.push_back(entry);
                        }
                        tracing::info!("后台静默补货成功（场景: {context_tag}）");
                    }
                    Err(err) => {
                        tracing::warn!("预生成鱼获写入 SQLite 失败: {err}");
                    }
                }
            }
            Err(err) => {
                tracing::warn!("LLM 预生成请求失败，将自动降级至本地鱼库: {err}");
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::sprites::mock_catch;

    #[test]
    fn pop_prefers_matching_context_and_skips_expired() {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        {
            let mut g = queue.lock().unwrap();
            // 1. 已过期条目
            g.push_back(PrefetchEntry {
                id: 1,
                item: mock_catch(1),
                context_tag: "coding".to_string(),
                expires_at: 900,
            });
            // 2. 通用未过期条目
            g.push_back(PrefetchEntry {
                id: 2,
                item: mock_catch(2),
                context_tag: "general".to_string(),
                expires_at: 5000,
            });
            // 3. 精准匹配 coding 的未过期条目
            g.push_back(PrefetchEntry {
                id: 3,
                item: mock_catch(3),
                context_tag: "coding".to_string(),
                expires_at: 5000,
            });
        }

        let (popped, remaining) = pop_from_queue(&queue, "coding", 1000);
        assert_eq!(popped.expect("应弹出精准匹配项").id, 3);
        assert_eq!(remaining, 1);

        // 再次按 meeting 弹出，应回退到剩余的 general 条目
        let (fallback_entry, remaining2) = pop_from_queue(&queue, "meeting", 1000);
        assert_eq!(fallback_entry.expect("应回退弹出通用项").id, 2);
        assert_eq!(remaining2, 0);
    }
}
