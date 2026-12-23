//! 无痕按需 Win32 音效播放（基于 `PlaySoundW(SND_MEMORY | SND_ASYNC)`）。
//!
//! 播放极短内存 WAV 后即自动结束，不维持常驻音频流，避免暴露在 Windows 音量合成器中；
//! 老板键隐身或静音时通过 `SND_PURGE` 毫秒级打断静音。

use std::sync::Mutex;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, SND_PURGE};
use windows::core::PCWSTR;

use crate::game::audio::{SoundEffect, synthesize_wav};

/// 保持当前正在异步播放的 WAV 内存缓冲区存活，防止悬空指针
static ACTIVE_WAV_BUFFER: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// 按需异步播放 8-bit 音效（静音模式下直接忽略）
pub fn play_effect(effect: SoundEffect, muted: bool) {
    if muted {
        return;
    }

    let wav = synthesize_wav(effect);
    let Ok(mut guard) = ACTIVE_WAV_BUFFER.lock() else {
        return;
    };

    // 先停止上一条可能仍在播放的短音效，再替换为新缓冲区
    // SAFETY: 传入 None + SND_PURGE 立即停止当前进程正在播放的 PlaySound 音频。
    unsafe {
        let _ = PlaySoundW(None, None, SND_PURGE);
    }

    *guard = Some(wav);
    if let Some(buf) = guard.as_ref() {
        // SAFETY: buf 存储在全局静态 ACTIVE_WAV_BUFFER 中，直到下次调用前先 SND_PURGE 再替换，
        // 确保异步播放期间指针始终有效。
        unsafe {
            let _ = PlaySoundW(
                PCWSTR(buf.as_ptr() as *const u16),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }
}

/// 老板键隐身或切换静音时立即打断所有音效并释放缓冲区
pub fn stop_all() {
    // SAFETY: SND_PURGE 立即静音并解除对内存缓冲区的引用。
    unsafe {
        let _ = PlaySoundW(None, None, SND_PURGE);
    }
    if let Ok(mut guard) = ACTIVE_WAV_BUFFER.lock() {
        *guard = None;
    }
}
