//! core を同一プロセスで呼び出す [`MuxerService`] の実装。
//!
//! YouTube / GitHub へのアクセスを伴うためテストは置かず、構成部品（変換・背景実行・
//! 出力先）をそれぞれテストしたうえで、画面からの手動確認とする。

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use audio_swapper_core::app_update;
use audio_swapper_core::binary::Toolset;
use audio_swapper_core::install::ReleaseAssets;
use audio_swapper_core::install::http::HttpRemote;
use audio_swapper_core::install::update::{Remote, ensure_tools};
use audio_swapper_core::loudness::normalization_gain_db;
use audio_swapper_core::muxer::MuxOptions;
use audio_swapper_core::pipeline::{
    download_reference_audio, estimate_offset, load_waveform, swap_audio_with_info,
};
use audio_swapper_core::runner::Runner;
use audio_swapper_core::ytdlp::{VideoInfo, select_thumbnail};
use audio_swapper_service::{
    AudioPreview, CacheEntry, ErrorKind, JobEvent, JobOutput, JobRequest, MuxerService,
    OffsetEstimate, PreviewMix, ServiceError, ToolsEvent, ToolsReport, VideoPreview, Waveform,
};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio::task::JoinError;

use crate::background::{Notifier, run_in_background};
use crate::cache;
use crate::convert::{
    audio_preview, job_event, offset_estimate, preview_mix, tools_event, tools_report,
    video_preview, waveform,
};
use crate::output::{AppDirs, timestamped_output};
use crate::player::{PREVIEW_RATE, Player, Tracks};

/// core を同一プロセスで呼び出すデスクトップ版の実装。
pub struct LocalService {
    /// core（外部ツールの起動・HTTP 取得）を動かす tokio のランタイム
    runtime: Runtime,
    tools: Toolset,
    /// データの置き場所（インストール版・ポータブル版で異なる）
    dirs: AppDirs,
    /// 入力画面で取得した動画情報（URL と組）。処理の開始時に使い回し、取得し直さない
    last_info: Arc<Mutex<Option<(String, VideoInfo)>>>,
    /// 位置合わせ画面で取得した元動画の音声。自動の位置合わせで使い回す
    reference: Arc<Mutex<Option<Reference>>>,
    /// 試聴。再生の部品（rodio の出力）は画面の処理と同じスレッドで持つ
    preview: RefCell<PreviewState>,
}

/// 試聴の状態。
#[derive(Default)]
struct PreviewState {
    /// 読み込んだ音と、その動画の URL・音源・元動画の音声を含むか。同じなら読み込み直さない
    tracks: Option<PreparedTracks>,
    player: Option<Player>,
}

struct PreparedTracks {
    url: String,
    audio: PathBuf,
    /// 元動画の音声を含むか（取得できていなかった後に取得できたら、読み込み直す）
    has_reference: bool,
    tracks: Arc<Tracks>,
}

/// 取得済みの元動画の音声。
struct Reference {
    url: String,
    path: PathBuf,
    waveform: Waveform,
    /// 音声を置いた一時ディレクトリ。別の動画の音声に置き換えたときに削除する
    _dir: TempDir,
}

