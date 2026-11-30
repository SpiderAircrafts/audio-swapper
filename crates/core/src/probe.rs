//! ffprobe による映像・音声ファイルの解析。

use serde::Deserialize;

/// 結合元となる映像ストリームの情報。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceVideo {
    pub width: u32,
    pub height: u32,
    /// 映像の長さ（秒）
    pub duration_secs: f64,
    /// 1サンプルあたりのビット深度（8 / 10 など）
    pub bit_depth: u8,
    /// 例: "bt709" / "bt2020"
    pub color_primaries: Option<String>,
    /// 例: "bt709" / "smpte2084"（PQ） / "arib-std-b67"（HLG）
    pub color_transfer: Option<String>,
    /// 例: "bt709" / "bt2020nc"
    pub color_space: Option<String>,
}

/// 差し替え用音声ファイルの情報。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceAudio {
    /// 例: "pcm_s24le" / "flac" / "mp3"
    pub codec: String,
    /// ffprobe の format_name（例: "wav" / "flac"）
    pub container: String,
    pub sample_rate: Option<u32>,
    /// 非可逆圧縮など、ビット深度を持たない形式では `None`
    pub bit_depth: Option<u8>,
    pub duration_secs: f64,
}

/// 差し替え用音声が推奨仕様（48kHz / 24bit リニア PCM）から外れていることの警告。
/// 処理は継続し、結合時に 48kHz / 24bit PCM へ変換する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioWarning {
    /// 非可逆圧縮（MP3 / AAC 等）。既に失われた音質は変換で戻らない
    Lossy { codec: String },
    /// 48kHz 以外。結合時にリサンプリングされる
    SampleRate { actual: u32 },
    /// 24bit 未満の可逆形式。24bit へ変換しても失われた階調は戻らない
    BitDepth { actual: u8 },
    /// 浮動小数点 PCM。0dBFS を超える部分は 24bit 整数への変換で音割れする恐れがある
    FloatSamples,
}

/// 推奨サンプルレート（Hz）
pub const RECOMMENDED_SAMPLE_RATE: u32 = 48_000;
/// 推奨ビット深度
pub const RECOMMENDED_BIT_DEPTH: u8 = 24;

/// 音質に影響する推奨仕様との差異を列挙する。
///
/// FLAC / AIFF 等の可逆形式は、推奨仕様と同じサンプルレート・ビット深度なら
/// 変換しても音質が変わらないため警告しない。
pub fn audio_warnings(audio: &SourceAudio) -> Vec<AudioWarning> {
    let mut warnings = Vec::new();
    if !is_lossless(&audio.codec) {
        warnings.push(AudioWarning::Lossy {
            codec: audio.codec.clone(),
        });
    }
    if let Some(rate) = audio.sample_rate
        && rate != RECOMMENDED_SAMPLE_RATE
    {
        warnings.push(AudioWarning::SampleRate { actual: rate });
    }
    if let Some(bits) = audio.bit_depth
        && bits < RECOMMENDED_BIT_DEPTH
    {
        warnings.push(AudioWarning::BitDepth { actual: bits });
    }
    if audio.codec.starts_with("pcm_f") {
        warnings.push(AudioWarning::FloatSamples);
    }
    warnings
}

/// 可逆（無劣化）の音声コーデックか。未知のコーデックは音質を保証できないため非可逆扱いにする
fn is_lossless(codec: &str) -> bool {
    codec.starts_with("pcm_")
        || matches!(
            codec,
            "flac" | "alac" | "wavpack" | "tta" | "ape" | "mlp" | "truehd"
        )
}

/// ffprobe 出力の解析エラー。
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("ffprobe の出力を解析できません: {0}")]
    Json(#[from] serde_json::Error),
    #[error("映像ストリームが見つかりません")]
    NoVideoStream,
    #[error("音声ストリームが見つかりません")]
    NoAudioStream,
    #[error("尺（duration）を取得できません")]
    UnknownDuration,
    #[error("映像の解像度を取得できません")]
    UnknownResolution,
}

