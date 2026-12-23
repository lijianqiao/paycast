//! 零 Windows API 依赖的 8-bit 复古合成音效生成器。
//!
//! 实时合成极短的 16-bit PCM WAV 字节流（22050Hz 单声道），供 OS 层按需播放并立即释放，
//! 零外部音频解码器依赖、不常驻系统音量合成器。

const SAMPLE_RATE: u32 = 22_050;

/// 钓鱼 8-bit 音效类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundEffect {
    /// 咬钩双音提示
    Bite,
    /// 收杆成功欢快琶音
    Catch,
    /// 脱钩下滑音
    Escape,
}

/// 合成指定音效的完整内存 WAV 字节流
pub fn synthesize_wav(effect: SoundEffect) -> Vec<u8> {
    let samples = match effect {
        SoundEffect::Bite => {
            let mut s = square_tone(880.0, 75, 0.22);
            s.extend(silence(35));
            s.extend(square_tone(1174.66, 95, 0.24));
            s
        }
        SoundEffect::Catch => {
            let mut s = square_tone(523.25, 70, 0.20);
            s.extend(square_tone(659.25, 70, 0.20));
            s.extend(square_tone(783.99, 70, 0.22));
            s.extend(square_tone(1046.50, 140, 0.24));
            s
        }
        SoundEffect::Escape => glide_tone(440.0, 180.0, 220, 0.20),
    };

    encode_pcm16_wav(&samples)
}

fn silence(duration_ms: u32) -> Vec<i16> {
    let count = (SAMPLE_RATE * duration_ms / 1000) as usize;
    vec![0i16; count]
}

fn square_tone(freq_hz: f32, duration_ms: u32, volume: f32) -> Vec<i16> {
    let count = (SAMPLE_RATE * duration_ms / 1000) as usize;
    let mut out = Vec::with_capacity(count);
    let amp = (i16::MAX as f32 * volume.clamp(0.0, 0.8)) as i16;

    for i in 0..count {
        let t = i as f32 / SAMPLE_RATE as f32;
        // 尾部 20% 线性淡出避免爆音
        let env = if i > count * 4 / 5 {
            1.0 - (i - count * 4 / 5) as f32 / (count / 5).max(1) as f32
        } else {
            1.0
        };
        let wave = if (t * freq_hz * std::f32::consts::TAU).sin() >= 0.0 {
            1.0
        } else {
            -1.0
        };
        out.push((amp as f32 * wave * env) as i16);
    }
    out
}

fn glide_tone(start_hz: f32, end_hz: f32, duration_ms: u32, volume: f32) -> Vec<i16> {
    let count = (SAMPLE_RATE * duration_ms / 1000) as usize;
    let mut out = Vec::with_capacity(count);
    let amp = i16::MAX as f32 * volume.clamp(0.0, 0.8);
    let mut phase = 0.0f32;

    for i in 0..count {
        let ratio = i as f32 / count.max(1) as f32;
        let freq = start_hz + (end_hz - start_hz) * ratio;
        phase += std::f32::consts::TAU * freq / SAMPLE_RATE as f32;
        let env = 1.0 - ratio * 0.7;
        let wave = if phase.sin() >= 0.0 { 1.0 } else { -1.0 };
        out.push((amp * wave * env) as i16);
    }
    out
}

fn encode_pcm16_wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let riff_size = 36 + data_len;
    let byte_rate = SAMPLE_RATE * 2;

    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat = PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // NumChannels = 1
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // BlockAlign
    wav.extend_from_slice(&16u16.to_le_bytes()); // BitsPerSample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());

    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesized_wav_has_valid_riff_wave_header() {
        for effect in [SoundEffect::Bite, SoundEffect::Catch, SoundEffect::Escape] {
            let wav = synthesize_wav(effect);
            assert!(wav.len() > 44);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[36..40], b"data");
        }
    }
}
