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
    /// 1440p へアップスケールし DNxHR 中間コーデックで再エンコードする
    Dnxhr {
        profile: DnxhrProfile,
        scale: ScaleTo,
    },
}

/// DNxHR のプロファイル。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnxhrProfile {
    /// 8bit 4:2:2（`dnxhr_hq`）
    Hq,
    /// 10bit 4:2:2（`dnxhr_hqx`）
    Hqx,
}

/// アップスケール先。短辺を指定値に揃え、長辺はアスペクト比を保って決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleTo {
    /// 横長（正方形を含む）: 高さを揃える
    Height(u32),
    /// 縦長: 幅を揃える
    Width(u32),
}

/// アップスケール時に揃える短辺の長さ
pub const UPSCALE_SHORT_SIDE: u32 = 1440;

/// 出力方針。
#[derive(Debug, Clone, PartialEq)]
pub struct OutputPlan {
    pub video: VideoEncoding,
}

impl OutputPlan {
    /// 出力ファイルの拡張子
    pub fn extension(&self) -> &'static str {
        match self.video {
            VideoEncoding::Copy => "mkv",
            VideoEncoding::Dnxhr { .. } => "mxf",
        }
    }
}

/// 元映像とオプションから出力方針を決める。
pub fn plan_output(source: &SourceVideo, options: &MuxOptions) -> OutputPlan {
    let short_side = source.width.min(source.height);
    let video = if options.upscale && short_side < UPSCALE_SHORT_SIDE {
        let profile = if source.bit_depth > 8 {
            DnxhrProfile::Hqx
        } else {
            DnxhrProfile::Hq
        };
        VideoEncoding::Dnxhr {
            profile,
            scale: if source.width >= source.height {
                ScaleTo::Height(UPSCALE_SHORT_SIDE)
            } else {
                ScaleTo::Width(UPSCALE_SHORT_SIDE)
            },
        }
    } else {
        VideoEncoding::Copy
    };
    OutputPlan { video }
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

    fn upscale() -> MuxOptions {
        MuxOptions { upscale: true }
    }

    #[test]
    fn アップスケール有効で短辺1440未満ならdnxhrでアップスケールしてmxfに出力する() {
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        assert_eq!(
            plan.video,
            VideoEncoding::Dnxhr {
                profile: DnxhrProfile::Hq,
                scale: ScaleTo::Height(1440),
            }
        );
        assert_eq!(plan.extension(), "mxf");
    }

    #[test]
    fn アップスケール有効でも短辺1440以上なら無劣化コピーする() {
        let plan = plan_output(&source(2560, 1440, 8), &upscale());

        assert_eq!(plan.video, VideoEncoding::Copy);
    }

    #[test]
    fn 元映像が10bitならdnxhr_hqxを使う() {
        // HDR は 10bit のため、HDR 映像もこの経路で 8bit に落とさず扱える
        let plan = plan_output(&source(1920, 1080, 10), &upscale());

        assert!(matches!(
            plan.video,
            VideoEncoding::Dnxhr {
                profile: DnxhrProfile::Hqx,
                ..
            }
        ));
    }

    #[test]
    fn 縦長映像は幅を1440に揃える() {
        let plan = plan_output(&source(1080, 1920, 8), &upscale());

        assert!(matches!(
            plan.video,
            VideoEncoding::Dnxhr {
                scale: ScaleTo::Width(1440),
                ..
            }
        ));
    }
}
