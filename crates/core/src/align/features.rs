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
/// 和音の流れに数える周波数の範囲（ベースから旋律の基音まで）
const CHROMA_RANGE_HZ: std::ops::RangeInclusive<f32> = 80.0..=2_000.0;
/// 和音の流れに数える山の大きさの下限（その区間の最大に対する比）。雑音の細かな山を除く
const CHROMA_PEAK_FLOOR: f32 = 0.05;
/// これより小さい区間（音声全体の最大に対する比）は無音とみなし、和音の流れを 0 にする
const SILENCE_RATIO: f32 = 1e-5;

/// 10ms ごとの特徴。
#[derive(Debug, Clone, Default)]
pub struct Features {
    /// 音の出だしの強さ（周波数ごとの音量の増え方の合計から、前後の平均を引いたもの）
    pub onset: Vec<f32>,
    /// 和音の流れ（12 音名ごとの強さ。C=0 … B=11。区間ごとに大きさをそろえる）
    pub chroma: Vec<[f32; 12]>,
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
    let mut chroma = Vec::with_capacity(frames);
    let mut energy = Vec::with_capacity(frames);
    let classes = pitch_classes();
    let mut magnitudes = vec![0.0f32; FFT_LEN / 2];
    for frame in 0..frames {
        let start = frame * HOP;
        for (b, (s, w)) in buffer
            .iter_mut()
            .zip(samples[start..start + FFT_LEN].iter().zip(&window))
        {
            *b = Complex32::new(s * w, 0.0);
        }
        fft.process(&mut buffer);
        for (m, value) in magnitudes.iter_mut().zip(&buffer) {
            *m = value.norm();
        }
        let mut increase = 0.0;
        for bin in 1..FFT_LEN / 2 {
            // 音量の差は対数で比べ、小さな音の出だしも拾う
            let level = (1.0 + 100.0 * magnitudes[bin]).ln();
            increase += (level - previous[bin]).max(0.0);
            previous[bin] = level;
        }
        flux.push(increase);
        chroma.push(tonal_chroma(&magnitudes, &classes));
        energy.push(magnitudes.iter().map(|m| m * m).sum::<f32>());
    }
    Features {
        onset: emphasize_onsets(&flux),
        chroma: normalize_chroma(chroma, &energy),
    }
}

/// 周波数の区間ごとの音名（C=0 … B=11）。和音の流れに数えない区間は `None`
fn pitch_classes() -> Vec<Option<usize>> {
    let bin_hz = FEATURE_SAMPLE_RATE as f32 / FFT_LEN as f32;
    (0..FFT_LEN / 2)
        .map(|bin| {
            let hz = bin as f32 * bin_hz;
            CHROMA_RANGE_HZ.contains(&hz).then(|| {
                // A4（440Hz）が MIDI の 69。C を 0 にする
                ((12.0 * (hz / 440.0).log2()).round() as i32 + 69).rem_euclid(12) as usize
            })
        })
        .collect()
}

/// 音程のある成分（周りより大きい山）だけを音名ごとに数える。
/// ドラムや雑音のように全体に広がる成分まで数えると、どの音名も同じように増えてしまう
fn tonal_chroma(magnitudes: &[f32], classes: &[Option<usize>]) -> [f32; 12] {
    let floor = magnitudes.iter().copied().fold(0.0, f32::max) * CHROMA_PEAK_FLOOR;
    let mut chroma = [0.0f32; 12];
    for bin in 1..magnitudes.len() - 1 {
        let m = magnitudes[bin];
        if let Some(class) = classes[bin]
            && m > magnitudes[bin - 1]
            && m >= magnitudes[bin + 1]
            && m > floor
        {
            chroma[class] += m;
        }
    }
    chroma
}

/// 区間ごとに大きさをそろえ、音量の違いに左右されないようにする。無音に近い区間は 0 にする
fn normalize_chroma(chroma: Vec<[f32; 12]>, energy: &[f32]) -> Vec<[f32; 12]> {
    let loudest = energy.iter().copied().fold(0.0, f32::max);
    chroma
        .into_iter()
        .zip(energy)
        .map(|(c, &e)| {
            let norm = c.iter().map(|v| v * v).sum::<f32>().sqrt();
            if e <= loudest * SILENCE_RATIO || norm <= 0.0 {
                [0.0; 12]
            } else {
                c.map(|v| v / norm)
            }
        })
        .collect()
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

    /// `hz` の音（倍音を少し含む）が `secs` 秒続く音声
    fn tone(hz: f32, secs: f32) -> Vec<f32> {
        (0..(secs * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                (2.0 * PI * hz * t).sin() + 0.3 * (4.0 * PI * hz * t).sin()
            })
            .collect()
    }

    /// 最も強い音名（C=0 … B=11）
    fn strongest(chroma: &[f32; 12]) -> usize {
        (0..12)
            .max_by(|&a, &b| chroma[a].total_cmp(&chroma[b]))
            .unwrap()
    }

    #[test]
    fn 和音の流れは12音名ごとの強さで_鳴っている音の音名が最も強い() {
        // ラ（A4 = 440Hz）は音名 9、ド（C4）は音名 0
        let a4 = extract(&tone(440.0, 1.0));
        let c4 = extract(&tone(261.63, 1.0));

        assert!(a4.chroma.iter().all(|c| strongest(c) == 9));
        assert!(c4.chroma.iter().all(|c| strongest(c) == 0));
    }

    #[test]
    fn 和音の流れは雑音が混ざっても音程のある音の音名に集まる() {
        // ドラムや雑音のように全体に広がる成分まで数えると、どの音名も同じように増え、
        // キーの違いを見分けられなくなる
        let mut state = 7u32;
        let noisy: Vec<f32> = tone(440.0, 2.0)
            .into_iter()
            .map(|v| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                v + 0.3 * ((state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0)
            })
            .collect();

        let features = extract(&noisy);

        for c in &features.chroma {
            assert_eq!(strongest(c), 9);
            // 2番目に強い音名は、最も強い音名の半分に満たない
            let mut sorted = *c;
            sorted.sort_by(|a, b| b.total_cmp(a));
            assert!(sorted[1] < sorted[0] * 0.5, "{c:?}");
        }
    }

    #[test]
    fn 無音なら和音の流れは無い() {
        let features = extract(&vec![0.0; RATE * 2]);

        assert!(features.chroma.iter().flatten().all(|&v| v == 0.0));
    }
}
