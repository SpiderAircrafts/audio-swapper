//! 波形を画面に描く Path の命令へ変換する。

use std::fmt::Write;

/// 波形を描く列数の上限。画面の幅より細かく描いても見えないため
pub const MAX_COLUMNS: usize = 1_500;

/// 区間ごとの振幅の最大を `max` 列以下にまとめる（列ごとに、まとめた区間の最大を使う）。
pub fn columns(peaks: &[f32], max: usize) -> Vec<f32> {
    if peaks.len() <= max {
        return peaks.to_vec();
    }
    peaks
        .chunks(peaks.len().div_ceil(max))
        .map(|chunk| chunk.iter().copied().fold(0.0, f32::max))
        .collect()
}

/// 波形を、中央の線（y = 1）から上下対称の図形として描く Path の命令にする。
///
/// 座標は横 0〜1000・縦 0〜2 の表示域で、画面側で要素の大きさに合わせて伸縮させる。
/// 振幅が1を超える区間は1として描く
pub fn path_commands(peaks: &[f32]) -> String {
    if peaks.is_empty() {
        return "M 0 1 L 1000 1".into();
    }
    let width = 1000.0 / peaks.len() as f32;
    let points: Vec<(f32, f32)> = peaks
        .iter()
        .enumerate()
        .map(|(i, p)| ((i as f32 + 0.5) * width, p.clamp(0.0, 1.0)))
        .collect();
    let mut commands = String::from("M 0 1");
    for (x, p) in &points {
        let _ = write!(commands, " L {x:.1} {:.3}", 1.0 - p);
    }
    commands.push_str(" L 1000 1");
    for (x, p) in points.iter().rev() {
        let _ = write!(commands, " L {x:.1} {:.3}", 1.0 + p);
    }
    commands.push_str(" Z");
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 列数より区間が多ければまとめて列ごとの最大を使う() {
        // 画面の幅より細かく描いても見えないため、描く点を減らす
        assert_eq!(columns(&[0.5, 1.0, 0.25, 0.0], 2), vec![1.0, 0.25]);
        assert_eq!(columns(&[0.1, 0.2, 0.3, 0.4, 0.5], 2), vec![0.3, 0.5]);
    }

    #[test]
    fn 列数以下の区間ならそのまま使う() {
        assert_eq!(columns(&[0.5, 1.0], 4), vec![0.5, 1.0]);
    }

    #[test]
    fn 波形は中央の線から上下対称の図形として横1000_縦2の座標で描く() {
        // 画面側では表示域を 1000 x 2 にして、要素の大きさに合わせて伸縮させる
        assert_eq!(
            path_commands(&[1.0, 0.5]),
            "M 0 1 L 250.0 0.000 L 750.0 0.500 L 1000 1 L 750.0 1.500 L 250.0 2.000 Z"
        );
    }

    #[test]
    fn 振幅が1を超える区間は1として描く() {
        // 浮動小数点の音源は 0dBFS を超え得るが、表示の枠からははみ出させない
        assert_eq!(
            path_commands(&[1.5]),
            "M 0 1 L 500.0 0.000 L 1000 1 L 500.0 2.000 Z"
        );
    }

    #[test]
    fn 区間が無ければ中央の線だけを描く() {
        assert_eq!(path_commands(&[]), "M 0 1 L 1000 1");
    }
}
