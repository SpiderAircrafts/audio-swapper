//! core を同一プロセスで呼び出す [`MuxerService`] の実装。
//!
//! YouTube / GitHub へのアクセスを伴うためテストは置かず、構成部品（変換・背景実行・
//! 出力先）をそれぞれテストしたうえで、画面からの手動確認とする。

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use audio_swapper_core::binary::{Toolset, default_bin_dir};
use audio_swapper_core::install::ReleaseAssets;
use audio_swapper_core::install::http::HttpRemote;
use audio_swapper_core::install::update::ensure_tools;
use audio_swapper_core::muxer::MuxOptions;
use audio_swapper_core::pipeline::swap_audio_with_info;
use audio_swapper_core::runner::Runner;
use audio_swapper_core::ytdlp::VideoInfo;
use audio_swapper_service::{
    AudioPreview, ErrorKind, JobEvent, JobOutput, JobRequest, MuxerService, ServiceError,
    ToolsEvent, ToolsReport, VideoPreview,
};
use tokio::runtime::Runtime;
use tokio::task::JoinError;

use crate::background::{Notifier, run_in_background};
use crate::convert::{audio_preview, job_event, tools_event, tools_report, video_preview};
use crate::output::{output_dir, thumbnail_dir, timestamped_output};

/// core を同一プロセスで呼び出すデスクトップ版の実装。
pub struct LocalService {
    /// core（外部ツールの起動・HTTP 取得）を動かす tokio のランタイム
    runtime: Runtime,
    tools: Toolset,
    /// 入力画面で取得した動画情報（URL と組）。処理の開始時に使い回し、取得し直さない
    last_info: Arc<Mutex<Option<(String, VideoInfo)>>>,
}

impl LocalService {
    pub fn new() -> Result<Self, ServiceError> {
        let runtime = Runtime::new().map_err(|e| ServiceError::new(ErrorKind::Runtime, e))?;
        let bin_dir = default_bin_dir()
            .ok_or_else(|| ServiceError::new(ErrorKind::UnsupportedPlatform, "no data dir"))?;
        Ok(Self {
            runtime,
            tools: Toolset::new(bin_dir),
            last_info: Arc::default(),
        })
    }
}

impl MuxerService for LocalService {
    fn prepare_tools(
        &self,
        on_event: impl FnMut(ToolsEvent) + 'static,
    ) -> impl Future<Output = Result<ToolsReport, ServiceError>> {
        let tools = self.tools.clone();
        let result = run_in_background(
            self.runtime.handle(),
            move |notify| async move {
                let unavailable = |e: &dyn std::fmt::Display| {
                    ServiceError::new(
                        ErrorKind::ToolsUnavailable {
                            dir: tools.dir().display().to_string(),
                        },
                        e,
                    )
                };
                let assets = ReleaseAssets::current().ok_or_else(|| {
                    ServiceError::new(ErrorKind::UnsupportedPlatform, std::env::consts::OS)
                })?;
                let remote = HttpRemote::new().map_err(|e| unavailable(&e))?;
                ensure_tools(&remote, &tools, &assets, &mut |event| {
                    let _ = notify.send(tools_event(event));
                })
                .await
                .map(tools_report)
                .map_err(|e| unavailable(&e))
            },
            on_event,
        );
        async move { flatten(result.await) }
    }

    fn inspect_video(
        &self,
        url: String,
    ) -> impl Future<Output = Result<VideoPreview, ServiceError>> {
        let runner = Runner::new(self.tools.clone());
        let last_info = Arc::clone(&self.last_info);
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                let info = runner
                    .fetch_info(&url)
                    .await
                    .map_err(|e| ServiceError::new(ErrorKind::VideoInfo, e))?;
                let preview = video_preview(&info);
                *last_info.lock().expect("ロックを持ったまま panic しない") = Some((url, info));
                Ok(preview)
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn inspect_audio(
        &self,
        path: PathBuf,
    ) -> impl Future<Output = Result<AudioPreview, ServiceError>> {
        let runner = Runner::new(self.tools.clone());
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                let size = std::fs::metadata(&path)
                    .map_err(|e| ServiceError::new(ErrorKind::AudioUnreadable, e))?
                    .len();
                let audio = runner
                    .probe_audio(&path)
                    .await
                    .map_err(|e| ServiceError::new(ErrorKind::AudioUnsupported, e))?;
                Ok(audio_preview(&path, size, &audio))
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn run(
        &self,
        request: JobRequest,
        on_event: impl FnMut(JobEvent) + 'static,
    ) -> impl Future<Output = Result<JobOutput, ServiceError>> {
        let tools = self.tools.clone();
        let last_info = Arc::clone(&self.last_info);
        let started_at = chrono::Local::now().naive_local();
        let result = run_in_background(
            self.runtime.handle(),
            move |notify| async move {
                let JobRequest {
                    url,
                    audio,
                    options,
                } = request;
                let temp_dir = std::env::temp_dir();
                // ffmpeg は出力先のフォルダを作らないため、事前に用意する
                std::fs::create_dir_all(output_dir(&temp_dir))
                    .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                let mux_options = MuxOptions {
                    upscale: options.upscale,
                    normalize: options.normalize,
                    ..Default::default()
                };
                let runner = Runner::new(tools);
                let cached = last_info
                    .lock()
                    .expect("ロックを持ったまま panic しない")
                    .clone()
                    .filter(|(cached_url, _)| *cached_url == url);
                let info = match cached {
                    Some((_, info)) => info,
                    // 入力画面で取得した後に URL が変わった場合などは取得し直す
                    None => {
                        let _ = notify.send(JobEvent::FetchingInfo);
                        runner
                            .fetch_info(&url)
                            .await
                            .map_err(|e| ServiceError::new(ErrorKind::VideoInfo, e))?
                    }
                };
                let path = swap_audio_with_info(
                    &runner,
                    &url,
                    &info,
                    &audio,
                    &mux_options,
                    |stem, ext| timestamped_output(&temp_dir, stem, ext, started_at),
                    &mut |event| {
                        let _ = notify.send(job_event(event, options.normalize));
                    },
                )
                .await
                .map_err(|e| ServiceError::new(ErrorKind::Job, e))?;
                // サムネイルは表示のためだけのものなので、作れなくても処理は成功とする
                let thumbnail = make_thumbnail(&runner, &path, &temp_dir).await;
                Ok(JobOutput { path, thumbnail })
            },
            on_event,
        );
        async move { flatten(result.await) }
    }
}

/// 完成した動画の中ほどの1コマをサムネイルとして書き出す。失敗したら `None`
async fn make_thumbnail(runner: &Runner, video: &Path, temp_dir: &Path) -> Option<PathBuf> {
    let duration = runner.probe_video(video).await.ok()?.duration_secs;
    let dir = thumbnail_dir(temp_dir);
    std::fs::create_dir_all(&dir).ok()?;
    let dest = dir.join(video.with_extension("png").file_name()?);
    runner
        .extract_thumbnail(video, duration / 2.0, &dest)
        .await
        .ok()?;
    Some(dest)
}

/// 背景の処理の結果（panic を含む）を service のエラーにまとめる。
fn flatten<T>(result: Result<Result<T, ServiceError>, JoinError>) -> Result<T, ServiceError> {
    match result {
        Ok(inner) => inner,
        Err(e) => Err(ServiceError::new(ErrorKind::Crashed, e)),
    }
}
