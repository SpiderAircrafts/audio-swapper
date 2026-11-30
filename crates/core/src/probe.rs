//! ffprobe による映像・音声ファイルの解析。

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
