//! 元動画の音声と音源の位置のズレを推定する（自動の位置合わせ）。
//!
//! 位相限定相関（GCC-PHAT）で、音色や音量が違っても同じ録音どうしなら鋭い山が
//! 立つようにする。音源が別の曲・別の演奏・キー違いなどで一致する位置を決めきれない
//! 場合は、誤った位置へ動かさないよう提案しない。

pub mod features;

use std::ops::{Range, RangeInclusive};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

/// 推定に使うサンプルレート。全体から大まかな位置を探すため低くする
pub const COARSE_SAMPLE_RATE: u32 = 2_000;

/// 2番目の候補を探す際に、最も一致する位置の近く（10ms）を除く幅
const PEAK_GUARD: i64 = COARSE_SAMPLE_RATE as i64 / 100;

/// 提案するのに必要な、最も一致する位置の際立ち（2番目の候補との比）
const MIN_PROMINENCE: f32 = 2.0;

/// 計算に使う FFT の長さの上限。長すぎる音声でメモリを使い果たさないようにする
/// （2kHz で元動画と音源の合計がおよそ70分まで）
const MAX_FFT_LEN: usize = 1 << 23;

/// 推定したズレ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alignment {
    /// 音源を遅らせる標本数（入力のサンプルレート基準。負なら早める）
    pub lag: i64,
    /// 最も一致する位置が、2番目の候補よりどれだけ際立っているか（倍率）
    pub prominence: f32,
}

/// 元動画の音声 `reference` に音源 `target` を重ねるには、音源を何標本遅らせればよいかを推定する。
///
/// 一致する位置が際立っていなければ（別の曲・繰り返しで位置を決めきれないなど）`None`
pub fn estimate_lag(reference: &[f32], target: &[f32]) -> Option<Alignment> {
    let correlation = gcc_phat(reference, target)?;
    let n = correlation.len() as i64;
    // 重なりのある遅れの範囲。負の遅れは FFT の結果の後ろ側に並ぶ
    let lags = -(target.len() as i64 - 1)..=(reference.len() as i64 - 1);
    let strength = |lag: i64| correlation[lag.rem_euclid(n) as usize];

    let best = lags
        .clone()
        .max_by(|&a, &b| strength(a).total_cmp(&strength(b)))?;
    let runner_up = lags
        .filter(|lag| (lag - best).abs() > PEAK_GUARD)
        .map(strength)
        .fold(0.0_f32, f32::max);
    let prominence = strength(best) / runner_up;
    (prominence >= MIN_PROMINENCE).then_some(Alignment {
        lag: best,
        prominence,
    })
}

/// 音声から切り出した区間。
#[derive(Debug, Clone, Copy)]
pub struct Segment<'a> {
    /// 元の音声での、区間の先頭の標本番号
    pub start: i64,
    pub samples: &'a [f32],
}

/// 切り出した区間どうしで、`candidates`（元の音声どうしでの遅れ）のうち最も一致する遅れを求める。
///
/// 大まかな推定の周辺だけを高いサンプルレートで詰めるためのもので、際立ちは問わない。
/// 候補の範囲で区間が重ならなければ `None`
pub fn refine_lag(
    reference: Segment,
    target: Segment,
    candidates: RangeInclusive<i64>,
) -> Option<i64> {
    let correlation = gcc_phat(reference.samples, target.samples)?;
    let n = correlation.len() as i64;
    // 区間どうしでの遅れは、元の音声どうしでの遅れから区間の先頭の差を引いたもの
    let shift = reference.start - target.start;
    let overlapping = -(target.samples.len() as i64 - 1)..=(reference.samples.len() as i64 - 1);
    let strength = |lag: i64| correlation[(lag - shift).rem_euclid(n) as usize];
    candidates
        .filter(|lag| overlapping.contains(&(lag - shift)))
        .max_by(|&a, &b| strength(a).total_cmp(&strength(b)))
}