impl LocalService {
    pub fn new() -> Result<Self, ServiceError> {
        let runtime = Runtime::new().map_err(|e| ServiceError::new(ErrorKind::Runtime, e))?;
        let dirs = AppDirs::current()
            .ok_or_else(|| ServiceError::new(ErrorKind::UnsupportedPlatform, "no data dir"))?;
        Ok(Self {
            runtime,
            tools: Toolset::new(&dirs.bin).with_work_dirs(&dirs.temp, &dirs.cache),
            dirs,
            last_info: Arc::default(),
            reference: Arc::default(),
            preview: RefCell::default(),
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
        let thumbnails = self.dirs.thumbnails.clone();
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                let info = runner
                    .fetch_info(&url)
                    .await
                    .map_err(|e| ServiceError::new(ErrorKind::VideoInfo, e))?;
                let mut preview = video_preview(&info);
                preview.thumbnail = download_card_thumbnail(&info, &thumbnails).await;
                *lock(&last_info) = Some((url, info));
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
                let peaks = load_waveform(&runner, &path)
                    .await
                    .map_err(|e| ServiceError::new(ErrorKind::AudioUnsupported, e))?;
                Ok(audio_preview(&path, size, &audio, peaks))
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn load_reference(
        &self,
        url: String,
    ) -> impl Future<Output = Result<Option<Waveform>, ServiceError>> {
        let runner = Runner::new(self.tools.clone());
        let last_info = Arc::clone(&self.last_info);
        let reference = Arc::clone(&self.reference);
        let work = self.dirs.temp.clone();
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                let failed =
                    |e: &dyn std::fmt::Display| ServiceError::new(ErrorKind::ReferenceAudio, e);
                if let Some(loaded) = lock(&reference).as_ref().filter(|r| r.url == url) {
                    return Ok(Some(loaded.waveform.clone()));
                }
                let info = cached_info(&last_info, &url);
                let info = match info {
                    Some(info) => info,
                    None => runner.fetch_info(&url).await.map_err(|e| failed(&e))?,
                };
                std::fs::create_dir_all(&work).map_err(|e| failed(&e))?;
                let dir = tempfile::tempdir_in(&work).map_err(|e| failed(&e))?;
                let Some(path) = download_reference_audio(&runner, &url, &info, dir.path())
                    .await
                    .map_err(|e| failed(&e))?
                else {
                    *lock(&reference) = None;
                    return Ok(None);
                };
                let waveform = waveform(
                    load_waveform(&runner, &path)
                        .await
                        .map_err(|e| failed(&e))?,
                );
                *lock(&reference) = Some(Reference {
                    url,
                    path,
                    waveform: waveform.clone(),
                    _dir: dir,
                });
                Ok(Some(waveform))
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn measure_gain(
        &self,
        audio: PathBuf,
        duration_secs: f64,
    ) -> impl Future<Output = Result<f64, ServiceError>> {
        let runner = Runner::new(self.tools.clone());
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                // 表示用のため、ずらす前の範囲で測る（出力時は合わせた後の範囲で測り直す）
                let loudness = runner
                    .measure_loudness(&audio, duration_secs, 0)
                    .await
                    .map_err(|e| ServiceError::new(ErrorKind::AudioUnsupported, e))?;
                Ok(normalization_gain_db(loudness))
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn estimate_offset(
        &self,
        url: String,
        audio: PathBuf,
    ) -> impl Future<Output = Result<Option<OffsetEstimate>, ServiceError>> {
        let runner = Runner::new(self.tools.clone());
        let reference = lock(&self.reference)
            .as_ref()
            .filter(|r| r.url == url)
            .map(|r| r.path.clone());
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                let reference = reference.ok_or_else(|| {
                    ServiceError::new(ErrorKind::Alignment, "reference audio is not loaded")
                })?;
                estimate_offset(&runner, &reference, &audio)
                    .await
                    .map(|estimate| estimate.map(offset_estimate))
                    .map_err(|e| ServiceError::new(ErrorKind::Alignment, e))
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn prepare_preview(
        &self,
        url: String,
        audio: PathBuf,
    ) -> impl Future<Output = Result<(), ServiceError>> {
        let runner = Runner::new(self.tools.clone());
        // 元動画に音声が無い（または取得できていない）場合は、音源だけを鳴らす
        let reference = lock(&self.reference)
            .as_ref()
            .filter(|r| r.url == url)
            .map(|r| r.path.clone());
        let has_reference = reference.is_some();
        let prepared =
            self.preview.borrow().tracks.as_ref().is_some_and(|p| {
                p.url == url && p.audio == audio && p.has_reference == has_reference
            });
        let source = audio.clone();
        let result = (!prepared).then(|| {
            run_in_background(
                self.runtime.handle(),
                move |_: Notifier<()>| async move {
                    let failed =
                        |e: &dyn std::fmt::Display| ServiceError::new(ErrorKind::Preview, e);
                    let reference = match reference {
                        Some(path) => runner
                            .decode_stereo(&path, PREVIEW_RATE)
                            .await
                            .map_err(|e| failed(&e))?,
                        None => Vec::new(),
                    };
                    let audio = runner
                        .decode_stereo(&source, PREVIEW_RATE)
                        .await
                        .map_err(|e| failed(&e))?;
                    Ok(Tracks { reference, audio })
                },
                |_| {},
            )
        });
        async move {
            let Some(result) = result else {
                return Ok(());
            };
            let tracks = flatten(result.await)?;
            self.preview.borrow_mut().tracks = Some(PreparedTracks {
                url,
                audio,
                has_reference,
                tracks: Arc::new(tracks),
            });
            Ok(())
        }
    }

    fn play_preview(&self, from_secs: f64, mix: PreviewMix) -> Result<(), ServiceError> {
        let mut preview = self.preview.borrow_mut();
        // 前の再生を止めてから始める
        preview.player = None;
        let tracks = &preview
            .tracks
            .as_ref()
            .ok_or_else(|| ServiceError::new(ErrorKind::Preview, "preview is not prepared"))?
            .tracks;
        let from_frame = (from_secs.max(0.0) * f64::from(PREVIEW_RATE)).round() as i64;
        let player = Player::start(Arc::clone(tracks), from_frame, &preview_mix(mix))
            .map_err(|e| ServiceError::new(ErrorKind::Preview, e))?;
        preview.player = Some(player);
        Ok(())
    }

    fn set_preview_mix(&self, mix: PreviewMix) {
        if let Some(player) = &self.preview.borrow().player {
            player.set_mix(&preview_mix(mix));
        }
    }

    fn stop_preview(&self) {
        self.preview.borrow_mut().player = None;
    }

    fn preview_position(&self) -> Option<f64> {
        let mut preview = self.preview.borrow_mut();
        let position = preview.player.as_ref()?.position();
        if position.is_none() {
            // 最後まで再生したら、出力装置を手放す
            preview.player = None;
        }
        position.map(|frame| frame as f64 / f64::from(PREVIEW_RATE))
    }

    fn check_app_update(&self) -> impl Future<Output = Option<String>> {
        let result = run_in_background(
            self.runtime.handle(),
            |_: Notifier<()>| async move {
                let remote = HttpRemote::new().ok()?;
                app_update::check(&remote, env!("CARGO_PKG_VERSION"))
                    .await
                    .ok()
                    .flatten()
            },
            |_| {},
        );
        async move { result.await.ok().flatten() }
    }

    fn cache_usage(&self) -> impl Future<Output = Result<Vec<CacheEntry>, ServiceError>> {
        let targets = cache::targets(&self.dirs);
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                Ok(targets
                    .into_iter()
                    .map(|(kind, dir)| CacheEntry {
                        kind,
                        bytes: cache::dir_size(&dir),
                    })
                    .collect())
            },
            |_| {},
        );
        async move { flatten(result.await) }
    }

    fn clear_cache(&self) -> impl Future<Output = Result<u64, ServiceError>> {
        let targets = cache::targets(&self.dirs);
        // 取得済みの元動画の音声は作業中のフォルダにあるため、消した後に使い回さないよう忘れる
        *lock(&self.reference) = None;
        let result = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                // 消せないもの（使用中のファイルなど）があっても、残りは消してから知らせる
                let mut freed = 0;
                let mut failure = None;
                for (_, dir) in targets {
                    match cache::clear_dir(&dir) {
                        Ok(bytes) => freed += bytes,
                        Err(e) => failure = Some(format!("{}: {e}", dir.display())),
                    }
                }
                match failure {
                    Some(detail) => Err(ServiceError::new(ErrorKind::Cache, detail)),
                    None => Ok(freed),
                }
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
        let dirs = self.dirs.clone();
        let started_at = chrono::Local::now().naive_local();
        let result = run_in_background(
            self.runtime.handle(),
            move |notify| async move {
                let JobRequest {
                    url,
                    audio,
                    options,
                } = request;
                // ffmpeg は出力先のフォルダを作らないため、事前に用意する
                std::fs::create_dir_all(&dirs.output)
                    .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                let mux_options = MuxOptions {
                    upscale: options.upscale,
                    normalize: options.normalize,
                    audio_offset_samples: options.audio_offset_samples,
                };
                let runner = Runner::new(tools);
                let info = match cached_info(&last_info, &url) {
                    Some(info) => info,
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
                    |stem, ext| timestamped_output(&dirs.output, stem, ext, started_at),
                    &mut |event| {
                        let _ = notify.send(job_event(event, options.normalize));
                    },
                )
                .await
                .map_err(|e| ServiceError::new(ErrorKind::Job, e))?;
                // サムネイルは表示のためだけのものなので、作れなくても処理は成功とする
                let thumbnail = make_thumbnail(&runner, &path, &dirs.thumbnails).await;
                let glow = match &thumbnail {
                    Some(thumbnail) => make_glow(&runner, thumbnail).await,
                    None => None,
                };
                Ok(JobOutput {
                    path,
                    thumbnail,
                    glow,
                })
            },
            on_event,
        );
        async move { flatten(result.await) }
    }
}

/// 入力画面のカードに出すサムネイルをダウンロードする。表示のためだけなので、失敗しても `None`。
/// 同じ動画のものが残っていれば使い回す
async fn download_card_thumbnail(info: &VideoInfo, dir: &Path) -> Option<PathBuf> {
    let url = select_thumbnail(info)?;
    std::fs::create_dir_all(dir).ok()?;
    // 拡張子は URL の末尾（問い合わせ部分を除く）から取る
    let extension = url
        .split(['?', '#'])
        .next()
        .and_then(|path| path.rsplit_once('.'))
        .map(|(_, ext)| ext)
        .filter(|ext| ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("jpg");
    // 動画の ID はファイル名に使える文字だけにする
    let id: String = info
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let dest = dir.join(format!("input-{id}.{extension}"));
    if !dest.exists() {
        let remote = HttpRemote::new().ok()?;
        if remote.download(url, &dest, |_, _| {}).await.is_err() {
            // 途中までのファイルを次回に使い回さないよう消す
            let _ = std::fs::remove_file(&dest);
            return None;
        }
    }
    Some(dest)
}

/// 完成した動画の中ほどの1コマをサムネイルとして `dir` に書き出す。失敗したら `None`
async fn make_thumbnail(runner: &Runner, video: &Path, dir: &Path) -> Option<PathBuf> {
    let duration = runner.probe_video(video).await.ok()?.duration_secs;
    std::fs::create_dir_all(dir).ok()?;
    let dest = dir.join(video.with_extension("png").file_name()?);
    runner
        .extract_thumbnail(video, duration / 2.0, &dest)
        .await
        .ok()?;
    Some(dest)
}

/// サムネイルから、完了画面のシアターブラーの画像を作る。表示のためだけなので、失敗したら `None`
async fn make_glow(runner: &Runner, thumbnail: &Path) -> Option<PathBuf> {
    let stem = thumbnail.file_stem()?.to_string_lossy();
    let dest = thumbnail.with_file_name(format!("{stem}-glow.png"));
    runner.make_glow(thumbnail, &dest).await.ok()?;
    Some(dest)
}

/// 共有の状態を取り出す。
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().expect("ロックを持ったまま panic しない")
}

/// 入力画面で取得済みの動画情報。URL が変わっていれば `None`
fn cached_info(last_info: &Mutex<Option<(String, VideoInfo)>>, url: &str) -> Option<VideoInfo> {
    lock(last_info)
        .as_ref()
        .filter(|(cached_url, _)| cached_url == url)
        .map(|(_, info)| info.clone())
}

/// 背景の処理の結果（panic を含む）を service のエラーにまとめる。
fn flatten<T>(result: Result<Result<T, ServiceError>, JoinError>) -> Result<T, ServiceError> {
    match result {
        Ok(inner) => inner,
        Err(e) => Err(ServiceError::new(ErrorKind::Crashed, e)),
    }
}
