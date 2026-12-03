//! 音声のラウドネス測定（ffmpeg の loudnorm フィルタ）と、ノーマライズ量の算出。

use std::ffi::OsString;
use std::path::Path;

use crate::muxer::audio_shift_filters;
use serde::Deserialize;

/// 測定したラウドネス。無音の場合は負の無限大になる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// 統合ラウドネス（LUFS）
    pub integrated_lufs: f64,
    /// トゥルーピーク（dBTP）
    pub true_peak_dbtp: f64,
}

/// ラウドネス測定結果の解析エラー。
#[derive(Debug, thiserror::Error)]
pub enum LoudnessError {
    #[error("ffmpeg の出力に loudnorm の測定結果が見つかりません")]
    MeasurementNotFound,
    #[error("loudnorm の測定結果を解析できません: {0}")]
    Json(#[from] serde_json::Error),
    #[error("loudnorm の測定値が数値ではありません: {0}")]
    InvalidNumber(String),
}

/// loudnorm が出力する JSON のうち使う項目。値はすべて文字列（"-inf" を含む）
#[derive(Debug, Deserialize)]
struct LoudnormJson {
    input_i: String,
    input_tp: String,
}

/// `loudnorm=print_format=json` を通した ffmpeg の標準エラー出力から測定値を取り出す。
pub fn parse_loudnorm_output(stderr: &str) -> Result<Loudness, LoudnessError> {
    // 測定結果の JSON は処理終了時に出力され、それより後のログ（出力サマリ）は波括弧を含まない。
    // 入力ファイルのメタデータ等は JSON より前に出るため、最後の '{' を起点にする
    let start = stderr
        .rfind('{')
        .ok_or(LoudnessError::MeasurementNotFound)?;
    let end = stderr[start..]
        .find('}')
        .map(|i| start + i + 1)
        .ok_or(LoudnessError::MeasurementNotFound)?;
    let json: LoudnormJson = serde_json::from_str(&stderr[start..end])?;
    Ok(Loudness {
        integrated_lufs: parse_db(&json.input_i)?,
        true_peak_dbtp: parse_db(&json.input_tp)?,
    })
}

/// ラウドネスを測定する ffmpeg の引数（入出力とフィルタのみ）を組み立てる。
///
/// 測定結果は info レベルのログとして標準エラー出力に書かれるため、実行側は
/// ログレベルを info 未満に絞ってはならない。
/// 出力される範囲だけを測るため、結合時と同じく音源をずらしてから映像の長さで切る。
pub fn build_measure_args(
    audio: &Path,
    video_duration_secs: f64,
    audio_offset_samples: i64,
) -> Vec<OsString> {
    let d = video_duration_secs;
    let mut filters = audio_shift_filters(audio_offset_samples);
    filters.push(format!("atrim=end={d},loudnorm=print_format=json"));
    vec![
        "-i".into(),
        audio.into(),
        "-af".into(),
        filters.join(",").into(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

/// YouTube の再生時ノーマライズの目安とされる統合ラウドネス（LUFS）
pub const TARGET_INTEGRATED_LUFS: f64 = -14.0;
/// ノーマライズ後に許容するトゥルーピークの上限（dBTP）
pub const MAX_TRUE_PEAK_DBTP: f64 = -1.0;

/// ノーマライズで音声に掛けるゲイン（dB、0 以下）を求める。
///
/// 統合ラウドネスとトゥルーピークのどちらかが上限を超えていれば、両方が上限内に
/// 収まるまで全体を一律に下げる。リミッター等を使わないためダイナミクスは変わらない
pub fn normalization_gain_db(measured: Loudness) -> f64 {
    let for_loudness = TARGET_INTEGRATED_LUFS - measured.integrated_lufs;
    let for_peak = MAX_TRUE_PEAK_DBTP - measured.true_peak_dbtp;
    for_loudness.min(for_peak).min(0.0)
}

fn parse_db(value: &str) -> Result<f64, LoudnessError> {
    value
        .parse()
        .map_err(|_| LoudnessError::InvalidNumber(value.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 実際の `ffmpeg -af loudnorm=print_format=json -f null -` の標準エラー出力末尾
    const MEASURED: &str = r#"      encoder         : Lavc63.29.100 pcm_s16le
[Parsed_loudnorm_1 @ 000001f01bea92c0] 
{
	"input_i" : "-13.75",
	"input_tp" : "-10.06",
	"input_lra" : "0.00",
	"input_thresh" : "-23.75",
	"output_i" : "-24.05",
	"output_tp" : "-20.31",
	"output_lra" : "0.00",
	"output_thresh" : "-34.05",
	"normalization_type" : "linear",
	"target_offset" : "0.05"
}
[out#0/null @ 000001f019f47c00] video:0KiB audio:750KiB subtitle:0KiB other streams:0KiB global headers:0KiB muxing overhead: unknown
size=N/A time=00:00:02.00 bitrate=N/A speed= 148x elapsed=0:00:00.01
"#;

    #[test]
    fn loudnormの出力から統合ラウドネスとトゥルーピークを読み取る() {
        let measured = parse_loudnorm_output(MEASURED).unwrap();

        assert_eq!(
            measured,
            Loudness {
                integrated_lufs: -13.75,
                true_peak_dbtp: -10.06,
            }
        );
    }

    #[test]
    fn 無音は負の無限大として読み取る() {
        let silence = r#"[Parsed_loudnorm_1 @ 00000193ca12d300]
{
	"input_i" : "-inf",
	"input_tp" : "-inf",
	"input_lra" : "0.00",
	"input_thresh" : "-70.00"
}"#;

        let measured = parse_loudnorm_output(silence).unwrap();

        assert_eq!(measured.integrated_lufs, f64::NEG_INFINITY);
        assert_eq!(measured.true_peak_dbtp, f64::NEG_INFINITY);
    }

    #[test]
    fn 測定結果が無ければエラーにする() {
        let result = parse_loudnorm_output(
            "a.wav: No such file or directory
",
        );

        assert!(matches!(result, Err(LoudnessError::MeasurementNotFound)));
    }

    fn loudness(integrated_lufs: f64, true_peak_dbtp: f64) -> Loudness {
        Loudness {
            integrated_lufs,
            true_peak_dbtp,
        }
    }

    #[test]
    fn マイナス14lufsより大きければマイナス14lufsまで下げる() {
        let gain = normalization_gain_db(loudness(-10.0, -20.0));

        assert_eq!(gain, -4.0);
    }

    #[test]
    fn 小さい音声は持ち上げない() {
        // YouTube は小さい音声を持ち上げないため、それに合わせて下げる方向のみとする
        let gain = normalization_gain_db(loudness(-20.0, -5.0));

        assert_eq!(gain, 0.0);
    }

    #[test]
    fn トゥルーピークがマイナス1dbtpを超えればマイナス1dbtpまで下げる() {
        // 浮動小数点 PCM で 0dBFS を超えていても、整数 PCM 化の前に下げて音割れを防ぐ
        let gain = normalization_gain_db(loudness(-20.0, 3.0));

        assert_eq!(gain, -4.0);
    }

    #[test]
    fn ラウドネスとピークの両方が超えていれば下げ幅の大きい方を採る() {
        assert_eq!(normalization_gain_db(loudness(-10.0, 2.0)), -4.0);
        assert_eq!(normalization_gain_db(loudness(-13.0, 3.0)), -4.0);
    }

    #[test]
    fn 無音なら何もしない() {
        let gain = normalization_gain_db(loudness(f64::NEG_INFINITY, f64::NEG_INFINITY));

        assert_eq!(gain, 0.0);
    }

    #[test]
    fn 測定は映像の長さで切った範囲の音声に対して行う() {
        // 実際に出力される（映像の長さで切った）範囲だけを測る
        let args: Vec<String> = build_measure_args(Path::new("a.wav"), 213.5, 0)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-i", "a.wav",
            "-af", "atrim=end=213.5,loudnorm=print_format=json",
            "-f", "null", "-",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 音源をずらす場合はずらした後の映像の長さの範囲を測る() {
        // 出力される範囲だけを測るため、結合時と同じずらし方をしてから切る
        let args: Vec<String> = build_measure_args(Path::new("a.wav"), 213.5, 60_000)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            args[3],
            "aresample=48000,adelay=delays=60000S:all=1,atrim=end=213.5,loudnorm=print_format=json"
        );
    }
}
