//! core の通知・結果を service の型へ変換する。

use audio_swapper_core::install::update::{EnsureReport, InstallEvent};
use audio_swapper_core::pipeline::{Event, Warning};
use std::path::Path;

use audio_swapper_core::probe::{AudioWarning, SourceAudio, audio_warnings};
use audio_swapper_core::waveform::PEAKS_PER_SEC;
use audio_swapper_core::ytdlp::{VideoInfo, select_best_video};
use audio_swapper_service::{
    AudioPreview, JobEvent, JobWarning, OffsetEstimate, PreviewMix, ToolsEvent, ToolsReport,
    VideoPreview, VideoSummary, Waveform,
};

/// 処理の進行状況を変換する。`normalize` は浮動小数点 PCM の警告の文面を決めるのに使う
pub fn job_event(event: Event, normalize: bool) -> JobEvent {
    match event {
        Event::FetchingInfo => JobEvent::FetchingInfo,
        Event::VideoSelected {
            width,
            height,
            vcodec,
            dynamic_range,
            ..
        } => JobEvent::VideoSelected(VideoSummary {
            width,
            height,
            codec: vcodec,
            dynamic_range,
        }),
        Event::Downloading { fraction } => JobEvent::Downloading { fraction },
        Event::Analyzing => JobEvent::Analyzing,
        Event::MeasuringLoudness => JobEvent::MeasuringLoudness,
        Event::Muxing { fraction } => JobEvent::Muxing { fraction },
        Event::Warning(warning) => JobEvent::Warning(job_warning(warning, normalize)),
    }
}

fn job_warning(warning: Warning, normalize: bool) -> JobWarning {
    match warning {
        Warning::MuxedFallback => JobWarning::MuxedFallback,
        Warning::Audio(AudioWarning::Lossy { codec }) => JobWarning::LossyAudio { codec },
        Warning::Audio(AudioWarning::SampleRate { actual }) => JobWarning::SampleRate { actual },
        Warning::Audio(AudioWarning::BitDepth { actual }) => JobWarning::BitDepth { actual },
        Warning::Audio(AudioWarning::FloatSamples) => JobWarning::FloatSamples {
            normalized: normalize,
        },
    }
}

/// 外部ツールの用意・更新の進行状況を変換する。
pub fn tools_event(event: InstallEvent) -> ToolsEvent {
    match event {
        InstallEvent::Checking => ToolsEvent::Checking,
        InstallEvent::Planned(packages) => ToolsEvent::Planned {
            names: packages.iter().map(ToString::to_string).collect(),
        },
        InstallEvent::Downloading(package) => ToolsEvent::Downloading {
            name: package.to_string(),
        },
        InstallEvent::Progress {
            package,
            downloaded,
            total,
        } => ToolsEvent::Progress {
            name: package.to_string(),
            downloaded,
            total,
        },
    }
}

/// 外部ツールの用意・更新の結果を変換する。
pub fn tools_report(report: EnsureReport) -> ToolsReport {
    ToolsReport {
        updated: report.installed.iter().map(ToString::to_string).collect(),
        check_failed: report.check_failed,
    }
}

/// 動画情報を入力画面での確認用の概要へ変換する。
/// 解像度・fps は、元動画の最高画質ではなく実際に結合に使う映像のものを示す
pub fn video_preview(info: &VideoInfo) -> VideoPreview {
    let selected = select_best_video(&info.formats).map(|s| s.format);
    VideoPreview {
        title: info.title.clone(),
        channel: info.channel.clone(),
        duration_secs: info.duration,
        width: selected.and_then(|f| f.width),
        height: selected.and_then(|f| f.height),
        fps: selected.and_then(|f| f.fps),
        // 画像のダウンロードは呼び出し側で行う
        thumbnail: None,
    }
}

