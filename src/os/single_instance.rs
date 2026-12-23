//! 基于 Windows Named Mutex 的单实例互斥锁。
//!
//! 使用 `Local\` 命名空间，避免非管理员权限或受限会话下创建 `Global\` 内核对象失败。

use anyhow::{Context, Result};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{PCWSTR, w};

/// 单实例互斥锁守卫；Drop 时自动释放句柄
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// 获取常驻钓鱼小窗主进程单实例锁
    pub fn acquire() -> Result<Option<Self>> {
        Self::acquire_mutex(w!("Local\\PayCast_SingleInstance"))
    }

    /// 获取按需图鉴/设置窗口子进程单实例锁
    pub fn acquire_encyclopedia() -> Result<Option<Self>> {
        Self::acquire_mutex(w!("Local\\PayCast_Encyclopedia"))
    }

    fn acquire_mutex(name: PCWSTR) -> Result<Option<Self>> {
        // SAFETY: CreateMutexW 传入合法的空安全属性与静态 UTF-16 名称，
        // 紧随其后在同一线程读取 GetLastError 检查是否已存在同名互斥锁。
        unsafe {
            let handle = CreateMutexW(None, false, name).context("创建单实例互斥锁失败")?;

            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return Ok(None);
            }

            Ok(Some(Self { handle }))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: handle 由 CreateMutexW 创建且仅在 Drop 中关闭一次。
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}
