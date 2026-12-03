//! キーが違っても変わらない特徴（音の出だし・和音の流れ）で、位置のズレを推定する。
//!
//! 波形の比較（GCC-PHAT）は、キーを変えた音源やカバーでは一致しない。音の出だしの時刻は
//! キーを変えても変わらず、和音の流れは移調 12 通りを試せば比べられる。
//! 10ms ごとの特徴で比べるため、精度は 1〜2ms 程度で標本単位にはならない。

use std::f32::consts::PI;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

/// 特徴を求めるために復号するサンプルレート
pub const FEATURE_SAMPLE_RATE: u32 = 12_000;
/// 特徴の1区間の長さ（標本数。10ms）
pub const HOP: usize = 120;
/// 周波数を調べる窓の長さ（約 170ms。和音の音名を見分けられる細かさ）
const FFT_LEN: usize = 2_048;
/// 音の出だしを際立たせるため、前後この区間数の平均を引く
const ONSET_MEAN_HALF_WIDTH: usize = 10;

/// 10ms ごとの特徴。
#[derive(Debug, Clone, Default)]
pub struct Features {
    /// 音の出だしの強さ（周波数ごとの音量の増え方の合計から、前後の平均を引いたもの）
    pub onset: Vec<f32>,
}

/// [`FEATURE_SAMPLE_RATE`] の音声から、10ms ごとの特徴を求める。
pub fn extract(samples: &[f32]) -> Features {
    let frames = if samples.len() >= FFT_LEN {
        (samples.len() - FFT_LEN) / HOP + 1
    } else {
        0
    };
    let window: Vec<f32> = (0..FFT_LEN)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / FFT_LEN as f32).cos())
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT_LEN);
    let mut buffer = vec![Complex32::default(); FFT_LEN];
    let mut previous = vec![0.0f32; FFT_LEN / 2];
    let mut flux = Vec::with_capacity(frames);
    for frame in 0..frames {
        let start = frame * HOP;
        for (b, (s, w)) in buffer
            .iter_mut()
            .zip(samples[start..start + FFT_LEN].iter().zip(&window))
        {
            *b = Complex32::new(s * w, 0.0);
        }
        fft.process(&mut buffer);
        let mut increase = 0.0;
        for (bin, value) in buffer[1..FFT_LEN / 2].iter().enumerate() {
            // 音量の差は対数で比べ、小さな音の出だしも拾う
            let level = (1.0 + 100.0 * value.norm()).ln();
            increase += (level - previous[bin + 1]).max(0.0);
            previous[bin + 1] = level;
        }
        flux.push(increase);
    }
    Features {
        onset: emphasize_onsets(&flux),
    }
}

/// 前後の平均より増えたところだけを残す（持続する音を除き、出だしだけにする）
fn emphasize_onsets(flux: &[f32]) -> Vec<f32> {
    (0..flux.len())
        .map(|t| {
            let lo = t.saturating_sub(ONSET_MEAN_HALF_WIDTH);
            let hi = (t + ONSET_MEAN_HALF_WIDTH + 1).min(flux.len());
            let mean = flux[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
            (flux[t] - mean).max(0.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = FEATURE_SAMPLE_RATE as usize;

    /// `at` 秒に短い雑音（打楽器の音の出だしの代わり）がある音声
    fn clicks(secs: f32, at: &[f32]) -> Vec<f32> {
        let mut samples = vec![0.0; (secs * RATE as f32) as usize];
        let mut state = 1u32;
        for &t in at {
            let start = (t * RATE as f32) as usize;
            for i in 0..RATE / 50 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                samples[start + i] += noise * (-(i as f32) / 40.0).exp();
            }
        }
        samples
    }

    /// 列の中で大きい順に `n` 個の山（周りより大きい区間）の位置
    fn top_peaks(values: &[f32], n: usize) -> Vec<usize> {
        let mut peaks: Vec<usize> = (1..values.len() - 1)
            .filter(|&i| values[i] > values[i - 1] && values[i] >= values[i + 1])
            .collect();
        peaks.sort_by(|&a, &b| values[b].total_cmp(&values[a]));
        peaks.truncate(n);
        peaks.sort();
        peaks
    }

    #[test]
    fn 音の出だしの列は10msごとで_音が鳴り始めたところに山が立つ() {
        let features = extract(&clicks(3.0, &[0.5, 1.3]));

        let peaks = top_peaks(&features.onset, 2);

        // 2つのクリックの間隔（0.8 秒 = 80 区間）だけ離れたところに山がある
        assert_eq!(peaks.len(), 2);
        assert!((79..=81).contains(&(peaks[1] - peaks[0])), "{peaks:?}");
    }

    #[test]
    fn 無音なら音の出だしは無い() {
        let features = extract(&vec![0.0; RATE * 2]);

        assert!(features.onset.iter().all(|&v| v == 0.0));
    }
}