/// 音声の解析結果と波形（10ms ごとの振幅の最大）を、入力画面の確認用の概要へ変換する。
pub fn audio_preview(
    path: &Path,
    size_bytes: u64,
    audio: &SourceAudio,
    peaks: Vec<f32>,
) -> AudioPreview {
    AudioPreview {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        duration_secs: audio.duration_secs,
        size_bytes,
        // 第1段階ではノーマライズを常に有効にするため、浮動小数点 PCM の警告はその前提の文面にする
        warnings: audio_warnings(audio)
            .into_iter()
            .map(|w| job_warning(Warning::Audio(w), true))
            .collect(),
        waveform: waveform(peaks),
    }
}

/// 推定した、音源をずらす量を変換する。
pub fn offset_estimate(estimate: audio_swapper_core::pipeline::OffsetEstimate) -> OffsetEstimate {
    OffsetEstimate {
        samples: estimate.samples,
        confident: estimate.confident,
    }
}

/// 試聴の重ね方を変換する。試聴の音は出力と同じ 48kHz で持つため、ずらす量はそのまま使う
pub fn preview_mix(mix: PreviewMix) -> crate::preview::Mix {
    crate::preview::Mix {
        offset_frames: mix.offset_samples,
        balance: mix.balance,
        split: mix.split,
        audio_gain: mix.audio_gain,
    }
}

