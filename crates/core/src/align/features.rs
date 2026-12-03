//! キーが違っても変わらない特徴（音の出だし・和音の流れ）で、位置のズレを推定する。
//!
//! 波形の比較（GCC-PHAT）は、キーを変えた音源やカバーでは一致しない。音の出だしの時刻は
//! キーを変えても変わらず、和音の流れは移調 12 通りを試せば比べられる。
//! 10ms ごとの特徴で比べるため、精度は 1〜2ms 程度で標本単位にはならない。

use std::f32::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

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

/// 自信を持って提案できる際立ち（最も一致する位置が2番目の候補の何倍か）。
/// 試作では、同じ曲（キー違い・カバー含む）は 1.74〜2.09、別の曲は 1.35〜1.36 だった。
/// 実際の曲が1曲しか試せていないため仮の値で、試せる曲が増えたら見直す
pub const CONFIDENT_PROMINENCE: f32 = 1.6;
/// 2番目の候補を探す際に、最も一致する位置の近く（50ms）を除く幅（区間数）
const PEAK_GUARD_FRAMES: i64 = 5;

/// 特徴から推定したズレ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeatureAlignment {
    /// 音源を遅らせる区間数（10ms 単位。区間より細かい位置まで求める。負なら早める）
    pub lag_frames: f32,
    /// 最も一致する位置が、2番目の候補よりどれだけ際立っているか（倍率）
    pub prominence: f32,
    /// 音源が元動画より何半音高いか（-5〜+6）
    pub transpose: i32,
}

/// 元動画の音声の特徴 `reference` に音源の特徴 `target` を重ねるには、何区間遅らせればよいかを推定する。
///
/// 音の出だしで細かい位置を、和音の流れ（移調 12 通りのうち最も一致するもの）でどの小節かを
/// 決め、両方の手がかりを掛け合わせる。拍は曲どうしで似ていることが多く、音の出だしだけでは
/// 別の曲でも一致してしまうため。どちらかの音声が空・無音なら `None`
pub fn estimate(reference: &Features, target: &Features) -> Option<FeatureAlignment> {
    if reference.onset.is_empty() || target.onset.is_empty() {
        return None;
    }
    let correlator = Correlator::new(reference.onset.len(), target.onset.len());
    let onset = clue(&correlator.correlate(&[(
        &correlator.spectrum(&reference.onset),
        &correlator.spectrum(&target.onset),
    )]))?;

    // 和音の流れは音名ごとの列にして周波数変換しておき、移調 12 通りで組み合わせを変える
    let spectra = |chroma: &[[f32; 12]]| -> Vec<Vec<Complex32>> {
        (0..12)
            .map(|class| {
                let column: Vec<f32> = chroma.iter().map(|c| c[class]).collect();
                correlator.spectrum(&column)
            })
            .collect()
    };
    let reference_spectra = spectra(&reference.chroma);
    let target_spectra = spectra(&target.chroma);
    // 音源が k 半音高ければ、元動画の音名 p と音源の音名 p + k が対応する
    let (transpose, chroma) = (0..12)
        .map(|k| {
            let pairs: Vec<(&[Complex32], &[Complex32])> = (0..12)
                .map(|p| {
                    (
                        reference_spectra[p].as_slice(),
                        target_spectra[(p + k) % 12].as_slice(),
                    )
                })
                .collect();
            (k, correlator.correlate(&pairs))
        })
        .max_by(|a, b| max_of(&a.1).total_cmp(&max_of(&b.1)))?;
    let chroma = clue(&chroma)?;

    let combined: Vec<f32> = onset.iter().zip(&chroma).map(|(a, b)| a * b).collect();
    let (best, prominence) = peak(&combined)?;
    // 相関の添字 0 は、音源を (音源の区間数 - 1) だけ早めた位置
    let lag_frames = refine(&onset, best) - (target.onset.len() - 1) as f32;
    let transpose = if transpose > 6 {
        transpose as i32 - 12
    } else {
        transpose as i32
    };
    Some(FeatureAlignment {
        lag_frames,
        prominence,
        transpose,
    })
}