/// 標本単位で詰めるのに使う区間を、大まかな推定のサンプルレートでの元動画の音声の範囲で選ぶ。
///
/// 元動画の音声と、`lag` だけ遅らせた音源（長さ `target_len`）が重なる範囲のうち、
/// 元動画の音声が最も大きい `window` 標本の区間を選ぶ（音が大きいほど位置の手がかりが多い）。
/// 重なる範囲が `window` より短ければ重なる範囲全体。重ならなければ `None`
pub fn pick_segment(
    reference: &[f32],
    target_len: usize,
    lag: i64,
    window: usize,
) -> Option<Range<usize>> {
    let overlap_start = lag.max(0);
    let overlap_end = (lag + target_len as i64).min(reference.len() as i64);
    if overlap_start >= overlap_end {
        return None;
    }
    let (start, end) = (overlap_start as usize, overlap_end as usize);
    if end - start <= window {
        return Some(start..end);
    }
    let energy =
        |from: usize| -> f32 { reference[from..from + window].iter().map(|s| s * s).sum() };
    // 区間の長さの1/4ずつずらして探す（標本ごとに調べるほどの精度は要らない）
    let step = (window / 4).max(1);
    let best = (start..=end - window)
        .step_by(step)
        .max_by(|&a, &b| energy(a).total_cmp(&energy(b)))?;
    Some(best..best + window)
}

