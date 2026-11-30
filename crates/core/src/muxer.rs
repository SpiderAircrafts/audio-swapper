//! 結合方式の決定と ffmpeg 引数の組み立て。

use std::ffi::OsString;
use std::path::PathBuf;

use crate::duration::Adjustment;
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
        color: ColorTags,
    },
}

/// 出力に明示する色情報（ffmpeg の `-color_primaries` / `-color_trc` / `-colorspace`）。
/// 不明な項目は指定しない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColorTags {
    pub primaries: Option<String>,
    pub transfer: Option<String>,
    pub space: Option<String>,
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
            color: ColorTags {
                primaries: source.color_primaries.clone(),
                transfer: source.color_transfer.clone(),
                space: source.color_space.clone(),
            },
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

/// 結合に使うファイルのパス。
#[derive(Debug, Clone, PartialEq)]
pub struct MuxPaths {
    pub video: PathBuf,
    pub audio: PathBuf,
    pub output: PathBuf,
}

/// 映像と音声を結合する ffmpeg の引数（入出力とエンコード設定のみ。ログ・進捗系の
/// グローバルオプションは実行側で付与する）を組み立てる。
pub fn build_ffmpeg_args(
    paths: &MuxPaths,
    plan: &OutputPlan,
    adjustment: &Adjustment,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "-i".into(),
        paths.video.clone().into(),
        "-i".into(),
        paths.audio.clone().into(),
    ];
    let mut push = |items: &[&str]| args.extend(items.iter().map(OsString::from));

    // 映像・音声一体型ストリームへフォールバックした場合でも、元の音声は使わない
    push(&["-map", "0:v:0", "-map", "1:a:0"]);
    match &plan.video {
        VideoEncoding::Copy => push(&["-c:v", "copy"]),
        VideoEncoding::Dnxhr {
            profile,
            scale,
            color,
        } => {
            let scale_filter = match scale {
                ScaleTo::Height(h) => format!("scale=-2:{h}:flags=lanczos"),
                ScaleTo::Width(w) => format!("scale={w}:-2:flags=lanczos"),
            };
            let (profile_name, pix_fmt) = match profile {
                DnxhrProfile::Hq => ("dnxhr_hq", "yuv422p"),
                DnxhrProfile::Hqx => ("dnxhr_hqx", "yuv422p10le"),
            };
            push(&["-vf", &scale_filter, "-c:v", "dnxhd"]);
            push(&["-profile:v", profile_name, "-pix_fmt", pix_fmt]);
            // 再エンコードではストリームの色情報が失われ得るため、元映像の値を明示する
            for (flag, value) in [
                ("-color_primaries", &color.primaries),
                ("-color_trc", &color.transfer),
                ("-colorspace", &color.space),
            ] {
                if let Some(v) = value {
                    push(&[flag, v]);
                }
            }
        }
    }
    push(&["-c:a", "pcm_s24le", "-ar", "48000"]);
    if *adjustment == Adjustment::PadAudioToVideo {
        push(&["-af", "apad", "-shortest"]);
    }
    args.push(paths.output.clone().into());
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duration::Adjustment;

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
                color: ColorTags::default(),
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

    fn args_of(plan: &OutputPlan, adjustment: &Adjustment) -> Vec<String> {
        let paths = MuxPaths {
            video: "v.webm".into(),
            audio: "a.wav".into(),
            output: "out.mkv".into(),
        };
        build_ffmpeg_args(&paths, plan, adjustment)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn keep_audio() -> Adjustment {
        Adjustment::KeepFullAudio {
            video_shortfall_secs: 0.0,
        }
    }

    #[test]
    fn 無劣化コピーでは映像をコピーし音声を48khz_24bit_pcmにする() {
        let plan = plan_output(&source(2560, 1440, 8), &MuxOptions::default());

        let args = args_of(&plan, &keep_audio());

        #[rustfmt::skip]
        let expected = [
            "-i", "v.webm", "-i", "a.wav",
            "-map", "0:v:0", "-map", "1:a:0",
            "-c:v", "copy",
            "-c:a", "pcm_s24le", "-ar", "48000",
            "out.mkv",
        ];
        assert_eq!(args, expected);
    }

    /// `args` に `window` が連続して含まれるか
    fn contains_seq(args: &[String], window: &[&str]) -> bool {
        args.windows(window.len()).any(|w| w == window)
    }

    #[test]
    fn 映像の方が長ければ無音で補って映像の長さで終える() {
        let plan = plan_output(&source(2560, 1440, 8), &MuxOptions::default());

        let args = args_of(&plan, &Adjustment::PadAudioToVideo);

        assert!(contains_seq(&args, &["-af", "apad"]));
        assert!(args.contains(&"-shortest".to_string()));
        assert_eq!(args.last().unwrap(), "out.mkv");
    }

    #[test]
    fn 音声の方が長ければ切り詰めない() {
        let plan = plan_output(&source(2560, 1440, 8), &MuxOptions::default());

        let args = args_of(&plan, &keep_audio());

        assert!(!args.contains(&"-shortest".to_string()));
        assert!(!args.contains(&"apad".to_string()));
    }

    #[test]
    fn dnxhr_hqでは高さ1440へlanczosで拡大し8bit_422で出力する() {
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        let args = args_of(&plan, &keep_audio());

        assert!(contains_seq(&args, &["-vf", "scale=-2:1440:flags=lanczos"]));
        assert!(contains_seq(&args, &["-c:v", "dnxhd"]));
        assert!(contains_seq(&args, &["-profile:v", "dnxhr_hq"]));
        assert!(contains_seq(&args, &["-pix_fmt", "yuv422p"]));
        assert!(!args.contains(&"copy".to_string()));
    }

    #[test]
    fn 縦長10bitのdnxhr_hqxでは幅1440へ拡大し10bit_422で出力する() {
        let plan = plan_output(&source(1080, 1920, 10), &upscale());

        let args = args_of(&plan, &keep_audio());

        assert!(contains_seq(&args, &["-vf", "scale=1440:-2:flags=lanczos"]));
        assert!(contains_seq(&args, &["-profile:v", "dnxhr_hqx"]));
        assert!(contains_seq(&args, &["-pix_fmt", "yuv422p10le"]));
    }

    #[test]
    fn 再エンコード時は元映像の色情報を出力に引き継ぐ() {
        // HDR10 の色情報。引き継がないと再生側で SDR として誤解釈される
        let hdr = SourceVideo {
            color_primaries: Some("bt2020".to_string()),
            color_transfer: Some("smpte2084".to_string()),
            color_space: Some("bt2020nc".to_string()),
            ..source(1920, 1080, 10)
        };
        let plan = plan_output(&hdr, &upscale());

        let args = args_of(&plan, &keep_audio());

        assert!(contains_seq(&args, &["-color_primaries", "bt2020"]));
        assert!(contains_seq(&args, &["-color_trc", "smpte2084"]));
        assert!(contains_seq(&args, &["-colorspace", "bt2020nc"]));
    }

    #[test]
    fn 色情報が不明なら色情報の指定を付けない() {
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        let args = args_of(&plan, &keep_audio());

        assert!(!args.iter().any(|a| a.starts_with("-color")));
    }
}
