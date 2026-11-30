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

/// ffprobe 出力の解析エラー。
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("ffprobe の出力を解析できません: {0}")]
    Json(#[from] serde_json::Error),
    #[error("映像ストリームが見つかりません")]
    NoVideoStream,
}

/// `ffprobe -print_format json -show_format -show_streams` の出力のうち使う項目。
#[derive(Debug, Deserialize)]
struct ProbeOutput {
    #[serde(default)]
    streams: Vec<ProbeStream>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

/// ffprobe の出力（JSON）から最初の映像ストリームの情報を取り出す。
pub fn parse_video_probe(json: &str) -> Result<SourceVideo, ProbeError> {
    let output: ProbeOutput = serde_json::from_str(json)?;
    let stream = output
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))
        .ok_or(ProbeError::NoVideoStream)?;
    Ok(SourceVideo {
        width: stream.width.unwrap_or(0),
        height: stream.height.unwrap_or(0),
        ..Default::default()
    })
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
}