/// 位相限定相関。添字 k が遅れ k（負の遅れは n + k）の一致の強さ（絶対値）。
/// どちらかが無音・空、または長すぎる場合は `None`
fn gcc_phat(reference: &[f32], target: &[f32]) -> Option<Vec<f32>> {
    let silent = |s: &[f32]| s.iter().all(|&v| v == 0.0);
    if silent(reference) || silent(target) {
        return None;
    }
    // 循環しないよう、両方の長さの和以上に0を詰める
    let n = (reference.len() + target.len()).next_power_of_two();
    if n > MAX_FFT_LEN {
        return None;
    }
    let mut planner = FftPlanner::<f32>::new();
    let forward = planner.plan_fft_forward(n);
    let spectrum = |signal: &[f32]| {
        let mut buffer = vec![Complex32::default(); n];
        for (b, &s) in buffer.iter_mut().zip(signal) {
            b.re = s;
        }
        forward.process(&mut buffer);
        buffer
    };
    let mut cross = spectrum(reference);
    let target_spectrum = spectrum(target);
    for (c, t) in cross.iter_mut().zip(&target_spectrum) {
        let product = *c * t.conj();
        let magnitude = product.norm();
        // 振幅をそろえて位相だけを比べる（音色の違いに左右されにくくする）
        *c = if magnitude > f32::MIN_POSITIVE {
            product / magnitude
        } else {
            Complex32::default()
        };
    }
    planner.plan_fft_inverse(n).process(&mut cross);
    // 位相が反転したミックスでも位置は合わせられるよう、絶対値で比べる
    Some(cross.iter().map(|c| c.re.abs()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 再現性のある疑似乱数の列（音楽の代わりの、周期性のない信号）
    fn noise(len: usize, seed: u64) -> Vec<f32> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((state >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
            })
            .collect()
    }

    /// 同じ録音の別ミックスを模して、音色（高域を削る）・音量を変え、別の雑音を混ぜる。
    /// 高域を削るフィルタは前後対称（位置をずらさない）で、どの周波数でも位相を反転させない
    fn remix(signal: &[f32]) -> Vec<f32> {
        let extra = noise(signal.len(), 99);
        let at = |i: isize| signal[i.clamp(0, signal.len() as isize - 1) as usize];
        (0..signal.len() as isize)
            .zip(extra)
            .map(|(i, e)| 0.5 * (0.25 * at(i - 1) + 0.5 * at(i) + 0.25 * at(i + 1)) + 0.05 * e)
            .collect()
    }

    #[test]
    fn 音源の中身が元動画より後ろにある分だけ遅らせる量を推定する() {
        let reference = noise(20_000, 1);
        // 音源は元動画の 300 標本目から始まる（音源の冒頭が欠けている）
        let target = remix(&reference[300..]);

        let alignment = estimate_lag(&reference, &target).unwrap();

        assert_eq!(alignment.lag, 300);
    }

    #[test]
    fn 音源の冒頭に元動画に無い部分があればその分だけ早める量を推定する() {
        let reference = noise(20_000, 1);
        // 音源の冒頭に 250 標本の無音がある
        let mut target = vec![0.0; 250];
        target.extend(remix(&reference));

        let alignment = estimate_lag(&reference, &target).unwrap();

        assert_eq!(alignment.lag, -250);
    }

    #[test]
    fn 無関係な音声どうしでは提案しない() {
        // 音源が元動画とまったく別の曲の場合
        let reference = noise(20_000, 1);
        let target = noise(20_000, 2);

        assert_eq!(estimate_lag(&reference, &target), None);
    }

    #[test]
    fn 同じテンポの別の演奏のように繰り返しだけが共通なら提案しない() {
        // 一定間隔のクリック（拍）だけが共通で、それ以外は別物の場合。
        // どの拍に合わせても同じように見えるため、位置を決めきれない
        let with_clicks = |len: usize, offset: usize, seed: u64| -> Vec<f32> {
            noise(len, seed)
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    0.3 * n
                        + if (i + offset).is_multiple_of(1_000) {
                            1.0
                        } else {
                            0.0
                        }
                })
                .collect()
        };
        let reference = with_clicks(20_000, 0, 1);
        let target = with_clicks(15_000, 300, 2);

        assert_eq!(estimate_lag(&reference, &target), None);
    }

    #[test]
    fn 音声が無ければ提案しない() {
        assert_eq!(estimate_lag(&[], &noise(100, 1)), None);
        assert_eq!(estimate_lag(&[0.0; 100], &noise(100, 1)), None);
    }

    #[test]
    fn 切り出した区間どうしから候補の範囲で最も一致する遅れを標本単位で求める() {
        // 大まかな推定（2kHz）は 48kHz で最大12標本ずれるため、その周辺だけを詰める
        let reference = noise(40_000, 1);
        let target = remix(&reference[300..]);
        let reference_segment = Segment {
            start: 10_000,
            samples: &reference[10_000..14_000],
        };
        let target_segment = Segment {
            start: 9_600,
            samples: &target[9_600..14_000],
        };

        let lag = refine_lag(reference_segment, target_segment, 290 - 48..=290 + 48);

        assert_eq!(lag, Some(300));
    }

    #[test]
    fn 候補の範囲で区間が重ならなければ詰められない() {
        let reference = noise(1_000, 1);
        let target = noise(1_000, 2);
        let reference_segment = Segment {
            start: 0,
            samples: &reference,
        };
        let target_segment = Segment {
            start: 5_000,
            samples: &target,
        };

        assert_eq!(
            refine_lag(reference_segment, target_segment, -10..=10),
            None
        );
    }

    /// 小さな音の中に、`loud` の範囲だけ大きな音がある音声
    fn quiet_with_loud(len: usize, loud: std::ops::Range<usize>) -> Vec<f32> {
        noise(len, 1)
            .iter()
            .enumerate()
            .map(|(i, &n)| if loud.contains(&i) { n } else { 0.01 * n })
            .collect()
    }

    #[test]
    fn 詰めるには重なる範囲のうち元動画の音声が最も大きい区間を使う() {
        // 音の大きい区間ほど、位置の手がかりが多いため
        let reference = quiet_with_loud(10_000, 6_000..8_000);

        assert_eq!(
            pick_segment(&reference, 10_000, 0, 2_000),
            Some(6_000..8_000)
        );
    }

    #[test]
    fn 音源を遅らせて重ならなくなる冒頭からは区間を選ばない() {
        let reference = quiet_with_loud(10_000, 0..2_000);

        let segment = pick_segment(&reference, 10_000, 5_000, 2_000).unwrap();

        assert!(segment.start >= 5_000, "{segment:?}");
    }

    #[test]
    fn 重なる範囲が区間の長さより短ければ重なる範囲全体を使う() {
        let reference = noise(10_000, 1);

        assert_eq!(
            pick_segment(&reference, 1_000, 3_000, 2_000),
            Some(3_000..4_000)
        );
    }

    #[test]
    fn 重ならなければ詰める区間は無い() {
        let reference = noise(10_000, 1);

        assert_eq!(pick_segment(&reference, 1_000, 20_000, 2_000), None);
        assert_eq!(pick_segment(&reference, 1_000, -1_000, 2_000), None);
    }
}
