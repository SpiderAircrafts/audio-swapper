//! 画面の確認用の偽の処理。YouTube へのアクセスや外部ツールの取得をせず、
//! 進行状況だけを時間をかけて通知する（プレビュー用の実行ファイルで使う）。

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use audio_swapper_service::{
    AudioPreview, ErrorKind, JobEvent, JobOutput, JobRequest, JobWarning, MuxerService,
    ServiceError, ToolsEvent, ToolsReport, VideoPreview, VideoSummary,
};
use tokio::runtime::Runtime;
use tokio::time::sleep;

use crate::background::{Notifier, run_in_background};
use crate::output::output_dir;

pub struct FakeService {
    runtime: Runtime,
}

impl FakeService {
    pub fn new() -> Self {
        Self {
            runtime: tokio::runtime::Builder::new_multi_thread()
                .enable_time()
                .build()
                .expect("ランタイムを起動できる"),
        }
    }
}

impl Default for FakeService {
    fn default() -> Self {
        Self::new()
    }
}

impl MuxerService for FakeService {
    fn prepare_tools(
        &self,
        on_event: impl FnMut(ToolsEvent) + 'static,
    ) -> impl Future<Output = Result<ToolsReport, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            |notify: Notifier<ToolsEvent>| async move {
                let _ = notify.send(ToolsEvent::Checking);
                sleep(Duration::from_millis(600)).await;
                let tools = [("yt-dlp", 22u64), ("ffmpeg", 196), ("deno", 40)];
                let _ = notify.send(ToolsEvent::Planned {
                    names: tools.iter().map(|(n, _)| n.to_string()).collect(),
                });
                for (name, mb) in tools {
                    let _ = notify.send(ToolsEvent::Downloading { name: name.into() });
                    let total = mb * 1_000_000;
                    let steps = (mb / 8).max(4);
                    for i in 1..=steps {
                        sleep(Duration::from_millis(60)).await;
                        let _ = notify.send(ToolsEvent::Progress {
                            name: name.into(),
                            downloaded: total * i / steps,
                            total: Some(total),
                        });
                    }
                }
                ToolsReport {
                    updated: tools.iter().map(|(n, _)| n.to_string()).collect(),
                    check_failed: None,
                }
            },
            on_event,
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))
        }
    }

    fn inspect_video(
        &self,
        url: String,
    ) -> impl Future<Output = Result<VideoPreview, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                sleep(Duration::from_millis(800)).await;
                if url.contains("error") {
                    return Err(ServiceError::new(ErrorKind::VideoInfo, "preview error"));
                }
                Ok(VideoPreview {
                    title: "Shibuya Neon Rain — Night Drive（プレビュー）".into(),
                    channel: Some("Tokyo Motion".into()),
                    duration_secs: Some(38.0),
                    width: Some(1920),
                    height: Some(1080),
                    fps: Some(60.0),
                })
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))?
        }
    }

    fn inspect_audio(
        &self,
        path: PathBuf,
    ) -> impl Future<Output = Result<AudioPreview, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                sleep(Duration::from_millis(400)).await;
                Ok(AudioPreview {
                    file_name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    duration_secs: 40.0,
                    size_bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                    // 警告の表示を確認できるよう、常に1件返す
                    warnings: vec![JobWarning::SampleRate { actual: 44100 }],
                })
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))?
        }
    }

    fn run(
        &self,
        _request: JobRequest,
        on_event: impl FnMut(JobEvent) + 'static,
    ) -> impl Future<Output = Result<JobOutput, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            |notify: Notifier<JobEvent>| async move {
                let _ = notify.send(JobEvent::VideoSelected(VideoSummary {
                    width: Some(1920),
                    height: Some(1080),
                    codec: Some("vp9".into()),
                    dynamic_range: Some("SDR".into()),
                }));
                for i in 0..=30 {
                    let _ = notify.send(JobEvent::Downloading {
                        fraction: Some(i as f64 / 30.0),
                    });
                    sleep(Duration::from_millis(100)).await;
                }
                let _ = notify.send(JobEvent::Analyzing);
                // 警告のトーストを確認できるよう、処理中にしか分からない映像の警告を出す
                let _ = notify.send(JobEvent::Warning(JobWarning::MuxedFallback));
                sleep(Duration::from_millis(700)).await;
                let _ = notify.send(JobEvent::MeasuringLoudness);
                sleep(Duration::from_millis(900)).await;
                for i in 0..=20 {
                    let _ = notify.send(JobEvent::Muxing {
                        fraction: i as f64 / 20.0,
                    });
                    sleep(Duration::from_millis(100)).await;
                }
                // ドラッグの確認用に、空のダミーファイルを成果物として置く
                let dir = output_dir(&std::env::temp_dir());
                std::fs::create_dir_all(&dir)
                    .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                let path = dir.join("プレビュー_ダミー.mkv");
                std::fs::write(&path, b"")
                    .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                Ok(JobOutput {
                    path,
                    thumbnail: None,
                })
            },
            on_event,
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))?
        }
    }
}
