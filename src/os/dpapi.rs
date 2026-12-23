//! Windows 原生 DPAPI 加密/解密封装（所有 unsafe 严格收敛于 src/os/）。
//!
//! 用于将 API Key 等敏感配置绑定到当前 Windows 用户凭据后加密落盘。

use std::ffi::c_void;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::w;

/// 使用当前 Windows 用户凭据加密字节切片（M4 设置页保存密钥时调用）
#[allow(dead_code)]
pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>> {
    if plaintext.is_empty() {
        return Ok(Vec::new());
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plaintext.len() as u32,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: in_blob 指向有效只读内存；CryptProtectData 分配的 out_blob.pbData 在拷贝后由 LocalFree 释放。
    unsafe {
        CryptProtectData(
            &in_blob,
            w!("PayCastSecret"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .context("DPAPI CryptProtectData 加密失败")?;

        let result = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let vec = slice.to_vec();
            let _ = LocalFree(HLOCAL(out_blob.pbData as *mut c_void));
            vec
        };

        Ok(result)
    }
}

/// 使用当前 Windows 用户凭据解密 DPAPI 密文
pub fn unprotect(ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.is_empty() {
        return Ok(Vec::new());
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: in_blob 指向有效只读密文；CryptUnprotectData 分配的缓冲区在拷贝后立即由 LocalFree 释放。
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .context("DPAPI CryptUnprotectData 解密失败")?;

        let result = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let vec = slice.to_vec();
            let _ = LocalFree(HLOCAL(out_blob.pbData as *mut c_void));
            vec
        };

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_encrypts_and_decrypts() {
        let secret = b"sk-test-paycast-secret-key-2026";
        let cipher = protect(secret).expect("DPAPI 加密应成功");
        assert_ne!(cipher.as_slice(), secret);

        let plain = unprotect(&cipher).expect("DPAPI 解密应成功");
        assert_eq!(plain.as_slice(), secret);
    }
}
