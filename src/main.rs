#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod game;
#[cfg(windows)]
mod os;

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

    // 2. 单实例互斥锁（Local\ 命名空间避免非管理员权限问题）
    let _single_instance = match os::single_instance::SingleInstanceGuard::acquire()? {
        Some(guard) => guard,
        None => {
            tracing::info!("检测到已有带薪甩竿实例在运行，本次启动自动退出");
            return Ok(());
        }
    };

    tracing::info!("带薪甩竿（PayCast）M1 桌面底座启动");
    os::layered_window::run_overlay_loop()
}

#[cfg(not(windows))]
fn main() -> Result<()> {
    init_logging();
    anyhow::bail!("带薪甩竿（PayCast）目前仅支持 Windows 桌面环境");
}
