//! 進捗の表示。
//!
//! 実際の進捗をそのまま表示すると、終盤で長く止まって見えるなど利用者の苛立ちにつながるため、
//! 序盤をゆっくり・終盤を速く進める補正をかけ、表示が後戻りしないようにする。

/// 補正の強さ。大きいほど序盤がゆっくりになる
const CURVE_EXPONENT: f64 = 1.8;

/// 実際の進捗（0.0〜1.0）を、表示用に補正する（序盤ゆっくり・終盤速く）。
pub fn perceived(actual: f64) -> f64 {
    actual.clamp(0.0, 1.0).powf(CURVE_EXPONENT)
}

/// 表示中の進捗。補正をかけ、後戻りしないようにする
#[derive(Debug, Default, Clone, Copy)]
pub struct ProgressDisplay {
    shown: f64,
}

impl ProgressDisplay {
    /// 実際の進捗を受け取り、表示する値（0.0〜1.0）を返す。
    /// 段階の切り替わり等で実際の値が下がっても、表示は前回の値を下回らない
    pub fn update(&mut self, actual: f64) -> f64 {
        self.shown = self.shown.max(perceived(actual));
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 補正後も0は0で1は1になる() {
        assert_eq!(perceived(0.0), 0.0);
        assert_eq!(perceived(1.0), 1.0);
    }

    #[test]
    fn 補正後の値は実際の進捗に対して単調に増える() {
        let values: Vec<f64> = (0..=100).map(|i| perceived(i as f64 / 100.0)).collect();

        assert!(values.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn 前半は実際の進捗より遅く進む() {
        assert!(perceived(0.5) < 0.5);
        assert!(perceived(0.2) < 0.2);
    }

    #[test]
    fn 範囲外の値は0から1に収める() {
        assert_eq!(perceived(-0.1), 0.0);
        assert_eq!(perceived(1.2), 1.0);
    }

    #[test]
    fn 表示は後戻りしない() {
        let mut display = ProgressDisplay::default();

        let first = display.update(0.6);
        let second = display.update(0.4);

        assert!(first > 0.0);
        assert_eq!(second, first);
    }
}