/// FFT による相互相関。同じ列の周波数変換を何度も計算しないよう、変換と掛け合わせを分ける
struct Correlator {
    len: usize,
    reference_len: usize,
    target_len: usize,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
}

impl Correlator {
    fn new(reference_len: usize, target_len: usize) -> Self {
        // 循環しないよう、両方の長さの和以上に0を詰める
        let len = (reference_len + target_len).next_power_of_two();
        let mut planner = FftPlanner::<f32>::new();
        Self {
            len,
            reference_len,
            target_len,
            forward: planner.plan_fft_forward(len),
            inverse: planner.plan_fft_inverse(len),
        }
    }

    fn spectrum(&self, signal: &[f32]) -> Vec<Complex32> {
        let mut buffer = vec![Complex32::default(); self.len];
        for (b, &s) in buffer.iter_mut().zip(signal) {
            b.re = s;
        }
        self.forward.process(&mut buffer);
        buffer
    }

    /// (元動画, 音源) の周波数変換の組ごとの相互相関を足し合わせる。
    /// 添字 `L + 音源の長さ - 1` が、音源を L 区間遅らせたときの `Σ 元動画[t] 音源[t - L]`
    fn correlate(&self, pairs: &[(&[Complex32], &[Complex32])]) -> Vec<f32> {
        let mut sum = vec![Complex32::default(); self.len];
        for (reference, target) in pairs {
            for ((s, r), t) in sum.iter_mut().zip(*reference).zip(*target) {
                *s += r * t.conj();
            }
        }
        self.inverse.process(&mut sum);
        (-(self.target_len as i64 - 1)..=(self.reference_len as i64 - 1))
            .map(|lag| sum[lag.rem_euclid(self.len as i64) as usize].re)
            .collect()
    }
}

fn max_of(values: &[f32]) -> f32 {
    values.iter().copied().fold(f32::MIN, f32::max)
}

/// 相関を手がかりの強さ（平均を 0、最大を 1。平均より下は 0）にする。手がかりが無ければ `None`
fn clue(correlation: &[f32]) -> Option<Vec<f32>> {
    let mean = correlation.iter().sum::<f32>() / correlation.len() as f32;
    let range = max_of(correlation) - mean;
    (range > f32::EPSILON).then(|| {
        correlation
            .iter()
            .map(|&v| ((v - mean) / range).max(0.0))
            .collect()
    })
}

/// 最も強い位置と、その際立ち（近く以外で2番目に強い位置との比）
fn peak(values: &[f32]) -> Option<(usize, f32)> {
    let best = (0..values.len()).max_by(|&a, &b| values[a].total_cmp(&values[b]))?;
    if values[best] <= 0.0 {
        return None;
    }
    let runner_up = (0..values.len())
        .filter(|&i| (i as i64 - best as i64).abs() > PEAK_GUARD_FRAMES)
        .map(|i| values[i])
        .fold(0.0f32, f32::max);
    Some((best, values[best] / runner_up.max(f32::MIN_POSITIVE)))
}

