#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod game;
mod llm;
#[cfg(windows)]
mod os;
mod storage;
#[cfg(windows)]
mod ui;

use anyhow::Result;
use tracing_subscriber::EnvFilter;

fn init_logging() {
    let filter =
        EnvFilter::try_from_env("PAYCAST_LOG").unwrap_or_else(|_| EnvFilter::new("paycast=info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .compact()
        .init();
}

#[cfg(windows)]
fn main() -> Result<()> {
    init_logging();

    // 1. 启用 Per-Monitor DPI Awareness V2，确保多屏异构 DPI 下坐标与缩放精准
    os::taskbar::enable_per_monitor_dpi_awareness();

    // 2. 按需图鉴/设置子进程模式（关闭窗口即退出进程，向 OS 100% 归还 Slint 内存）
    if std::env::args().any(|arg| arg == "--encyclopedia") {
        let _guard = match os::single_instance::SingleInstanceGuard::acquire_encyclopedia()? {
            Some(g) => g,
            None => {
                tracing::info!("图鉴与设置窗口已打开，忽略重复启动");
                return Ok(());
            }
        };
        return ui::encyclopedia::run_encyclopedia_window();
    }

    // 3. 常驻渔夫小窗主进程单实例锁（Local\ 命名空间）
    let _single_instance = match os::single_instance::SingleInstanceGuard::acquire()? {
        Some(guard) => guard,
        None => {
            tracing::info!("检测到已有带薪甩竿实例在运行，本次启动自动退出");
            return Ok(());
        }
    };

    // 4. 启动单线程 Tokio 后台运行时（SQLite WAL 持久化 + LLM 预生成缓冲池）
    let db_path = storage::db::default_db_path();
    let initial_settings = storage::db::PayCastDb::open(&db_path)
        .and_then(|db| db.load_app_settings())
        .unwrap_or_default();
    let backend = llm::pool::spawn_backend_runtime(db_path)?;

    tracing::info!("带薪甩竿（PayCast）启动完成");
    os::layered_window::run_overlay_loop(
        backend,
        initial_settings.muted,
        initial_settings.context_easter_egg,
    )
}

#[cfg(not(windows))]
fn main() -> Result<()> {
    init_logging();
    anyhow::bail!("带薪甩竿（PayCast）目前仅支持 Windows 桌面环境");
}