/// `ffprobe -print_format json -show_format -show_streams` の出力のうち使う項目。
#[derive(Debug, Deserialize)]
struct ProbeOutput {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Debug, Deserialize)]
struct ProbeFormat {
    format_name: Option<String>,
    /// ffprobe は数値を文字列で返す（例: "2.000000"）
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
    pix_fmt: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    color_space: Option<String>,
    codec_name: Option<String>,
    sample_rate: Option<String>,
    bits_per_sample: Option<u8>,
    bits_per_raw_sample: Option<String>,
}

impl ProbeOutput {
    /// ストリームの尺。Matroska/WebM はストリーム単位の尺を持たないためフォーマットの尺で補う
    fn duration_of(&self, stream: &ProbeStream) -> Option<f64> {
        let format_duration = self.format.as_ref().and_then(|f| f.duration.as_deref());
        stream
            .duration
            .as_deref()
            .or(format_duration)
            .and_then(|d| d.parse().ok())
    }
}

/// ffprobe の出力（JSON）から最初の映像ストリームの情報を取り出す。
pub fn parse_video_probe(json: &str) -> Result<SourceVideo, ProbeError> {
    let output: ProbeOutput = serde_json::from_str(json)?;
    let stream = output
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))
        .ok_or(ProbeError::NoVideoStream)?;
    let (Some(width), Some(height)) = (stream.width, stream.height) else {
        return Err(ProbeError::UnknownResolution);
    };
    Ok(SourceVideo {
        width,
        height,
        // 尺は音声の切り捨て／無音補完の基準になるため、推測値で代替しない
        duration_secs: output
            .duration_of(stream)
            .ok_or(ProbeError::UnknownDuration)?,
        bit_depth: stream.pix_fmt.as_deref().map_or(8, bit_depth_of_pix_fmt),
        color_primaries: known(&stream.color_primaries),
        color_transfer: known(&stream.color_transfer),
        color_space: known(&stream.color_space),
    })
}

/// ffprobe の出力（JSON）から最初の音声ストリームの情報を取り出す。
pub fn parse_audio_probe(json: &str) -> Result<SourceAudio, ProbeError> {
    let output: ProbeOutput = serde_json::from_str(json)?;
    let stream = output
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"))
        .ok_or(ProbeError::NoAudioStream)?;
    Ok(SourceAudio {
        codec: stream.codec_name.clone().unwrap_or_default(),
        container: output
            .format
            .as_ref()
            .and_then(|f| f.format_name.clone())
            .unwrap_or_default(),
        sample_rate: stream.sample_rate.as_deref().and_then(|r| r.parse().ok()),
        bit_depth: audio_bit_depth(stream),
        duration_secs: output
            .duration_of(stream)
            .ok_or(ProbeError::UnknownDuration)?,
    })
}

/// 音声のビット深度。PCM は bits_per_sample、FLAC 等は bits_per_raw_sample に入り、
/// 非可逆圧縮はどちらも持たない（0 または欠落）
fn audio_bit_depth(stream: &ProbeStream) -> Option<u8> {
    let raw = stream
        .bits_per_raw_sample
        .as_deref()
        .and_then(|b| b.parse().ok());
    [stream.bits_per_sample, raw]
        .into_iter()
        .flatten()
        .find(|&b| b > 0)
}

/// ffprobe が未指定を表す "unknown" を `None` に揃える。
/// 色情報としての意味を持たないため、項目が欠落している場合と区別しない
fn known(value: &Option<String>) -> Option<String> {
    value.clone().filter(|v| v != "unknown")
}

