//! 画面に表示する文字列の組み立て。
//!
//! 日本語の文言は翻訳ファイル（translations/）に置き、ここでは数値の書式と、
//! どの文言を出すか（段階の種類）だけを決める。

use audio_swapper_service::{AudioPreview, JobEvent, JobWarning, ToolsEvent, VideoPreview};

/// 長さ（秒）を `mm:ss`（1時間以上は `h:mm:ss`）で表す。秒未満は切り捨てる
pub fn duration(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// 大きさ（バイト）を `MB` / `GB`（10進）で表す
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.2}GB", mb / 1000.0)
    } else {
        format!("{mb:.2}MB")
    }
}

/// 項目の区切り
pub const SEPARATOR: &str = " · ";

/// 動画の情報（チャンネル・長さ・解像度・fps）を1行にまとめる。分からない項目は省く
pub fn video_meta(video: &VideoPreview) -> String {
    let resolution = match (video.width, video.height) {
        (Some(w), Some(h)) => Some(format!("{w}×{h}")),
        _ => None,
    };
    let fps = video.fps.map(|fps| {
        if fps.fract() == 0.0 {
            format!("{fps:.0}fps")
        } else {
            format!("{fps}fps")
        }
    });
    [
        video.channel.clone(),
        video.duration_secs.map(duration),
        resolution,
        fps,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(SEPARATOR)
}

/// 音源の情報（長さ・大きさ）を1行にまとめる
pub fn audio_meta(audio: &AudioPreview) -> String {
    [duration(audio.duration_secs), size(audio.size_bytes)].join(SEPARATOR)
}

/// 準備中・作成中の画面に表示する段階。文言そのものは翻訳ファイルに置き、
/// 画面側（`Messages`）で段階に応じた文言を引く
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    ToolsChecking,
    ToolsDownloading { name: String },
    FetchingInfo,
    Downloading,
    Analyzing,
    MeasuringLoudness,
    Muxing,
}

/// 作成中の通知が示す段階。段階を表さない通知（警告など）では `None`
pub fn job_status(event: &JobEvent) -> Option<Status> {
    match event {
        JobEvent::FetchingInfo => Some(Status::FetchingInfo),
        JobEvent::Downloading { .. } => Some(Status::Downloading),
        JobEvent::Analyzing => Some(Status::Analyzing),
        JobEvent::MeasuringLoudness => Some(Status::MeasuringLoudness),
        JobEvent::Muxing { .. } => Some(Status::Muxing),
        JobEvent::VideoSelected(_) | JobEvent::Warning(_) => None,
    }
}

/// 準備中の通知が示す段階。段階を表さない通知では `None`
pub fn tools_status(event: &ToolsEvent) -> Option<Status> {
    match event {
        ToolsEvent::Checking => Some(Status::ToolsChecking),
        ToolsEvent::Downloading { name } => Some(Status::ToolsDownloading { name: name.clone() }),
        ToolsEvent::Planned { .. } | ToolsEvent::Progress { .. } => None,
    }
}

/// 処理中の警告をトーストで知らせるか。音源の形式の警告は解析した時点で音源カードに
/// 出しているため重ねて出さず、処理を始めてから分かる映像の警告だけを知らせる
pub fn is_toast_warning(warning: &JobWarning) -> bool {
    matches!(warning, JobWarning::MuxedFallback)
}

/// ノーマライズを外せない音源か。浮動小数点の音源は 0dBFS を超え得るため、24bit への変換で
/// 音割れしないよう必ず音量を下げる
pub fn requires_normalize(audio: &AudioPreview) -> bool {
    audio
        .warnings
        .iter()
        .any(|w| matches!(w, JobWarning::FloatSamples { .. }))
}

