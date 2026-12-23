//! SQLite 本地持久化层（`%APPDATA%\PayCast\data.db`，WAL 模式）。
//!
//! 包含 4 张核心表：
//! - `catches`: 战利品与像素矩阵记录
//! - `prefetch_queue`: 带 `context_tag` 与 `expires_at` (TTL) 的持久化 LLM 预生成队列
//! - `daily_stats`: 每日甩竿、收获与摸鱼统计
//! - `settings`: 配置键值表（API Key 经 DPAPI 加密后存储）

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::game::sprites::CatchItem;
use crate::llm::prompt::GenerationMode;
use crate::storage::crypto;

const KEY_API_ENDPOINT: &str = "llm_api_endpoint";
const KEY_API_KEY_ENC: &str = "llm_api_key_enc";
const KEY_API_MODEL: &str = "llm_model";
const KEY_GENERATION_MODE: &str = "llm_generation_mode";
const KEY_DAILY_QUOTA: &str = "llm_daily_quota";
const KEY_MUTED: &str = "audio_muted";
const KEY_CONTEXT_EASTER_EGG: &str = "context_easter_egg";

/// 应用级偏好设置（图鉴设置页读写）
#[derive(Debug, Clone, Default)]
pub struct AppSettings {
    pub llm: LlmConfig,
    pub muted: bool,
    pub context_easter_egg: bool,
}

/// 图鉴列表中的单条历史鱼获记录
#[derive(Debug, Clone)]
pub struct CatchRecord {
    pub id: i64,
    pub name: String,
    pub rarity: String,
    pub weight_g: u32,
    pub flavor_text: String,
    pub palette_json: String,
    pub matrix_text: String,
    pub context_tag: String,
    pub ai_extra_note: Option<String>,
}

/// 摸鱼战绩汇总
#[derive(Debug, Clone, Default)]
pub struct SlackingSummary {
    pub total_catches: i64,
    pub today_catches: i64,
    pub total_weight_g: i64,
    pub heaviest_name: String,
    pub heaviest_weight_g: i64,
    pub total_slacking_seconds: i64,
}

/// LLM 客户端运行配置
#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub api_endpoint: String,
    pub api_key: String,
    pub model: String,
    pub mode: GenerationMode,
    pub daily_quota: u32,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            api_endpoint: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            mode: GenerationMode::ArchetypeColoring,
            daily_quota: 50,
        }
    }
}

impl LlmConfig {
    /// 支持通过本地 `.env` 与进程环境变量覆盖（进程环境变量优先，便于 M3 联调）
    pub fn apply_env_overrides(&mut self) {
        let dotenv = load_local_dotenv();
        let lookup = |key: &str| -> Option<String> {
            std::env::var(key)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| dotenv.get(key).cloned().filter(|v| !v.trim().is_empty()))
        };

        if let Some(val) = lookup("PAYCAST_API_BASE") {
            self.api_endpoint = val;
        }
        if let Some(val) = lookup("PAYCAST_API_KEY") {
            self.api_key = val;
        }
        if let Some(val) = lookup("PAYCAST_MODEL") {
            self.model = val;
        }
        if let Some(val) = lookup("PAYCAST_GEN_MODE") {
            self.mode = GenerationMode::from_str_lossy(&val);
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.api_key.trim().is_empty() && !self.api_endpoint.trim().is_empty()
    }
}

/// 轻量安全解析当前工作目录下的 `.env` 文件（不调用 `unsafe env::set_var`）
fn load_local_dotenv() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string(".env") else {
        return map;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

/// 持久化预生成队列中的单条鱼获缓存
#[derive(Debug, Clone)]
pub struct PrefetchEntry {
    pub id: i64,
    pub item: CatchItem,
    pub context_tag: String,
    pub expires_at: i64,
}

/// 获取默认数据库路径 `%APPDATA%\PayCast\data.db`
pub fn default_db_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("PayCast").join("data.db")
}

/// 当前 Unix 时间戳（秒）
pub fn unix_timestamp_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 当前日期字符串（按 Unix 天粒度生成 `day-NNNNN`，零额外日期库依赖）
fn today_bucket(now_ts: i64) -> String {
    let days = now_ts / 86_400;
    format!("day-{days}")
}

/// SQLite 数据库封装（仅在独立 DB 线程 / `spawn_blocking` 中访问）
pub struct PayCastDb {
    conn: Connection,
}

