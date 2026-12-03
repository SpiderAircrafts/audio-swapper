//! 結合方式の決定と ffmpeg 引数の組み立て。

use std::ffi::OsString;
use std::path::PathBuf;

use crate::probe::{RECOMMENDED_SAMPLE_RATE, SourceVideo};

/// 利用者が指定する結合オプション。
#[derive(Debug, Clone, PartialEq)]
pub struct MuxOptions {
    /// 短辺 1440 未満の映像を 1440 へアップスケールするか（既定: しない）
    pub upscale: bool,
    /// YouTube の再生音量に合わせて音声を下げるか（既定: する）。
    /// 下げ幅は [`crate::loudness::normalization_gain_db`] で求める
    pub normalize: bool,
    /// 音源をずらす量（出力の 48kHz での標本数）。正で音源を遅らせ、負で早める（既定: 0）
    pub audio_offset_samples: i64,
}

impl Default for MuxOptions {
    fn default() -> Self {
        Self {
            upscale: false,
            normalize: true,
            audio_offset_samples: 0,
        }
    }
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
    /// 出力の長さ（秒）。音声はこの長さに切り捨て／無音補完する
    pub duration_secs: f64,
    /// 音声に掛けるゲイン（dB）。ラウドネス測定後に呼び出し側が設定する
    pub audio_gain_db: f64,
    /// 音源をずらす量（出力の 48kHz での標本数）
    pub audio_offset_samples: i64,
}

impl OutputPlan {
    /// 出力ファイルの拡張子
    pub fn extension(&self) -> &'static str {
        match self.video {
            VideoEncoding::Copy => "mkv",
            VideoEncoding::Dnxhr { .. } => "mov",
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
    OutputPlan {
        video,
        duration_secs: source.duration_secs,
        audio_gain_db: 0.0,
        audio_offset_samples: options.audio_offset_samples,
    }
}

/// 音源をずらすフィルタ。ずらす量は出力の標本数で持つため、先に出力の
/// サンプルレートへ変換してから標本単位でずらす（ずらさなければ何もしない）
pub(crate) fn audio_shift_filters(offset_samples: i64) -> Vec<String> {
    if offset_samples == 0 {
        return Vec::new();
    }
    let resample = format!("aresample={RECOMMENDED_SAMPLE_RATE}");
    if offset_samples > 0 {
        vec![resample, format!("adelay=delays={offset_samples}S:all=1")]
    } else {
        // 切り捨てた後の時刻を0から数え直し、続く切り捨て・無音補完の基準をずらさない
        vec![
            resample,
            format!("atrim=start_sample={}", offset_samples.unsigned_abs()),
            "asetpts=PTS-STARTPTS".into(),
        ]
    }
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
pub fn build_ffmpeg_args(paths: &MuxPaths, plan: &OutputPlan) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "-i".into(),
        paths.video.clone().into(),
        "-i".into(),
        paths.audio.clone().into(),
    ];
    let mut push = |items: &[&str]| args.extend(items.iter().map(OsString::from));