/// ピクセルフォーマット名からビット深度を求める。
///
/// 8bit を超える形式は `yuv420p10le` / `p010le` のように末尾のエンディアン表記
/// （le / be）の直前にビット数が付くため、それを読む。付かないものは 8bit とみなす
fn bit_depth_of_pix_fmt(pix_fmt: &str) -> u8 {
    let Some(body) = pix_fmt
        .strip_suffix("le")
        .or_else(|| pix_fmt.strip_suffix("be"))
    else {
        return 8;
    };
    let digits_start = body
        .rfind(|c: char| !c.is_ascii_digit())
        .map_or(0, |i| i + 1);
    body[digits_start..].parse().unwrap_or(8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実際の `ffprobe -print_format json -show_format -show_streams` の出力
    /// （ファイルパスはファイル名のみに置換済み）
    const H264_8BIT: &str = include_str!("../tests/fixtures/ffprobe/h264_8bit.json");

    #[test]
    fn 映像ストリームの解像度を読み取る() {
        let video = parse_video_probe(H264_8BIT).unwrap();

        assert_eq!((video.width, video.height), (1280, 720));
    }

    const VP9_10BIT_HDR: &str = include_str!("../tests/fixtures/ffprobe/vp9_10bit_hdr.json");

    #[test]
    fn 尺はストリームのdurationを使う() {
        let video = parse_video_probe(H264_8BIT).unwrap();

        assert_eq!(video.duration_secs, 2.0);
    }

    #[test]
    fn ストリームにdurationが無ければフォーマットのdurationを使う() {
        // WebM（Matroska）はストリーム単位の duration を持たない
        let video = parse_video_probe(VP9_10BIT_HDR).unwrap();

        assert_eq!(video.duration_secs, 2.0);
    }

    #[test]
    fn 尺が分からなければエラーにする() {
        let json = r#"{"streams": [{"codec_type": "video", "width": 1920, "height": 1080}], "format": {}}"#;

        let result = parse_video_probe(json);

        assert!(matches!(result, Err(ProbeError::UnknownDuration)));
    }

    #[test]
    fn 映像ストリームが無ければエラーにする() {
        let pcm24 = include_str!("../tests/fixtures/ffprobe/pcm24_48k.json");

        let result = parse_video_probe(pcm24);

        assert!(matches!(result, Err(ProbeError::NoVideoStream)));
    }

    #[test]
    fn ビット深度をピクセルフォーマットから求める() {
        // VP9 等は bits_per_raw_sample を持たないため pix_fmt 名から判定する
        assert_eq!(parse_video_probe(H264_8BIT).unwrap().bit_depth, 8);
        assert_eq!(parse_video_probe(VP9_10BIT_HDR).unwrap().bit_depth, 10);
    }

    #[test]
    fn ピクセルフォーマット名の表記揺れからビット深度を求める() {
        assert_eq!(bit_depth_of_pix_fmt("yuv444p12le"), 12);
        // ハードウェアデコーダ由来のセミプレーナ形式
        assert_eq!(bit_depth_of_pix_fmt("p010le"), 10);
        // 末尾の数字がビット数ではない 8bit 形式
        assert_eq!(bit_depth_of_pix_fmt("nv12"), 8);
    }

    #[test]
    fn 色情報を読み取る() {
        let video = parse_video_probe(VP9_10BIT_HDR).unwrap();

        assert_eq!(video.color_primaries.as_deref(), Some("bt2020"));
        assert_eq!(video.color_transfer.as_deref(), Some("smpte2084"));
        assert_eq!(video.color_space.as_deref(), Some("bt2020nc"));
    }

    #[test]
    fn 色情報がunknownなら不明として扱う() {
        let json = r#"{
            "streams": [{
                "codec_type": "video", "width": 1920, "height": 1080, "duration": "1.0",
                "color_primaries": "unknown", "color_transfer": "unknown", "color_space": "unknown"
            }]
        }"#;

        let video = parse_video_probe(json).unwrap();

        assert_eq!(video.color_primaries, None);
        assert_eq!(video.color_transfer, None);
        assert_eq!(video.color_space, None);
    }

    #[test]
    fn 解像度が分からなければエラーにする() {
        let json = r#"{"streams": [{"codec_type": "video", "duration": "1.0"}]}"#;

        let result = parse_video_probe(json);

        assert!(matches!(result, Err(ProbeError::UnknownResolution)));
    }

    const PCM24_48K: &str = include_str!("../tests/fixtures/ffprobe/pcm24_48k.json");

    #[test]
    fn pcmのwavからコーデック_サンプルレート_ビット深度_尺を読み取る() {
        let audio = parse_audio_probe(PCM24_48K).unwrap();

        assert_eq!(
            audio,
            SourceAudio {
                codec: "pcm_s24le".to_string(),
                container: "wav".to_string(),
                sample_rate: Some(48000),
                bit_depth: Some(24),
                duration_secs: 3.0,
            }
        );
    }

    #[test]
    fn flacのビット深度はbits_per_raw_sampleから読み取る() {
        // FLAC は bits_per_sample が 0 で、実際のビット深度は bits_per_raw_sample に入る
        let flac = include_str!("../tests/fixtures/ffprobe/flac24_48k.json");

        let audio = parse_audio_probe(flac).unwrap();

        assert_eq!(audio.bit_depth, Some(24));
    }

    #[test]
    fn 非可逆圧縮ではビット深度を不明とする() {
        let mp3 = include_str!("../tests/fixtures/ffprobe/mp3_48k.json");

        let audio = parse_audio_probe(mp3).unwrap();

        assert_eq!(audio.bit_depth, None);
    }

    #[test]
    fn 音声ストリームが無ければエラーにする() {
        let result = parse_audio_probe(H264_8BIT);

        assert!(matches!(result, Err(ProbeError::NoAudioStream)));
    }

    #[test]
    fn 推奨形式の音声には警告を出さない() {
        let audio = parse_audio_probe(PCM24_48K).unwrap();

        assert_eq!(audio_warnings(&audio), vec![]);
    }

    #[test]
    fn 非可逆圧縮の音声には警告を出す() {
        let mp3 =
            parse_audio_probe(include_str!("../tests/fixtures/ffprobe/mp3_48k.json")).unwrap();

        assert_eq!(
            audio_warnings(&mp3),
            vec![AudioWarning::Lossy {
                codec: "mp3".to_string()
            }]
        );
    }

    #[test]
    fn 推奨と同じサンプルレートとビット深度の可逆圧縮には警告を出さない() {
        let flac =
            parse_audio_probe(include_str!("../tests/fixtures/ffprobe/flac24_48k.json")).unwrap();

        assert_eq!(audio_warnings(&flac), vec![]);
    }

    fn pcm(codec: &str, sample_rate: u32, bit_depth: u8) -> SourceAudio {
        SourceAudio {
            codec: codec.to_string(),
            container: "wav".to_string(),
            sample_rate: Some(sample_rate),
            bit_depth: Some(bit_depth),
            duration_secs: 3.0,
        }
    }

    #[test]
    fn サンプルレートが48khz以外なら警告を出す() {
        // 高い側（96kHz）も 48kHz へのリサンプリングが入るため対象
        for rate in [44100, 96000] {
            let audio = pcm("pcm_s24le", rate, 24);

            assert_eq!(
                audio_warnings(&audio),
                vec![AudioWarning::SampleRate { actual: rate }],
                "{rate}Hz"
            );
        }
    }

    #[test]
    fn 可逆形式で24bit未満なら警告を出す() {
        let pcm16 =
            parse_audio_probe(include_str!("../tests/fixtures/ffprobe/pcm16_44k.json")).unwrap();

        assert_eq!(
            audio_warnings(&pcm16),
            vec![
                AudioWarning::SampleRate { actual: 44100 },
                AudioWarning::BitDepth { actual: 16 },
            ]
        );
    }

    #[test]
    fn 浮動小数点pcmには警告を出す() {
        let f32 =
            parse_audio_probe(include_str!("../tests/fixtures/ffprobe/f32_48k.json")).unwrap();

        assert_eq!(audio_warnings(&f32), vec![AudioWarning::FloatSamples]);
    }
}