impl PayCastDb {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建数据目录失败: {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("打开 SQLite 数据库失败: {}", path.display()))?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("创建内存 SQLite 失败")?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn
            .execute_batch(
                "
                PRAGMA journal_mode = WAL;
                PRAGMA synchronous = NORMAL;

                CREATE TABLE IF NOT EXISTS catches (
                    id            INTEGER PRIMARY KEY AUTOINCREMENT,
                    name          TEXT NOT NULL,
                    rarity        TEXT NOT NULL,
                    weight_g      INTEGER NOT NULL,
                    flavor_text   TEXT NOT NULL,
                    sprite_id     TEXT NOT NULL,
                    palette_json  TEXT NOT NULL,
                    matrix_text   TEXT NOT NULL,
                    context_tag   TEXT NOT NULL,
                    ai_extra_note TEXT,
                    caught_at     INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS prefetch_queue (
                    id           INTEGER PRIMARY KEY AUTOINCREMENT,
                    payload_json TEXT NOT NULL,
                    context_tag  TEXT NOT NULL,
                    created_at   INTEGER NOT NULL,
                    expires_at   INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS daily_stats (
                    date             TEXT PRIMARY KEY,
                    cast_count       INTEGER NOT NULL DEFAULT 0,
                    catch_count      INTEGER NOT NULL DEFAULT 0,
                    slacking_seconds INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS settings (
                    key   TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                ",
            )
            .context("初始化 SQLite 表结构失败")?;
        Ok(())
    }

    /// 持久化一次成功收杆记录并更新当日收获统计
    pub fn record_catch(&self, item: &CatchItem, context_tag: &str) -> Result<()> {
        let now = unix_timestamp_secs();
        let palette_json =
            serde_json::to_string(&item.palette).context("序列化调色板 JSON 失败")?;
        let matrix_text = item.matrix.join("\n");

        self.conn
            .execute(
                "INSERT INTO catches (
                    name, rarity, weight_g, flavor_text, sprite_id,
                    palette_json, matrix_text, context_tag, caught_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    item.name,
                    item.rarity.as_db_str(),
                    item.weight_g,
                    item.flavor_text,
                    item.sprite_id,
                    palette_json,
                    matrix_text,
                    context_tag,
                    now,
                ],
            )
            .context("写入 catches 表失败")?;

        let day = today_bucket(now);
        self.conn
            .execute(
                "INSERT INTO daily_stats (date, cast_count, catch_count, slacking_seconds)
                 VALUES (?1, 1, 1, 8)
                 ON CONFLICT(date) DO UPDATE SET
                    catch_count = catch_count + 1,
                    slacking_seconds = slacking_seconds + 8",
                params![day],
            )
            .context("更新 daily_stats 收获数失败")?;

        Ok(())
    }

    /// 写入一条预生成鱼获到持久化队列，返回自增 ID
    pub fn enqueue_prefetch(
        &self,
        item: &CatchItem,
        context_tag: &str,
        now_ts: i64,
        ttl_secs: i64,
    ) -> Result<i64> {
        let payload_json = serde_json::to_string(item).context("序列化预生成鱼获失败")?;
        let expires_at = now_ts + ttl_secs.max(60);

        self.conn
            .execute(
                "INSERT INTO prefetch_queue (payload_json, context_tag, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![payload_json, context_tag, now_ts, expires_at],
            )
            .context("写入 prefetch_queue 失败")?;

        Ok(self.conn.last_insert_rowid())
    }

    /// 加载所有未过期的持久化预生成条目（软件重启后 0ms 续用）
    pub fn load_valid_prefetch(&self, now_ts: i64) -> Result<Vec<PrefetchEntry>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, payload_json, context_tag, expires_at
                 FROM prefetch_queue
                 WHERE expires_at > ?1
                 ORDER BY id ASC",
            )
            .context("查询 prefetch_queue 失败")?;

        let rows = stmt
            .query_map(params![now_ts], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .context("遍历 prefetch_queue 失败")?;

        let mut entries = Vec::new();
        for row in rows {
            let (id, payload_json, context_tag, expires_at) = row?;
            if let Ok(item) = serde_json::from_str::<CatchItem>(&payload_json) {
                entries.push(PrefetchEntry {
                    id,
                    item,
                    context_tag,
                    expires_at,
                });
            }
        }
        Ok(entries)
    }

    /// 删除已消费的预生成条目
    pub fn delete_prefetch(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM prefetch_queue WHERE id = ?1", params![id])
            .context("删除已消费 prefetch_queue 条目失败")?;
        Ok(())
    }

    /// 清理所有过期预生成条目
    pub fn purge_expired_prefetch(&self, now_ts: i64) -> Result<usize> {
        let deleted = self
            .conn
            .execute(
                "DELETE FROM prefetch_queue WHERE expires_at <= ?1",
                params![now_ts],
            )
            .context("清理过期 prefetch_queue 条目失败")?;
        Ok(deleted)
    }

    /// 读取 LLM 配置（自动解密 DPAPI 加密的 API Key）
    pub fn load_llm_config(&self) -> Result<LlmConfig> {
        let mut cfg = LlmConfig::default();

        if let Some(val) = self.get_setting(KEY_API_ENDPOINT)?
            && !val.trim().is_empty()
        {
            cfg.api_endpoint = val;
        }
        if let Some(enc) = self.get_setting(KEY_API_KEY_ENC)?
            && !enc.trim().is_empty()
        {
            match crypto::decrypt_secret(&enc) {
                Ok(plain) => cfg.api_key = plain,
                Err(err) => {
                    tracing::warn!("解密本地 API Key 失败，将回退到本地鱼库模式: {err}");
                }
            }
        }
        if let Some(val) = self.get_setting(KEY_API_MODEL)?
            && !val.trim().is_empty()
        {
            cfg.model = val;
        }
        if let Some(val) = self.get_setting(KEY_GENERATION_MODE)? {
            cfg.mode = GenerationMode::from_str_lossy(&val);
        }
        if let Some(val) = self.get_setting(KEY_DAILY_QUOTA)?
            && let Ok(parsed) = val.parse::<u32>()
        {
            cfg.daily_quota = parsed.clamp(1, 500);
        }

        Ok(cfg)
    }

    /// 读取生效配置（SQLite 持久化配置 + 本地 `.env` / 进程环境变量覆盖）
    pub fn load_effective_llm_config(&self) -> Result<LlmConfig> {
        let mut cfg = self.load_llm_config()?;
        cfg.apply_env_overrides();
        Ok(cfg)
    }

    /// 保存 LLM 配置（API Key 强制 DPAPI 加密后落盘）
    pub fn save_llm_config(&self, cfg: &LlmConfig) -> Result<()> {
        self.set_setting(KEY_API_ENDPOINT, cfg.api_endpoint.trim())?;
        let encrypted = crypto::encrypt_secret(cfg.api_key.trim())?;
        self.set_setting(KEY_API_KEY_ENC, &encrypted)?;
        self.set_setting(KEY_API_MODEL, cfg.model.trim())?;
        self.set_setting(KEY_GENERATION_MODE, cfg.mode.as_str())?;
        self.set_setting(KEY_DAILY_QUOTA, &cfg.daily_quota.to_string())?;
        Ok(())
    }

    /// 读取完整应用设置（含静音与职场彩蛋开关）
    pub fn load_app_settings(&self) -> Result<AppSettings> {
        let llm = self.load_effective_llm_config()?;
        let muted = self
            .get_setting(KEY_MUTED)?
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let context_easter_egg = self
            .get_setting(KEY_CONTEXT_EASTER_EGG)?
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        Ok(AppSettings {
            llm,
            muted,
            context_easter_egg,
        })
    }

    /// 保存完整应用设置（API Key 经 DPAPI 加密）
    pub fn save_app_settings(&self, settings: &AppSettings) -> Result<()> {
        self.save_llm_config(&settings.llm)?;
        self.set_setting(KEY_MUTED, if settings.muted { "1" } else { "0" })?;
        self.set_setting(
            KEY_CONTEXT_EASTER_EGG,
            if settings.context_easter_egg {
                "1"
            } else {
                "0"
            },
        )?;
        Ok(())
    }

    /// 按稀有度与关键词筛选历史鱼获（按时间倒序）
    pub fn list_catches(&self, rarity_filter: &str, keyword: &str) -> Result<Vec<CatchRecord>> {
        let rarity = rarity_filter.trim().to_ascii_lowercase();
        let kw = format!("%{}%", keyword.trim());

        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name, rarity, weight_g, flavor_text, palette_json, matrix_text, context_tag, ai_extra_note
                 FROM catches
                 WHERE (?1 = '' OR ?1 = 'all' OR rarity = ?1)
                   AND (?2 = '%%' OR name LIKE ?2 OR flavor_text LIKE ?2)
                 ORDER BY id DESC
                 LIMIT 200",
            )
            .context("查询图鉴列表失败")?;

        let rows = stmt
            .query_map(params![rarity, kw], |row| {
                Ok(CatchRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    rarity: row.get(2)?,
                    weight_g: row.get::<_, i64>(3)?.max(0) as u32,
                    flavor_text: row.get(4)?,
                    palette_json: row.get(5)?,
                    matrix_text: row.get(6)?,
                    context_tag: row.get(7)?,
                    ai_extra_note: row.get(8)?,
                })
            })
            .context("解析图鉴行失败")?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 缓存 AI 大厨菜谱/古董鉴定点评到 catches 表，避免重复消耗 Token
    pub fn update_ai_extra_note(&self, catch_id: i64, note: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE catches SET ai_extra_note = ?1 WHERE id = ?2",
                params![note.trim(), catch_id],
            )
            .context("缓存 AI 鉴定点评失败")?;
        Ok(())
    }

    /// 汇总摸鱼战绩统计
    pub fn load_slacking_summary(&self) -> Result<SlackingSummary> {
        let (total_catches, total_weight_g): (i64, i64) = self
            .conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(weight_g), 0) FROM catches",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("汇总 catches 总数失败")?;

        let heaviest: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT name, weight_g FROM catches ORDER BY weight_g DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .context("查询最重鱼王失败")?;

        let today = today_bucket(unix_timestamp_secs());
        let today_catches: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(catch_count, 0) FROM daily_stats WHERE date = ?1",
                params![today],
                |row| row.get(0),
            )
            .optional()
            .context("查询今日战绩失败")?
            .unwrap_or(0);

        let total_slacking_seconds: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(slacking_seconds), 0) FROM daily_stats",
                [],
                |row| row.get(0),
            )
            .context("汇总摸鱼总时长失败")?;

        let (heaviest_name, heaviest_weight_g) =
            heaviest.unwrap_or_else(|| ("暂无记录".to_string(), 0));

        Ok(SlackingSummary {
            total_catches,
            today_catches,
            total_weight_g,
            heaviest_name,
            heaviest_weight_g,
            total_slacking_seconds,
        })
    }

    fn get_setting(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .with_context(|| format!("读取配置项 {key} 失败"))
    }

    fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .with_context(|| format!("写入配置项 {key} 失败"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::sprites::mock_catch;

    #[test]
    fn sqlite_persists_catches_and_ttl_prefetch_queue() {
        let db = PayCastDb::open_in_memory().expect("应能初始化内存数据库");
        let fish = mock_catch(1);

        db.record_catch(&fish, "coding").expect("应能写入鱼获记录");
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM catches", [], |r| r.get(0))
            .expect("查询 catches 应成功");
        assert_eq!(count, 1);

        // 写入一条已过期与一条未过期的预生成条目
        let _old_id = db
            .enqueue_prefetch(&fish, "coding", 1000, 60)
            .expect("写入旧缓存应成功");
        let fresh_id = db
            .enqueue_prefetch(&fish, "general", 2000, 7200)
            .expect("写入新缓存应成功");

        let valid = db.load_valid_prefetch(2100).expect("读取未过期队列应成功");
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].id, fresh_id);

        let purged = db.purge_expired_prefetch(2100).expect("清理过期应成功");
        assert_eq!(purged, 1);
    }

    #[test]
    fn sqlite_encrypts_api_key_with_dpapi_and_never_stores_plaintext() {
        let db = PayCastDb::open_in_memory().expect("应能初始化内存数据库");
        let cfg = LlmConfig {
            api_endpoint: "https://example.com/v1".to_string(),
            api_key: "sk-paycast-super-secret".to_string(),
            model: "gpt-4o-mini".to_string(),
            mode: GenerationMode::ArchetypeColoring,
            daily_quota: 40,
        };

        db.save_llm_config(&cfg).expect("保存配置应成功");

        // 校验数据库底层绝无明文 API Key
        let raw_stored = db
            .get_setting(KEY_API_KEY_ENC)
            .expect("读取加密字段应成功")
            .expect("应存在加密字段");
        assert!(!raw_stored.contains("sk-paycast-super-secret"));

        let loaded = db.load_llm_config().expect("读取配置应成功");
        assert_eq!(loaded.api_key, "sk-paycast-super-secret");
        assert_eq!(loaded.daily_quota, 40);
    }
}
