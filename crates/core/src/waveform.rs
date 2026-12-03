//! 波形の表示用データ（区間ごとの振幅の最大値）を求める。

/// `samples_per_peak` 標本ごとの区間に分け、区間ごとに振幅の絶対値の最大を求める。
/// 末尾の端数の区間も1区間として含める
pub fn peaks(samples: &[f32], samples_per_peak: usize) -> Vec<f32> {
    samples
        .chunks(samples_per_peak)
        .map(|chunk| chunk.iter().fold(0.0_f32, |max, s| max.max(s.abs())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 区間ごとに振幅の絶対値の最大を求める() {
        let samples = [0.1, -0.5, 0.2, 0.3, -0.1, 0.0];

        assert_eq!(peaks(&samples, 3), vec![0.5, 0.3]);
    }

    #[test]
    fn 端数の区間も1区間として含める() {
        // 音声の末尾を表示から落とさないため
        let samples = [0.1, 0.2, 0.3, -0.9];

        assert_eq!(peaks(&samples, 3), vec![0.3, 0.9]);
    }

    #[test]
    fn 音声が無ければ空() {
        assert_eq!(peaks(&[], 3), Vec::<f32>::new());
    }
}
