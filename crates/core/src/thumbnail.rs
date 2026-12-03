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

/// シアターブラーの画像で、サムネイルを縮める大きさ（16:9）。画面ではこの部分を動画に重ねる
pub const GLOW_INNER: (u32, u32) = (192, 108);
/// シアターブラーの画像で、サムネイルの周りに付ける透明な余白（上下左右とも同じ）。
/// 光が動画の外へ広がる幅になる
pub const GLOW_PAD: u32 = 96;

/// 完了画面で動画の周りに光をにじませる（シアターブラー）ための画像を、サムネイルから作る
/// ffmpeg の引数（入出力と変換のみ）。
///
/// サムネイルを縮め、周りに透明な余白を付けてから透明度ごとぼかすことで、光の端が背景へ
/// 自然に溶けるようにする。暗い映像でも光が見えるよう、色を少し鮮やかにし、光を濃くする
pub fn glow_args(thumbnail: &Path, dest: &Path) -> Vec<OsString> {
    let (w, h) = GLOW_INNER;
    let pad = GLOW_PAD;
    vec![
        "-i".into(),
        thumbnail.into(),
        "-vf".into(),
        format!(
            "scale={w}:{h},eq=saturation=1.4,format=rgba,pad={}:{}:{pad}:{pad}:color=black@0,gblur=sigma=28,colorchannelmixer=aa=1.8",
            w + pad * 2,
            h + pad * 2
        )
        .into(),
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

    #[test]
    fn シアターブラーの画像は縮めたサムネイルの周りに透明な余白を付けて透明度ごとぼかす() {
        // 透明度もぼかすことで、光の端が背景へ自然に溶ける
        let args: Vec<String> = glow_args(Path::new("thumb.png"), Path::new("glow.png"))
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-i", "thumb.png",
            "-vf", "scale=192:108,eq=saturation=1.4,format=rgba,pad=384:300:96:96:color=black@0,gblur=sigma=28,colorchannelmixer=aa=1.8",
            "glow.png",
        ];
        assert_eq!(args, expected);
    }
}
