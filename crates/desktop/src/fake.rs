//! 画面の確認用の偽の処理。YouTube へのアクセスや外部ツールの取得をせず、
//! 進行状況だけを時間をかけて通知する（プレビュー用の実行ファイルで使う）。

use std::cell::RefCell;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use audio_swapper_service::{
    AudioPreview, CacheEntry, CacheKind, ErrorKind, JobEvent, JobOutput, JobRequest, JobWarning,
    MuxerService, OffsetEstimate, PreviewMix, ServiceError, ToolsEvent, ToolsReport, VideoPreview,
    VideoSummary, Waveform,
};
use tokio::runtime::Runtime;
use tokio::time::sleep;

use crate::background::{Notifier, run_in_background};
use crate::output::AppDirs;

pub struct FakeService {
    runtime: Runtime,
    /// 自動の位置合わせの結果を、自信あり → 自信が低い → 手がかりなし の順に返すための回数
    alignment_calls: AtomicU8,
    /// 試聴（音は出さない）。再生を始めた時刻と、動画の時間での開始位置
    preview_started: RefCell<Option<(Instant, f64)>>,
}

/// 偽の置き場所（見た目の確認用なので、すべて一時フォルダに置く）
fn fake_dirs() -> AppDirs {
    let temp = std::env::temp_dir();
    AppDirs::installed(&temp, &temp, &temp)
}

/// 偽のシアターブラーの画像（偽のサムネイルと同じ色をぼかしたもの）。書き出せなければ `None`。
/// 本物と同じく、中央の 192 x 108 の周りに 96 の余白を持つ
fn fake_glow() -> Option<PathBuf> {
    let dir = fake_dirs().thumbnails;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("preview-glow.svg");
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="384" height="300" viewBox="0 0 384 300">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
<stop offset="0" stop-color="#2b48b0"/><stop offset="0.6" stop-color="#b03aa0"/><stop offset="1" stop-color="#ffc400"/>
</linearGradient>
<filter id="b" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="28"/></filter></defs>
<rect x="96" y="96" width="192" height="108" fill="url(#g)" filter="url(#b)"/>
</svg>"##;
    std::fs::write(&path, svg).ok()?;
    Some(path)
}

/// 紹介用のスクリーンショットを撮るための状態か（環境変数 AUDIO_SWAPPER_PREVIEW_CLEAN）。
/// 警告やエラーを出さず、確認用の印（「プレビュー」の表記）も付けない
fn clean() -> bool {
    std::env::var_os("AUDIO_SWAPPER_PREVIEW_CLEAN").is_some()
}

/// 偽の元動画の長さ（秒）。試聴はここで終わる
const FAKE_VIDEO_SECS: f64 = 38.0;

/// 偽のサムネイル（夜の街を思わせるグラデーションの 16:9 画像）。書き出せなければ `None`
fn fake_thumbnail() -> Option<PathBuf> {
    let dir = fake_dirs().thumbnails;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("preview-thumbnail.svg");
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180" viewBox="0 0 320 180">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
<stop offset="0" stop-color="#1b2a5a"/><stop offset="0.6" stop-color="#7a2a6e"/><stop offset="1" stop-color="#f5b100"/>
</linearGradient></defs>
<rect width="320" height="180" fill="url(#g)"/>
<circle cx="240" cy="60" r="28" fill="#ffffff" fill-opacity="0.5"/>
</svg>"##;
    std::fs::write(&path, svg).ok()?;
    Some(path)
}

/// 偽の元動画の音声は、音源より 1.2 秒遅れて同じ内容が始まる（自動で合わせると +57,600 標本）
const FAKE_REFERENCE_DELAY_PEAKS: usize = 120;

/// 偽の波形（10ms ごと）。`delay` 区間だけ遅れて同じ内容が始まる
fn fake_waveform(len: usize, delay: usize) -> Waveform {
    let peaks = (0..len)
        .map(|i| {
            let Some(k) = i.checked_sub(delay) else {
                return 0.02;
            };
            // ゆっくり変わる音量に、0.5 秒ごとの拍と細かな揺らぎを重ねる
            let swell = 0.35 + 0.25 * (k as f32 * 0.013).sin().abs();
            let beat = if k % 50 < 4 { 0.3 } else { 0.0 };
            let jitter = ((k as f32 * 12.9898).sin() * 43_758.547).fract().abs() * 0.15;
            (swell + beat + jitter).min(1.0)
        })
        .collect();
    Waveform {
        peaks,
        peaks_per_sec: 100,
    }
}

