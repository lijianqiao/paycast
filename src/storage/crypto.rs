//! 敏感配置加密层（零 unsafe，底层调用 `src/os/dpapi.rs`）。
//!
//! API Key 经 Windows DPAPI 加密后转为带前缀的 Base64 字符串存入 SQLite，严禁明文落盘或打印日志。

use anyhow::{Context, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

const DPAPI_PREFIX: &str = "dpapi:v1:";

/// 加密明文密钥为可安全写入 SQLite 的字符串（M4 设置页保存密钥时调用）
#[cfg(windows)]
#[allow(dead_code)]
pub fn encrypt_secret(plaintext: &str) -> Result<String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    let encrypted = crate::os::dpapi::protect(plaintext.as_bytes())?;
    Ok(format!("{DPAPI_PREFIX}{}", STANDARD.encode(encrypted)))
}

/// 解密 SQLite 中保存的密钥字符串
#[cfg(windows)]
pub fn decrypt_secret(stored: &str) -> Result<String> {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let encoded = trimmed
        .strip_prefix(DPAPI_PREFIX)
        .context("密钥密文缺少 dpapi:v1 前缀")?;
    let cipher = STANDARD
        .decode(encoded)
        .context("密钥密文 Base64 解码失败")?;
    let plain = crate::os::dpapi::unprotect(&cipher)?;
    String::from_utf8(plain).context("解密后的密钥不是合法 UTF-8")
}

#[cfg(not(windows))]
pub fn encrypt_secret(plaintext: &str) -> Result<String> {
    Ok(plaintext.to_string())
}

#[cfg(not(windows))]
pub fn decrypt_secret(stored: &str) -> Result<String> {
    Ok(stored.to_string())
}
