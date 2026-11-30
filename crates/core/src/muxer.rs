//! 結合方式の決定と ffmpeg 引数の組み立て。

use crate::probe::SourceVideo;

/// 利用者が指定する結合オプション。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MuxOptions {
    /// 短辺 1440 未満の映像を 1440 へアップスケールするか（既定: しない）
    pub upscale: bool,
}

/// 映像ストリームの扱い。
#[derive(Debug, Clone, PartialEq)]
pub enum VideoEncoding {
    /// 無劣化コピー（`-c:v copy`）
    Copy,
}

/// 出力方針。
#[derive(Debug, Clone, PartialEq)]
pub struct OutputPlan {
    pub video: VideoEncoding,
}

impl OutputPlan {
    /// 出力ファイルの拡張子
    pub fn extension(&self) -> &'static str {
        "mkv"
    }
}

/// 元映像とオプションから出力方針を決める。
pub fn plan_output(source: &SourceVideo, options: &MuxOptions) -> OutputPlan {
    let _ = (source, options);
    OutputPlan {
        video: VideoEncoding::Copy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(width: u32, height: u32, bit_depth: u8) -> SourceVideo {
        SourceVideo {
            width,
            height,
            bit_depth,
            ..Default::default()
        }
    }

    #[test]
    fn アップスケール無効なら映像を無劣化コピーしてmkvに出力する() {
        let plan = plan_output(&source(1920, 1080, 8), &MuxOptions::default());

        assert_eq!(plan.video, VideoEncoding::Copy);
        assert_eq!(plan.extension(), "mkv");
    }
}