impl FakeService {
    pub fn new() -> Self {
        Self {
            runtime: tokio::runtime::Builder::new_multi_thread()
                .enable_time()
                .build()
                .expect("ランタイムを起動できる"),
            alignment_calls: AtomicU8::new(0),
            preview_started: RefCell::new(None),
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
                    title: if clean() {
                        "Shibuya Neon Rain — Night Drive".into()
                    } else {
                        "Shibuya Neon Rain — Night Drive（プレビュー）".into()
                    },
                    channel: Some("Tokyo Motion".into()),
                    duration_secs: Some(38.0),
                    width: Some(1920),
                    height: Some(1080),
                    fps: Some(60.0),
                    thumbnail: fake_thumbnail(),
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
                    // 紹介用では、40 秒の 48kHz / 24bit ステレオの WAV の大きさにする
                    size_bytes: if clean() {
                        11_520_000
                    } else {
                        std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
                    },
                    // 警告の表示と、ノーマライズを外せない状態（浮動小数点の音源）を確認できるようにする
                    warnings: if clean() {
                        Vec::new()
                    } else {
                        vec![
                            JobWarning::SampleRate { actual: 44100 },
                            JobWarning::FloatSamples { normalized: true },
                        ]
                    },
                    waveform: fake_waveform(4_000, 0),
                })
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))?
        }
    }

    fn load_reference(
        &self,
        url: String,
    ) -> impl Future<Output = Result<Option<Waveform>, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                sleep(Duration::from_millis(1_500)).await;
                // URL の文字で、音声の無い動画・取得の失敗を確認できるようにする
                if url.contains("noaudio") {
                    return Ok(None);
                }
                if url.contains("referror") {
                    return Err(ServiceError::new(
                        ErrorKind::ReferenceAudio,
                        "preview error",
                    ));
                }
                Ok(Some(fake_waveform(3_800, FAKE_REFERENCE_DELAY_PEAKS)))
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))?
        }
    }

    fn measure_gain(
        &self,
        _audio: PathBuf,
        _duration_secs: f64,
    ) -> impl Future<Output = Result<f64, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            |_: Notifier<()>| async move {
                sleep(Duration::from_millis(300)).await;
                -3.5
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))
        }
    }

    fn estimate_offset(
        &self,
        _url: String,
        _audio: PathBuf,
    ) -> impl Future<Output = Result<Option<OffsetEstimate>, ServiceError>> {
        // それぞれの場合の表示を確認できるよう、自信あり → 自信が低い → 手がかりなし の順に返す
        let call = self.alignment_calls.fetch_add(1, Ordering::Relaxed) % 3;
        let task = run_in_background(
            self.runtime.handle(),
            move |_: Notifier<()>| async move {
                sleep(Duration::from_millis(900)).await;
                (call < 2).then_some(OffsetEstimate {
                    samples: FAKE_REFERENCE_DELAY_PEAKS as i64 * 480,
                    confident: call == 0,
                })
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))
        }
    }

    fn prepare_preview(
        &self,
        _url: String,
        _audio: PathBuf,
    ) -> impl Future<Output = Result<(), ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            |_: Notifier<()>| async move {
                sleep(Duration::from_millis(300)).await;
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))
        }
    }

    fn play_preview(&self, from_secs: f64, _mix: PreviewMix) -> Result<(), ServiceError> {
        *self.preview_started.borrow_mut() = Some((Instant::now(), from_secs));
        Ok(())
    }

    fn set_preview_mix(&self, _mix: PreviewMix) {}

    fn stop_preview(&self) {
        *self.preview_started.borrow_mut() = None;
    }

    fn preview_position(&self) -> Option<f64> {
        let (started, from) = (*self.preview_started.borrow())?;
        let position = from + started.elapsed().as_secs_f64();
        (position < FAKE_VIDEO_SECS).then_some(position)
    }

    fn check_app_update(&self) -> impl Future<Output = Option<String>> {
        // 見た目の確認用。環境変数 AUDIO_SWAPPER_PREVIEW_UPDATE があるときだけ、新しい版があることにする
        let available = std::env::var_os("AUDIO_SWAPPER_PREVIEW_UPDATE").is_some();
        async move { available.then(|| "https://spideraircrafts.github.io/audio-swapper/".to_string()) }
    }

    fn cache_usage(&self) -> impl Future<Output = Result<Vec<CacheEntry>, ServiceError>> {
        let task = run_in_background(
            self.runtime.handle(),
            |_: Notifier<()>| async move {
                sleep(Duration::from_millis(400)).await;
                [
                    (CacheKind::Thumbnails, 1_240_000),
                    (CacheKind::Work, 186_400_000),
                    (CacheKind::YtDlp, 52_000),
                    (CacheKind::Deno, 3_910_000),
                ]
                .map(|(kind, bytes)| CacheEntry { kind, bytes })
                .to_vec()
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))
        }
    }

    fn clear_cache(&self) -> impl Future<Output = Result<u64, ServiceError>> {
        // 何も消さず、消している間の表示を確かめられるよう少し待つ
        let task = run_in_background(
            self.runtime.handle(),
            |_: Notifier<()>| async move {
                sleep(Duration::from_millis(1500)).await;
                191_602_000
            },
            |_| {},
        );
        async move {
            task.await
                .map_err(|e| ServiceError::new(ErrorKind::Crashed, e))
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
                if !clean() {
                    let _ = notify.send(JobEvent::Warning(JobWarning::MuxedFallback));
                }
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
                let dir = fake_dirs().output;
                std::fs::create_dir_all(&dir)
                    .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                let name = if clean() {
                    "Shibuya Neon Rain — Night Drive_20261205-213000.mkv"
                } else {
                    "プレビュー_ダミー.mkv"
                };
                let path = dir.join(name);
                std::fs::write(&path, b"")
                    .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                if clean() {
                    // 完了画面に出す大きさを、実際の動画らしくする（中身は書かずに長さだけ伸ばす）
                    std::fs::File::options()
                        .write(true)
                        .open(&path)
                        .and_then(|f| f.set_len(286_400_000))
                        .map_err(|e| ServiceError::new(ErrorKind::OutputDir, e))?;
                }
                Ok(JobOutput {
                    path,
                    thumbnail: fake_thumbnail(),
                    glow: fake_glow(),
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