/// 前後の値から放物線を当てはめ、区間より細かい山の位置を求める
fn refine(values: &[f32], i: usize) -> f32 {
    if i == 0 || i + 1 >= values.len() {
        return i as f32;
    }
    let (left, center, right) = (values[i - 1], values[i], values[i + 1]);
    let curvature = left - 2.0 * center + right;
    if curvature.abs() <= f32::EPSILON {
        i as f32
    } else {
        i as f32 + 0.5 * (left - right) / curvature
    }
}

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
        // 先頭の区間は比べる前の区間が無く、先頭から鳴っているだけで大きな出だしに見えるため数えない
        flux.push(if frame == 0 { 0.0 } else { increase });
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
    fn ファイルの先頭から鳴っている音は音の出だしとして数えない() {
        // 曲の途中から切り出した音声のように先頭から鳴っていると、先頭の区間だけ前の区間が
        // 無いため大きな出だしに見える。元動画と音源の両方の先頭に山が立ち、別の音声どうしでも
        // 先頭どうしがそろう位置で一致してしまう
        let mut state = 3u32;
        let noise: Vec<f32> = (0..RATE * 2)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
            })
            .collect();

        let features = extract(&noise);

        let max = features.onset.iter().copied().fold(0.0f32, f32::max);
        assert!(features.onset[0] < max * 0.5, "{:?}", &features.onset[..5]);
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

    /// 試験用の曲の骨組みと演奏のしかた
    struct Take {
        /// 曲（コード進行とメロディ）を決める種
        song: u32,
        /// キー（半音）
        transpose: i32,
        /// 音色を変える（カバーを模す）
        cover: bool,
        /// 演奏の細部（揺れ・ドラムの強弱）を決める種
        performance: u32,
        /// 人の演奏の揺れ（秒）
        jitter: f32,
    }

    /// 120 BPM・4/4 で 30 小節（60 秒）の曲を、コード・ベース・メロディ・ドラムで作る。
    /// 実際の曲に近づけるため、ドラムはキック・スネア・ハイハットに分け、小節ごとに少し変える
    fn render(take: &Take) -> Vec<f32> {
        let mut song_rng = Lcg(take.song);
        let mut rng = Lcg(take.performance);
        let mut out = vec![0.0f32; RATE * 60];
        let chords: [[i32; 3]; 6] = [
            [0, 4, 7],
            [2, 5, 9],
            [4, 7, 11],
            [5, 9, 12],
            [7, 11, 14],
            [9, 12, 16],
        ];
        let harmonics: &[f32] = if take.cover {
            &[1.0, 0.0, 0.33, 0.0, 0.2]
        } else {
            &[1.0, 0.3, 0.1]
        };
        let midi = |m: i32| 440.0 * 2f32.powf((m + take.transpose - 69) as f32 / 12.0);
        for bar in 0..30 {
            let t0 = bar as f32 * 2.0;
            let at = |offset: f32, rng: &mut Lcg| t0 + offset + rng.signed() * take.jitter;
            let chord = chords[song_rng.below(6)];
            for &n in &chord {
                let start = at(0.0, &mut rng);
                add_note(&mut out, start, 2.0, midi(60 + n), 0.05, harmonics, 0.0);
            }
            for beat in 0..4 {
                let start = at(beat as f32 * 0.5, &mut rng);
                let root = midi(36 + chord[0]);
                add_note(&mut out, start, 0.45, root, 0.18, harmonics, 0.25);
            }
            // キックは1・3拍目（ときどき3拍目の裏にも）、スネアは2・4拍目、ハイハットは8分ごと
            for offset in [0.0, 1.0] {
                let start = at(offset, &mut rng);
                add_hit(&mut out, start, 0.6, 0.12, &mut rng);
            }
            if rng.unit() < 0.35 {
                let start = at(1.25, &mut rng);
                add_hit(&mut out, start, 0.5, 0.12, &mut rng);
            }
            for offset in [0.5, 1.5] {
                let start = at(offset, &mut rng);
                add_hit(&mut out, start, 0.3, 0.08, &mut rng);
            }
            for eighth in 0..8 {
                let start = at(eighth as f32 * 0.25, &mut rng);
                let amp = 0.05 + 0.04 * rng.unit();
                add_hit(&mut out, start, amp, 0.015, &mut rng);
            }
            for eighth in 0..8 {
                if song_rng.unit() < 0.65 {
                    let note = 72 + chord[song_rng.below(3)];
                    let start = at(eighth as f32 * 0.25, &mut rng);
                    add_note(&mut out, start, 0.24, midi(note), 0.09, harmonics, 0.4);
                }
            }
        }
        out
    }

    struct Lcg(u32);
    impl Lcg {
        fn unit(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / (1u32 << 24) as f32
        }
        fn signed(&mut self) -> f32 {
            self.unit() * 2.0 - 1.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.unit() * n as f32) as usize % n
        }
    }

    fn add_note(
        out: &mut [f32],
        at: f32,
        secs: f32,
        hz: f32,
        amp: f32,
        harmonics: &[f32],
        decay: f32,
    ) {
        let start = (at.max(0.0) * RATE as f32) as usize;
        for i in 0..(secs * RATE as f32) as usize {
            let Some(o) = out.get_mut(start + i) else {
                break;
            };
            let t = i as f32 / RATE as f32;
            let envelope = (t / 0.01).min(1.0) * if decay > 0.0 { (-t / decay).exp() } else { 1.0 };
            let wave: f32 = harmonics
                .iter()
                .enumerate()
                .map(|(h, a)| a * (2.0 * PI * hz * (h + 1) as f32 * t).sin())
                .sum();
            *o += amp * envelope * wave;
        }
    }

    /// 打楽器（`decay` 秒で減衰する雑音）
    fn add_hit(out: &mut [f32], at: f32, amp: f32, decay: f32, rng: &mut Lcg) {
        let start = (at.max(0.0) * RATE as f32) as usize;
        for i in 0..(decay * 4.0 * RATE as f32) as usize {
            let Some(o) = out.get_mut(start + i) else {
                break;
            };
            *o += amp * rng.signed() * (-(i as f32) / (RATE as f32 * decay)).exp();
        }
    }

    /// 先頭を `secs` 秒切り落とす（音源の冒頭が欠けている = 遅らせれば重なる）
    fn trim(samples: &[f32], secs: f32) -> Vec<f32> {
        samples[(secs * RATE as f32) as usize..].to_vec()
    }

    /// 先頭に `secs` 秒の無音を足す（音源の冒頭が長い = 早めれば重なる）
    fn pad(samples: &[f32], secs: f32) -> Vec<f32> {
        let mut out = vec![0.0; (secs * RATE as f32) as usize];
        out.extend_from_slice(samples);
        out
    }

    const ORIGINAL: Take = Take {
        song: 1,
        transpose: 0,
        cover: false,
        performance: 10,
        jitter: 0.0,
    };

    #[test]
    fn 同じ演奏のキーだけを変えた音源でも位置を推定できる() {
        let reference = extract(&render(&ORIGINAL));
        let shifted = Take {
            transpose: 3,
            ..ORIGINAL
        };
        // 音源は元動画の 1.5 秒目から始まる → 150 区間遅らせれば重なる
        let target = extract(&trim(&render(&shifted), 1.5));

        let alignment = estimate(&reference, &target).unwrap();

        assert!((alignment.lag_frames - 150.0).abs() <= 1.0, "{alignment:?}");
        assert_eq!(alignment.transpose, 3);
    }

    #[test]
    fn キーと音色が違い演奏も揺れるカバーでも位置を推定できる() {
        let reference = extract(&render(&ORIGINAL));
        let cover = Take {
            transpose: -2,
            cover: true,
            performance: 20,
            jitter: 0.008,
            ..ORIGINAL
        };
        // 音源の冒頭に 0.8 秒の無音がある → 80 区間早めれば重なる
        let target = extract(&pad(&render(&cover), 0.8));

        let alignment = estimate(&reference, &target).unwrap();

        assert!((alignment.lag_frames + 80.0).abs() <= 1.0, "{alignment:?}");
        assert_eq!(alignment.transpose, -2);
    }

    #[test]
    fn テンポが同じでも別の曲は_同じ曲より一致する位置が際立たない() {
        // 拍は曲どうしで似ているため、和音の流れが一致しない別の曲は際立ちが低くなる。
        // 「自信が低い」とみなす基準（CONFIDENT_PROMINENCE）は試験用の曲の作り方に
        // 左右されるため、ここでは確かめず、実際の曲で調整する
        let reference = extract(&render(&ORIGINAL));
        let same_song = Take {
            transpose: 3,
            ..ORIGINAL
        };
        let other_song = Take {
            song: 2,
            performance: 99,
            ..ORIGINAL
        };

        let same = estimate(&reference, &extract(&trim(&render(&same_song), 1.5))).unwrap();
        let other = estimate(&reference, &extract(&render(&other_song))).unwrap();

        assert!(other.prominence < same.prominence, "{other:?} / {same:?}");
    }

    #[test]
    fn 無音や空の音声では推定できない() {
        let reference = extract(&render(&ORIGINAL));

        assert!(estimate(&reference, &extract(&vec![0.0; RATE * 5])).is_none());
        assert!(estimate(&reference, &extract(&[])).is_none());
    }
}