    // 映像・音声一体型ストリームへフォールバックした場合でも、元の音声は使わない
    push(&["-map", "0:v:0", "-map", "1:a:0"]);
    // 入力の印がそのまま引き継がれると、WAV の音声には既定の印が無いため、音声だけが既定で
    // ないトラックになる（プレーヤーが自動で選ばないことがある）。どちらも既定にする
    push(&["-disposition:v:0", "default", "-disposition:a:0", "default"]);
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
    match &plan.video {
        // MKV の中の PCM 音声は Windows 標準のメディアプレーヤーで鳴らないため、劣化しない
        // 圧縮の FLAC にする（復号した音は 24bit PCM と1ビットも違わない）。ffmpeg の版に
        // よって 32bit で書き出されないよう、24bit を明示する。音源をずらすと最初の区切りが
        // 1標本になり、それを区切りの大きさにされると FLAC の下限（16）を下回って失敗するため、
        // 区切りの大きさ（48kHz で標準の 4608）も明示する
        VideoEncoding::Copy => push(&[
            "-c:a",
            "flac",
            "-sample_fmt",
            "s32",
            "-bits_per_raw_sample",
            "24",
            "-frame_size",
            "4608",
        ]),
        // MOV と PCM の組み合わせは業務用でも標準的なため、PCM のままにする
        VideoEncoding::Dnxhr { .. } => push(&["-c:a", "pcm_s24le"]),
    }
    push(&["-ar", "48000"]);
    // -shortest を使わないのは、映像の書き出し終了で止めるため無劣化コピー時に
    // 音声が数十ミリ秒短くなるから。映像の長さを明示して正確に揃える
    let d = plan.duration_secs;
    let mut audio_filters = Vec::new();
    if plan.audio_gain_db != 0.0 {
        // 浮動小数点 PCM の 0dBFS 超えを、整数 PCM 化や無音補完より前に解消するため先頭に置く
        audio_filters.push(format!("volume={:.2}dB", plan.audio_gain_db));
    }
    audio_filters.extend(audio_shift_filters(plan.audio_offset_samples));
    audio_filters.push(format!("atrim=end={d},apad=whole_dur={d}"));
    push(&["-af", &audio_filters.join(",")]);
    args.push(paths.output.clone().into());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(width: u32, height: u32, bit_depth: u8) -> SourceVideo {
        SourceVideo {
            width,
            height,
            bit_depth,
            duration_secs: 10.0,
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
        MuxOptions {
            upscale: true,
            ..Default::default()
        }
    }

    #[test]
    fn アップスケール有効で短辺1440未満ならdnxhrでアップスケールしてmovに出力する() {
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        assert_eq!(
            plan.video,
            VideoEncoding::Dnxhr {
                profile: DnxhrProfile::Hq,
                scale: ScaleTo::Height(1440),
                color: ColorTags::default(),
            }
        );
        assert_eq!(plan.extension(), "mov");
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

    fn args_of(plan: &OutputPlan) -> Vec<String> {
        let paths = MuxPaths {
            video: "v.webm".into(),
            audio: "a.wav".into(),
            output: "out.mkv".into(),
        };
        build_ffmpeg_args(&paths, plan)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn 無劣化コピーでは映像をコピーし音声を48khz_24bitのflacで映像の長さに揃える() {
        // MKV の中の PCM 音声は Windows 標準のメディアプレーヤーで鳴らないため、劣化しない
        // 圧縮の FLAC にする（復号した音は 24bit PCM と1ビットも違わない）。ffmpeg の版に
        // よって 32bit で書き出されないよう、24bit を明示する。音源をずらすと最初の区切りが
        // 1標本になり、それを区切りの大きさにされると FLAC の下限（16）を下回って失敗するため、
        // 区切りの大きさ（48kHz で標準の 4608）も明示する
        let plan = plan_output(&source(2560, 1440, 8), &MuxOptions::default());

        let args = args_of(&plan);

        #[rustfmt::skip]
        let expected = [
            "-i", "v.webm", "-i", "a.wav",
            "-map", "0:v:0", "-map", "1:a:0",
            "-disposition:v:0", "default", "-disposition:a:0", "default",
            "-c:v", "copy",
            "-c:a", "flac", "-sample_fmt", "s32", "-bits_per_raw_sample", "24", "-frame_size", "4608",
            "-ar", "48000",
            "-af", "atrim=end=10,apad=whole_dur=10",
            "out.mkv",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn アップスケールでは音声を48khz_24bitのpcmのままmovに入れる() {
        // MOV と PCM の組み合わせは業務用でも標準的なため変えない
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        let args = args_of(&plan);

        assert!(
            contains_seq(&args, &["-c:a", "pcm_s24le", "-ar", "48000"]),
            "{args:?}"
        );
    }

    #[test]
    fn 映像と音声のどちらも既定のトラックにする() {
        // 入力の印がそのまま引き継がれると、WAV の音声には既定の印が無いため、音声だけが
        // 既定でないトラックになる（プレーヤーが自動で選ばないことがある）
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        let args = args_of(&plan);

        assert!(contains_seq(
            &args,
            &["-disposition:v:0", "default", "-disposition:a:0", "default"]
        ));
    }

    /// `args` に `window` が連続して含まれるか
    fn contains_seq(args: &[String], window: &[&str]) -> bool {
        args.windows(window.len()).any(|w| w == window)
    }

    #[test]
    fn 音声は映像の長さちょうどに切り捨てまたは無音で補う() {
        // -shortest は映像の書き出し終了で止めるため、無劣化コピー時に音声が
        // 数十ミリ秒短くなる。映像の長さを明示して atrim / apad で正確に揃える
        let video = SourceVideo {
            duration_secs: 213.5,
            ..source(2560, 1440, 8)
        };
        let plan = plan_output(&video, &MuxOptions::default());

        let args = args_of(&plan);

        assert!(contains_seq(
            &args,
            &["-af", "atrim=end=213.5,apad=whole_dur=213.5"]
        ));
        assert!(!args.contains(&"-shortest".to_string()));
    }

    #[test]
    fn dnxhr_hqでは高さ1440へlanczosで拡大し8bit_422で出力する() {
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        let args = args_of(&plan);

        assert!(contains_seq(&args, &["-vf", "scale=-2:1440:flags=lanczos"]));
        assert!(contains_seq(&args, &["-c:v", "dnxhd"]));
        assert!(contains_seq(&args, &["-profile:v", "dnxhr_hq"]));
        assert!(contains_seq(&args, &["-pix_fmt", "yuv422p"]));
        assert!(!args.contains(&"copy".to_string()));
    }

    #[test]
    fn 縦長10bitのdnxhr_hqxでは幅1440へ拡大し10bit_422で出力する() {
        let plan = plan_output(&source(1080, 1920, 10), &upscale());

        let args = args_of(&plan);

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

        let args = args_of(&plan);

        assert!(contains_seq(&args, &["-color_primaries", "bt2020"]));
        assert!(contains_seq(&args, &["-color_trc", "smpte2084"]));
        assert!(contains_seq(&args, &["-colorspace", "bt2020nc"]));
    }

    #[test]
    fn 色情報が不明なら色情報の指定を付けない() {
        let plan = plan_output(&source(1920, 1080, 8), &upscale());

        let args = args_of(&plan);

        assert!(!args.iter().any(|a| a.starts_with("-color")));
    }

    #[test]
    fn ノーマライズは既定で有効() {
        assert!(MuxOptions::default().normalize);
    }

    #[test]
    fn 音声ゲインがあれば切り捨て_無音補完の前に音量を下げる() {
        // 浮動小数点 PCM の 0dBFS 超えを、整数 PCM 化や無音補完より前に解消するため先頭に置く
        let mut plan = plan_output(&source(2560, 1440, 8), &MuxOptions::default());
        plan.audio_gain_db = -4.25;

        let args = args_of(&plan);

        assert!(contains_seq(
            &args,
            &["-af", "volume=-4.25dB,atrim=end=10,apad=whole_dur=10"]
        ));
    }

    fn with_offset(samples: i64) -> MuxOptions {
        MuxOptions {
            audio_offset_samples: samples,
            ..Default::default()
        }
    }

    #[test]
    fn 音源をずらす量は既定で0() {
        assert_eq!(MuxOptions::default().audio_offset_samples, 0);
    }

    #[test]
    fn 音源を遅らせる量があれば48khzにしてからその標本数の無音を先頭に足す() {
        // ずらす量は出力（48kHz）の標本数で持つため、先に 48kHz へ変換してから標本単位でずらす
        let plan = plan_output(&source(2560, 1440, 8), &with_offset(60_000));

        let args = args_of(&plan);

        assert!(contains_seq(
            &args,
            &[
                "-af",
                "aresample=48000,adelay=delays=60000S:all=1,atrim=end=10,apad=whole_dur=10"
            ]
        ));
    }

    #[test]
    fn 音源を早める量があれば48khzにしてから先頭をその標本数だけ切り捨てる() {
        // 切り捨てた後の時刻を0から数え直し、続く映像の長さでの切り捨て・無音補完をずらさない
        let plan = plan_output(&source(2560, 1440, 8), &with_offset(-480));

        let args = args_of(&plan);

        assert!(contains_seq(
            &args,
            &[
                "-af",
                "aresample=48000,atrim=start_sample=480,asetpts=PTS-STARTPTS,atrim=end=10,apad=whole_dur=10"
            ]
        ));
    }

    #[test]
    fn 音声ゲインと音源のずらしがあれば音量を下げてからずらす() {
        let mut plan = plan_output(&source(2560, 1440, 8), &with_offset(60_000));
        plan.audio_gain_db = -4.25;

        let args = args_of(&plan);

        assert!(contains_seq(
            &args,
            &[
                "-af",
                "volume=-4.25dB,aresample=48000,adelay=delays=60000S:all=1,atrim=end=10,apad=whole_dur=10"
            ]
        ));
    }
}