/// 音源をずらす量（標本数）を、3桁ごとに区切って表す。遅らせる（正の）場合は "+" を付ける
pub fn signed_samples(samples: i64) -> String {
    let digits = samples.unsigned_abs().to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = match samples.signum() {
        1 => "+",
        -1 => "-",
        _ => "",
    };
    format!("{sign}{grouped}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 長さを分と秒で表す() {
        assert_eq!(duration(38.0), "00:38");
        assert_eq!(duration(314.4), "05:14");
    }

    #[test]
    fn 一時間以上の長さは時も表す() {
        assert_eq!(duration(3725.0), "1:02:05");
    }

    #[test]
    fn 大きさをメガバイトかギガバイトで表す() {
        assert_eq!(size(8_420_000), "8.42MB");
        assert_eq!(size(1_234_000_000), "1.23GB");
        assert_eq!(size(512_000), "0.51MB");
    }

    fn video() -> VideoPreview {
        VideoPreview {
            title: "Shibuya Neon Rain".into(),
            channel: Some("Tokyo Motion".into()),
            duration_secs: Some(38.0),
            width: Some(1920),
            height: Some(1080),
            fps: Some(60.0),
            thumbnail: None,
        }
    }

    #[test]
    fn 動画の情報をチャンネル_長さ_解像度_fpsの順に並べる() {
        assert_eq!(
            video_meta(&video()),
            "Tokyo Motion · 00:38 · 1920×1080 · 60fps"
        );
    }

    #[test]
    fn 分からない項目は省き_fpsの端数は残す() {
        let preview = VideoPreview {
            channel: None,
            fps: Some(29.97),
            width: None,
            ..video()
        };

        assert_eq!(video_meta(&preview), "00:38 · 29.97fps");
    }

    fn audio() -> AudioPreview {
        AudioPreview {
            file_name: "mix.wav".into(),
            duration_secs: 40.0,
            size_bytes: 8_420_000,
            warnings: vec![],
            waveform: Default::default(),
        }
    }

    #[test]
    fn 音源の情報を長さと大きさで表す() {
        assert_eq!(audio_meta(&audio()), "00:40 · 8.42MB");
    }

    #[test]
    fn 作成中の通知から段階を求める() {
        // 文言そのものは翻訳ファイルに置くため、ここでは段階の種類だけを決める
        assert_eq!(
            job_status(&JobEvent::FetchingInfo),
            Some(Status::FetchingInfo)
        );
        assert_eq!(
            job_status(&JobEvent::Downloading {
                fraction: Some(0.3)
            }),
            Some(Status::Downloading)
        );
        assert_eq!(job_status(&JobEvent::Analyzing), Some(Status::Analyzing));
        assert_eq!(
            job_status(&JobEvent::MeasuringLoudness),
            Some(Status::MeasuringLoudness)
        );
        assert_eq!(
            job_status(&JobEvent::Muxing { fraction: 0.5 }),
            Some(Status::Muxing)
        );
    }

    #[test]
    fn 段階以外の通知では段階を変えない() {
        assert_eq!(
            job_status(&JobEvent::Warning(
                audio_swapper_service::JobWarning::MuxedFallback
            )),
            None
        );
    }

    #[test]
    fn 準備中の通知から段階を求める() {
        assert_eq!(
            tools_status(&ToolsEvent::Checking),
            Some(Status::ToolsChecking)
        );
        assert_eq!(
            tools_status(&ToolsEvent::Downloading {
                name: "ffmpeg".into()
            }),
            Some(Status::ToolsDownloading {
                name: "ffmpeg".into()
            })
        );
    }

    #[test]
    fn 処理中の警告のうち音源カードに出していないものだけをトーストで知らせる() {
        use audio_swapper_service::JobWarning;
        // 映像の画質の警告は処理を始めてからしか分からないため、トーストで知らせる
        assert!(is_toast_warning(&JobWarning::MuxedFallback));
        // 音源の形式の警告は、解析した時点で音源カードに出しているため重ねて出さない
        assert!(!is_toast_warning(&JobWarning::SampleRate { actual: 44100 }));
        assert!(!is_toast_warning(&JobWarning::LossyAudio {
            codec: "mp3".into()
        }));
    }

    #[test]
    fn ずらす量は3桁ごとに区切り_遅らせるなら正の符号を付ける() {
        assert_eq!(signed_samples(60_001), "+60,001");
        assert_eq!(signed_samples(-480), "-480");
        assert_eq!(signed_samples(-1_234_567), "-1,234,567");
        assert_eq!(signed_samples(0), "0");
    }

    #[test]
    fn 浮動小数点の音源はノーマライズを外せない() {
        // 0dBFS を超える部分が 24bit への変換で音割れしないよう、必ず音量を下げる
        let mut audio = audio();
        audio.warnings = vec![JobWarning::FloatSamples { normalized: true }];

        assert!(requires_normalize(&audio));
    }

    #[test]
    fn 整数の音源はノーマライズを選べる() {
        let mut audio = audio();
        audio.warnings = vec![JobWarning::SampleRate { actual: 44100 }];

        assert!(!requires_normalize(&audio));
    }
}
