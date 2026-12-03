//! 完成した動画のサムネイル画像の生成。

use std::ffi::OsString;
use std::path::Path;

/// 画面に表示する大きさ（幅）。完了画面の表示より大きければ十分
const THUMBNAIL_WIDTH: u32 = 640;

/// `video` の `at_secs` 秒の1コマを画像として `dest` へ書き出す ffmpeg の引数
/// （入出力と変換のみ。ログ等のグローバルオプションは実行側で付与する）。
///
/// HDR の映像は SDR への変換をしないため、色が淡く見えることがある
pub fn thumbnail_args(video: &Path, at_secs: f64, dest: &Path) -> Vec<OsString> {
    vec![
        // 入力の前に置くと、目的の位置まで復号せずに移動できるため速い
        "-ss".into(),
        at_secs.to_string().into(),
        "-i".into(),
        video.into(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale={THUMBNAIL_WIDTH}:-2").into(),
        dest.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn 指定した時刻の1コマを幅640pxの画像として書き出す引数を組み立てる() {
        let args: Vec<String> = thumbnail_args(Path::new("out.mkv"), 12.5, Path::new("thumb.png"))
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        // -ss を入力の前に置くと、目的の位置まで復号せずに移動できるため速い
        #[rustfmt::skip]
        let expected = [
            "-ss", "12.5", "-i", "out.mkv",
            "-frames:v", "1", "-vf", "scale=640:-2",
            "thumb.png",
        ];
        assert_eq!(args, expected);
    }
}