/// 10ms ごとの振幅の最大を、表示用の波形へ変換する。
pub fn waveform(peaks: Vec<f32>) -> Waveform {
    Waveform {
        peaks,
        peaks_per_sec: PEAKS_PER_SEC,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio_swapper_core::install::Package;

    #[test]
    fn 処理の進行状況をjob_eventへ変換する() {
        assert_eq!(job_event(Event::FetchingInfo, true), JobEvent::FetchingInfo);
        assert_eq!(
            job_event(
                Event::Downloading {
                    fraction: Some(0.25)
                },
                true
            ),
            JobEvent::Downloading {
                fraction: Some(0.25)
            }
        );
        assert_eq!(job_event(Event::Analyzing, true), JobEvent::Analyzing);
        assert_eq!(
            job_event(Event::MeasuringLoudness, true),
            JobEvent::MeasuringLoudness
        );
        assert_eq!(
            job_event(Event::Muxing { fraction: 0.5 }, true),
            JobEvent::Muxing { fraction: 0.5 }
        );
    }

    #[test]
    fn 選ばれた映像の情報を表示用の概要へ変換する() {
        let event = Event::VideoSelected {
            format_id: "701".into(),
            width: Some(3840),
            height: Some(2160),
            vcodec: Some("av01.0.13M.10".into()),
            dynamic_range: Some("HDR10".into()),
        };

        assert_eq!(
            job_event(event, true),
            JobEvent::VideoSelected(VideoSummary {
                width: Some(3840),
                height: Some(2160),
                codec: Some("av01.0.13M.10".into()),
                dynamic_range: Some("HDR10".into()),
            })
        );
    }

    #[test]
    fn 警告を利用者向けの警告へ変換する() {
        let cases = [
            (Warning::MuxedFallback, JobWarning::MuxedFallback),
            (
                Warning::Audio(AudioWarning::Lossy {
                    codec: "mp3".into(),
                }),
                JobWarning::LossyAudio {
                    codec: "mp3".into(),
                },
            ),
            (
                Warning::Audio(AudioWarning::SampleRate { actual: 44100 }),
                JobWarning::SampleRate { actual: 44100 },
            ),
            (
                Warning::Audio(AudioWarning::BitDepth { actual: 16 }),
                JobWarning::BitDepth { actual: 16 },
            ),
        ];
        for (warning, expected) in cases {
            assert_eq!(
                job_event(Event::Warning(warning), true),
                JobEvent::Warning(expected)
            );
        }
    }

    #[test]
    fn 浮動小数点pcmの警告にはノーマライズしたかどうかを含める() {
        let float = || Event::Warning(Warning::Audio(AudioWarning::FloatSamples));

        assert_eq!(
            job_event(float(), true),
            JobEvent::Warning(JobWarning::FloatSamples { normalized: true })
        );
        assert_eq!(
            job_event(float(), false),
            JobEvent::Warning(JobWarning::FloatSamples { normalized: false })
        );
    }

    #[test]
    fn 外部ツールの進行状況と結果を変換する() {
        assert_eq!(tools_event(InstallEvent::Checking), ToolsEvent::Checking);
        assert_eq!(
            tools_event(InstallEvent::Downloading(Package::Ffmpeg)),
            ToolsEvent::Downloading {
                name: "ffmpeg".into()
            }
        );

        assert_eq!(
            tools_event(InstallEvent::Planned(vec![Package::YtDlp, Package::Ffmpeg])),
            ToolsEvent::Planned {
                names: vec!["yt-dlp".into(), "ffmpeg".into()]
            }
        );
        assert_eq!(
            tools_event(InstallEvent::Progress {
                package: Package::Deno,
                downloaded: 10,
                total: Some(40),
            }),
            ToolsEvent::Progress {
                name: "deno".into(),
                downloaded: 10,
                total: Some(40),
            }
        );

        let report = EnsureReport {
            installed: vec![Package::YtDlp, Package::Deno],
            check_failed: Some("オフライン".into()),
        };
        assert_eq!(
            tools_report(report),
            ToolsReport {
                updated: vec!["yt-dlp".into(), "deno".into()],
                check_failed: Some("オフライン".into()),
            }
        );
    }

    #[test]
    fn 動画情報を確認用の概要へ変換し_解像度とfpsは結合に使う映像のものにする() {
        // 実際の yt-dlp 出力（4K 60fps HDR 動画）から作ったフィクスチャ
        let info = audio_swapper_core::ytdlp::parse_video_info(include_str!(
            "../../core/tests/fixtures/ytdlp/4k60_hdr.json"
        ))
        .unwrap();

        let preview = video_preview(&info);

        assert_eq!(
            preview,
            VideoPreview {
                title: "(fixture) 4K 60fps HDR sample".into(),
                channel: None,
                duration_secs: Some(314.0),
                width: Some(3840),
                height: Some(2160),
                fps: Some(60.0),
                thumbnail: None,
            }
        );
    }

    #[test]
    fn 音声の解析結果を確認用の概要へ変換する() {
        let audio = audio_swapper_core::probe::SourceAudio {
            codec: "pcm_s24le".into(),
            container: "wav".into(),
            sample_rate: Some(48000),
            bit_depth: Some(24),
            duration_secs: 40.0,
        };

        let preview = audio_preview(
            std::path::Path::new("D:/mix/歌.wav"),
            8_420_000,
            &audio,
            vec![0.5, 0.25],
        );

        assert_eq!(
            preview,
            AudioPreview {
                file_name: "歌.wav".into(),
                duration_secs: 40.0,
                size_bytes: 8_420_000,
                warnings: vec![],
                // 波形は 10ms ごとの振幅の最大
                waveform: Waveform {
                    peaks: vec![0.5, 0.25],
                    peaks_per_sec: 100,
                },
            }
        );
    }

    #[test]
    fn 推奨形式でない音声は解析した時点で警告を含める() {
        // 処理を始める前に、音源を差し替えるかどうか判断できるようにするため
        let audio = audio_swapper_core::probe::SourceAudio {
            codec: "pcm_s16le".into(),
            container: "wav".into(),
            sample_rate: Some(44100),
            bit_depth: Some(16),
            duration_secs: 40.0,
        };

        let preview = audio_preview(std::path::Path::new("mix.wav"), 1, &audio, vec![]);

        assert_eq!(
            preview.warnings,
            vec![
                JobWarning::SampleRate { actual: 44100 },
                JobWarning::BitDepth { actual: 16 },
            ]
        );
    }

    #[test]
    fn 推定したずらす量と自信の有無をそのまま渡す() {
        let estimate = audio_swapper_core::pipeline::OffsetEstimate {
            samples: -87_004,
            confident: false,
        };

        assert_eq!(
            offset_estimate(estimate),
            OffsetEstimate {
                samples: -87_004,
                confident: false,
            }
        );
    }
}
