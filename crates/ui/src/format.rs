//! 画面に表示する文字列の組み立て。
//!
//! デスクトップ版の画面の表記に合わせ、英数字と日本語の間に空白を入れない。

use audio_swapper_service::{AudioPreview, JobEvent, ToolsEvent, VideoPreview};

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
const SEPARATOR: &str = " · ";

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

/// 作成中画面に表示する段階の文言。段階を表さない通知（警告など）では `None`
pub fn job_status(event: &JobEvent) -> Option<String> {
    let text = match event {
        JobEvent::FetchingInfo => "動画の情報を取得中…",
        JobEvent::Downloading { .. } => "映像をダウンロード中…",
        JobEvent::Analyzing => "映像と音源を解析中…",
        JobEvent::MeasuringLoudness => "音量を測定中…",
        JobEvent::Muxing { .. } => "映像と音源を結合中…",
        JobEvent::VideoSelected(_) | JobEvent::Warning(_) => return None,
    };
    Some(text.to_string())
}

/// 準備中画面に表示する段階の文言。段階を表さない通知では `None`
pub fn tools_status(event: &ToolsEvent) -> Option<String> {
    match event {
        ToolsEvent::Checking => Some("外部ツールを確認中…".to_string()),
        ToolsEvent::Downloading { name } => Some(format!("{name}をダウンロード中…")),
        ToolsEvent::Planned { .. } | ToolsEvent::Progress { .. } => None,
    }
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

    #[test]
    fn 音源の情報を長さと大きさで表す() {
        let preview = AudioPreview {
            file_name: "mix.wav".into(),
            duration_secs: 40.0,
            size_bytes: 8_420_000,
        };

        assert_eq!(audio_meta(&preview), "00:40 · 8.42MB");
    }

    #[test]
    fn 作成中の段階を表す文言() {
        assert_eq!(
            job_status(&JobEvent::FetchingInfo).as_deref(),
            Some("動画の情報を取得中…")
        );
        assert_eq!(
            job_status(&JobEvent::Downloading {
                fraction: Some(0.3)
            })
            .as_deref(),
            Some("映像をダウンロード中…")
        );
        assert_eq!(
            job_status(&JobEvent::Analyzing).as_deref(),
            Some("映像と音源を解析中…")
        );
        assert_eq!(
            job_status(&JobEvent::MeasuringLoudness).as_deref(),
            Some("音量を測定中…")
        );
        assert_eq!(
            job_status(&JobEvent::Muxing { fraction: 0.5 }).as_deref(),
            Some("映像と音源を結合中…")
        );
    }

    #[test]
    fn 段階以外の通知では文言を変えない() {
        assert_eq!(
            job_status(&JobEvent::Warning(
                audio_swapper_service::JobWarning::MuxedFallback
            )),
            None
        );
    }

    #[test]
    fn 準備中の段階を表す文言は英数字と日本語の間に空白を入れない() {
        assert_eq!(
            tools_status(&ToolsEvent::Checking).as_deref(),
            Some("外部ツールを確認中…")
        );
        assert_eq!(
            tools_status(&ToolsEvent::Downloading {
                name: "ffmpeg".into()
            })
            .as_deref(),
            Some("ffmpegをダウンロード中…")
        );
    }
}
