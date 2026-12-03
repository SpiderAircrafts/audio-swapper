//! 画面と処理（[`MuxerService`]）のつなぎ込み。
//!
//! 環境に依存する操作（クリップボード・ファイル選択・既定のアプリで開く・窓操作）は
//! 実装側（デスクトップ版など）が受け持ち、このコントローラーのメソッドを呼ぶ。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use audio_swapper_service::{
    ErrorKind, JobEvent, JobOptions, JobRequest, JobWarning, MuxerService, ServiceError,
    ToolsEvent, Waveform,
};
use slint::{ComponentHandle, JoinHandle, ModelRc, SharedString, VecModel};

use crate::format::{
    SEPARATOR, Status, audio_meta, is_toast_warning, job_status, requires_normalize,
    signed_samples, size, tools_status, video_meta,
};
use crate::progress::{JobProgress, ToolsProgress};
use crate::waveform::{MAX_COLUMNS, columns, path_commands};
use crate::{AppWindow, Format, Messages, Screen};

/// 動画情報・音源の取得状態（画面の video-state / audio-state と対応）
mod state {
    pub const NONE: i32 = 0;
    pub const LOADING: i32 = 1;
    pub const READY: i32 = 2;
    pub const FAILED: i32 = 3;
}

/// 元動画の音声の取得状態（画面の reference-state と対応）
mod reference {
    pub const LOADING: i32 = 0;
    pub const READY: i32 = 1;
    pub const NONE: i32 = 2;
    pub const FAILED: i32 = 3;
}

/// 自動で合わせる処理の状態（画面の auto-state と対応）
mod auto {
    pub const IDLE: i32 = 0;
    pub const RUNNING: i32 = 1;
    pub const NOT_FOUND: i32 = 2;
    pub const LOW_CONFIDENCE: i32 = 3;
}

/// 音源カードの波形の列数（カードの横幅いっぱいに足りる程度）
const CARD_WAVE_COLUMNS: usize = 600;

/// 位置合わせ画面の目印のハンドルの最初の位置（動画の長さに対する割合）
const INITIAL_HANDLE_RATIO: f32 = 0.1;

#[derive(Default)]
struct State {
    tools_ready: bool,
    /// 取得済みの動画情報の URL
    video_url: Option<String>,
    /// 取得の世代。取得中に入力が変わった場合、古い結果を捨てるために使う
    video_generation: u64,
    /// 動画の長さ（秒）。位置合わせ画面の横幅の基準にする
    video_duration: Option<f64>,
    audio: Option<PathBuf>,
    audio_generation: u64,
    audio_waveform: Option<Waveform>,
    /// ノーマライズを外せない音源（浮動小数点）か
    audio_requires_normalize: bool,
    /// 位置合わせ画面を用意した動画と音源の組。組が変わったら合わせ直す
    aligned_for: Option<(String, PathBuf)>,
    /// 位置合わせ画面で実行中の処理（元動画の音声の取得・音量の測定・自動の推定）
    align_tasks: Vec<JoinHandle<()>>,
    /// 実行中の作成処理。中断（キャンセル）に使う
    job: Option<JoinHandle<()>>,
    /// 作成中の処理で音源をずらした量（完了画面に出す）
    job_offset: i64,
}

pub struct Controller<S> {
    app: slint::Weak<AppWindow>,
    service: Rc<S>,
    state: RefCell<State>,
}

impl<S: MuxerService + 'static> Controller<S> {
    /// 画面の操作を処理へつなぐ。環境に依存する操作は呼び出し側でつなぐこと
    pub fn new(app: &AppWindow, service: S) -> Rc<Self> {
        let controller = Rc::new(Self {
            app: app.as_weak(),
            service: Rc::new(service),
            state: RefCell::default(),
        });

        let c = Rc::downgrade(&controller);
        app.on_url_confirmed(move |url| {
            if let Some(c) = c.upgrade() {
                c.confirm_url(url.to_string());
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_url_cleared(move || {
            if let Some(c) = c.upgrade() {
                c.clear_url();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_audio_dropped(move |data| {
            let path = data
                .file_paths()
                .ok()
                .and_then(|mut p| p.next().map(PathBuf::from));
            if let (Some(c), Some(path)) = (c.upgrade(), path) {
                c.select_audio(path);
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_audio_cleared(move || {
            if let Some(c) = c.upgrade() {
                c.clear_audio();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_open_align(move || {
            if let Some(c) = c.upgrade() {
                c.open_align();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_auto_align(move || {
            if let Some(c) = c.upgrade() {
                c.auto_align();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_back_to_input(move || {
            if let Some(c) = c.upgrade() {
                c.back_to_input();
            }
        });
        app.global::<Format>()
            .on_signed_samples(|samples| signed_samples(i64::from(samples)).into());
        let c = Rc::downgrade(&controller);
        app.on_start_job(move || {
            if let Some(c) = c.upgrade() {
                c.start_job();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_cancel_job(move || {
            if let Some(c) = c.upgrade() {
                c.cancel_job();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_new_job(move || {
            if let Some(c) = c.upgrade() {
                c.new_job();
            }
        });
        controller
    }

    /// 外部ツールを用意する。ダウンロードが必要なときだけ準備中画面を出す
    pub fn start(self: &Rc<Self>) {
        let this = Rc::clone(self);
        let mut progress = ToolsProgress::default();
        let app = self.app.clone();
        let service = Rc::clone(&self.service);
        let on_event = move |event: ToolsEvent| {
            let Some(app) = app.upgrade() else { return };
            if matches!(event, ToolsEvent::Planned { .. }) {
                app.set_screen(Screen::Preparing);
            }
            app.set_prep_progress(progress.apply(&event) as f32);
            if let Some(status) = tools_status(&event) {
                app.set_prep_status(status_text(&app, &status));
            }
        };
        spawn(async move {
            let result = service.prepare_tools(on_event).await;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match result {
                Ok(report) => {
                    if let Some(reason) = report.check_failed {
                        let text = app
                            .global::<Messages>()
                            .invoke_toast_tools_check_failed(reason.into());
                        show_toast(&app, ToastKind::Warning, text);
                    }
                    this.state.borrow_mut().tools_ready = true;
                }
                Err(e) => show_toast(&app, ToastKind::Error, error_text(&app, &e)),
            }
            if app.get_screen() == Screen::Preparing {
                app.set_screen(Screen::Input);
            }
            this.refresh_next();
        });
    }

    /// URL の確定（貼り付け直後、または Enter / 確定ボタン）。動画情報を取得して表示する
    pub fn confirm_url(self: &Rc<Self>, url: String) {
        let url = url.trim().to_string();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if url.is_empty() {
            return;
        }
        if self.state.borrow().video_url.as_deref() == Some(&url)
            && app.get_video_state() == state::READY
        {
            return;
        }
        app.set_url_text(url.clone().into());
        let generation = {
            let mut s = self.state.borrow_mut();
            s.video_url = None;
            s.video_generation += 1;
            s.video_generation
        };
        app.set_video_thumbnail(slint::Image::default());
        app.set_video_state(state::LOADING);
        self.refresh_next();

        let this = Rc::clone(self);
        let service = Rc::clone(&self.service);
        spawn(async move {
            let result = service.inspect_video(url.clone()).await;
            if this.state.borrow().video_generation != generation {
                return; // 取得中に入力が変わった
            }
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match result {
                Ok(video) => {
                    app.set_video_title(video.title.clone().into());
                    app.set_video_meta(video_meta(&video).into());
                    // サムネイルは表示のためだけなので、読み込めなければ出さない
                    let thumbnail = video
                        .thumbnail
                        .as_ref()
                        .and_then(|path| slint::Image::load_from_path(path).ok())
                        .unwrap_or_default();
                    app.set_video_thumbnail(thumbnail);
                    app.set_video_state(state::READY);
                    let mut s = this.state.borrow_mut();
                    s.video_url = Some(url);
                    s.video_duration = video.duration_secs;
                }
                Err(e) => {
                    app.set_video_title(app.global::<Messages>().invoke_video_failed_title());
                    app.set_video_meta(error_text(&app, &e));
                    app.set_video_state(state::FAILED);
                }
            }
            this.refresh_next();
        });
    }

    pub fn clear_url(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        {
            let mut s = self.state.borrow_mut();
            s.video_url = None;
            s.video_generation += 1;
        }
        app.set_url_text(SharedString::new());
        app.set_video_state(state::NONE);
        self.refresh_next();
    }

    /// 音源の指定（ドロップ・ファイル選択）。音声を解析して表示する
    pub fn select_audio(self: &Rc<Self>, path: PathBuf) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let generation = {
            let mut s = self.state.borrow_mut();
            s.audio = None;
            s.audio_generation += 1;
            s.audio_generation
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        app.set_audio_name(name.into());
        app.set_audio_warnings(ModelRc::default());
        app.set_audio_state(state::LOADING);
        self.refresh_next();

        let this = Rc::clone(self);
        let service = Rc::clone(&self.service);
        spawn(async move {
            let result = service.inspect_audio(path.clone()).await;
            if this.state.borrow().audio_generation != generation {
                return; // 解析中に別の音源が指定された
            }
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match result {
                Ok(audio) => {
                    app.set_audio_name(audio.file_name.clone().into());
                    app.set_audio_meta(audio_meta(&audio).into());
                    let warnings: Vec<SharedString> = audio
                        .warnings
                        .iter()
                        .map(|w| warning_text(&app, w))
                        .collect();
                    app.set_audio_warnings(ModelRc::new(VecModel::from(warnings)));
                    let card_wave = columns(&audio.waveform.peaks, CARD_WAVE_COLUMNS);
                    app.set_audio_wave_path(path_commands(&card_wave).into());
                    app.set_audio_state(state::READY);
                    let mut s = this.state.borrow_mut();
                    s.audio = Some(path);
                    s.audio_requires_normalize = requires_normalize(&audio);
                    s.audio_waveform = Some(audio.waveform);
                }
                Err(e) => {
                    app.set_audio_meta(error_text(&app, &e));
                    app.set_audio_state(state::FAILED);
                }
            }
            this.refresh_next();
        });
    }

    pub fn clear_audio(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        {
            let mut s = self.state.borrow_mut();
            s.audio = None;
            s.audio_generation += 1;
        }
        app.set_audio_warnings(ModelRc::default());
        app.set_audio_state(state::NONE);
        self.refresh_next();
    }

    /// 位置合わせ画面を開く（入力画面の次へ矢印）。
    ///
    /// 動画と音源の組が前回と同じなら、合わせた状態をそのまま残す。組が変わったら
    /// ずらす量などを戻し、元動画の音声の取得と、ノーマライズの下げ幅の測定を始める
    pub fn open_align(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (Some(url), Some(audio)) = ({
            let s = self.state.borrow();
            (s.video_url.clone(), s.audio.clone())
        }) else {
            return;
        };
        app.set_screen(Screen::Align);
        let key = (url.clone(), audio.clone());
        // 取得に失敗していた場合は取得し直す
        if self.state.borrow().aligned_for.as_ref() == Some(&key)
            && app.get_reference_state() != reference::FAILED
        {
            return;
        }

        let (waveform, duration, locked) = {
            let mut s = self.state.borrow_mut();
            // 前の組の取得・推定は結果を使わないため止める
            for task in s.align_tasks.drain(..) {
                task.abort();
            }
            s.aligned_for = Some(key);
            let waveform = s.audio_waveform.clone().unwrap_or_default();
            let duration = s
                .video_duration
                .filter(|d| *d > 0.0)
                .unwrap_or_else(|| waveform.duration_secs());
            (waveform, duration, s.audio_requires_normalize)
        };
        app.set_align_duration(duration as f32);
        app.set_audio_path(path_commands(&columns(&waveform.peaks, MAX_COLUMNS)).into());
        app.set_audio_duration(waveform.duration_secs() as f32);
        app.set_align_offset(0);
        app.set_handle_ratio(INITIAL_HANDLE_RATIO);
        app.set_normalize(true);
        app.set_normalize_locked(locked);
        app.set_normalized_gain(1.0);
        app.set_auto_state(auto::IDLE);
        app.set_reference_state(reference::LOADING);

        let this = Rc::clone(self);
        let service = Rc::clone(&self.service);
        let load = spawn(async move {
            let result = service.load_reference(url).await;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match result {
                Ok(Some(waveform)) => {
                    let commands = path_commands(&columns(&waveform.peaks, MAX_COLUMNS));
                    app.set_reference_path(commands.into());
                    app.set_reference_duration(waveform.duration_secs() as f32);
                    app.set_reference_state(reference::READY);
                }
                Ok(None) => app.set_reference_state(reference::NONE),
                Err(e) => {
                    app.set_reference_state(reference::FAILED);
                    show_toast(&app, ToastKind::Error, error_text(&app, &e));
                }
            }
        });

        let this = Rc::clone(self);
        let service = Rc::clone(&self.service);
        let measure = spawn(async move {
            // 測れなくても位置合わせはできるため、波形の高さを変えないだけにする
            let Ok(gain_db) = service.measure_gain(audio, duration).await else {
                return;
            };
            if let Some(app) = this.app.upgrade() {
                let gain = 10_f64.powf(gain_db / 20.0).clamp(0.0, 1.0);
                app.set_normalized_gain(gain as f32);
            }
        });
        self.state.borrow_mut().align_tasks.extend([load, measure]);
    }

    /// 自動で合わせる（位置合わせ画面）。決めきれなければ、その旨をボタンの横に出す
    pub fn auto_align(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some((url, audio)) = self.state.borrow().aligned_for.clone() else {
            return;
        };
        app.set_auto_state(auto::RUNNING);
        let this = Rc::clone(self);
        let service = Rc::clone(&self.service);
        let task = spawn(async move {
            let result = service.estimate_offset(url, audio).await;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match result {
                Ok(Some(estimate)) => {
                    app.set_align_offset(clamp_to_i32(estimate.samples));
                    // 際立たない場合も候補の位置へ動かし、自信が低いことを知らせる
                    app.set_auto_state(if estimate.confident {
                        auto::IDLE
                    } else {
                        auto::LOW_CONFIDENCE
                    });
                }
                Ok(None) => app.set_auto_state(auto::NOT_FOUND),
                Err(e) => {
                    app.set_auto_state(auto::IDLE);
                    show_toast(&app, ToastKind::Error, error_text(&app, &e));
                }
            }
        });
        self.state.borrow_mut().align_tasks.push(task);
    }

    /// 入力画面へ戻る（位置合わせ画面）。合わせた状態は、動画と音源が同じなら残る
    pub fn back_to_input(self: &Rc<Self>) {
        if let Some(app) = self.app.upgrade() {
            app.set_screen(Screen::Input);
        }
    }

    /// 作成を始める（位置合わせ画面の次へ矢印）
    pub fn start_job(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (Some(url), Some(audio)) = ({
            let s = self.state.borrow();
            (s.video_url.clone(), s.audio.clone())
        }) else {
            return;
        };
        let options = JobOptions {
            upscale: app.get_upscale(),
            // 外せない音源では、画面の状態にかかわらずノーマライズする
            normalize: app.get_normalize() || self.state.borrow().audio_requires_normalize,
            audio_offset_samples: i64::from(app.get_align_offset()),
        };
        self.state.borrow_mut().job_offset = options.audio_offset_samples;
        let mut progress = JobProgress::new(&options);
        app.set_job_progress(0.0);
        app.set_job_status(app.global::<Messages>().invoke_status_job_starting());
        app.set_screen(Screen::Creating);

        let weak = self.app.clone();
        let on_event = move |event| {
            let Some(app) = weak.upgrade() else { return };
            if let JobEvent::Warning(warning) = &event
                && is_toast_warning(warning)
            {
                let text = warning_text(&app, warning);
                show_toast(&app, ToastKind::Warning, text);
            }
            app.set_job_progress(progress.apply(&event) as f32);
            if let Some(status) = job_status(&event) {
                app.set_job_status(status_text(&app, &status));
            }
        };
        let request = JobRequest {
            url,
            audio,
            options,
        };
        let service = Rc::clone(&self.service);
        let this = Rc::clone(self);
        let handle = spawn(async move {
            let result = service.run(request, on_event).await;
            this.state.borrow_mut().job = None;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match result {
                Ok(output) => {
                    app.set_job_progress(1.0);
                    let name = output
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    app.set_output_name(name.into());
                    let mut meta = std::fs::metadata(&output.path)
                        .map(|m| size(m.len()))
                        .unwrap_or_default();
                    let offset = this.state.borrow().job_offset;
                    if offset != 0 {
                        let text = app
                            .global::<Messages>()
                            .invoke_done_offset(signed_samples(offset).into());
                        meta = format!("{meta}{SEPARATOR}{text}");
                    }
                    app.set_output_meta(meta.into());
                    app.set_thumbnail(
                        output
                            .thumbnail
                            .and_then(|t| slint::Image::load_from_path(&t).ok())
                            .unwrap_or_default(),
                    );
                    let mut data = slint::DataTransfer::default();
                    data.set_file_paths([output.path.clone()]);
                    app.set_output_data(data);
                    app.set_screen(Screen::Done);
                }
                Err(e) => {
                    // 合わせた状態を残したまま、作成を始める前の画面へ戻す
                    app.set_screen(Screen::Align);
                    show_toast(&app, ToastKind::Error, error_text(&app, &e));
                }
            }
        });
        self.state.borrow_mut().job = Some(handle);
    }

    /// 作成を中断する（作成中画面のキャンセル）。外部ツールも停止し、作成を始める前の
    /// 位置合わせ画面へ戻る
    pub fn cancel_job(self: &Rc<Self>) {
        if let Some(job) = self.state.borrow_mut().job.take() {
            job.abort();
        }
        if let Some(app) = self.app.upgrade() {
            app.set_screen(Screen::Align);
        }
    }

    /// 新しく作る（完了画面）。入力を空にして入力画面へ戻る
    pub fn new_job(self: &Rc<Self>) {
        self.clear_url();
        self.clear_audio();
        // 同じ動画と音源を選び直しても、位置合わせは最初からやり直す
        self.state.borrow_mut().aligned_for = None;
        if let Some(app) = self.app.upgrade() {
            app.set_screen(Screen::Input);
        }
    }

    fn refresh_next(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = self.state.borrow();
        app.set_next_ready(s.tools_ready && s.video_url.is_some() && s.audio.is_some());
    }
}

/// 画面の整数（32bit）に収まるよう丸める。ずらす量は 48kHz で約12時間分まで表せるので足りる
fn clamp_to_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn spawn<F: std::future::Future<Output = ()> + 'static>(future: F) -> JoinHandle<()> {
    slint::spawn_local(future).expect("イベントループの開始後に呼ばれる")
}

/// 段階に応じた文言を翻訳ファイルから引く
fn status_text(app: &AppWindow, status: &Status) -> SharedString {
    let m = app.global::<Messages>();
    match status {
        Status::ToolsChecking => m.invoke_status_tools_checking(),
        Status::ToolsDownloading { name } => m.invoke_status_tools_downloading(name.into()),
        Status::FetchingInfo => m.invoke_status_job_fetching_info(),
        Status::Downloading => m.invoke_status_job_downloading(),
        Status::Analyzing => m.invoke_status_job_analyzing(),
        Status::MeasuringLoudness => m.invoke_status_job_measuring_loudness(),
        Status::Muxing => m.invoke_status_job_muxing(),
    }
}

/// 処理の失敗を、種類に応じた文言（翻訳ファイル）に詳細を差し込んで表す
fn error_text(app: &AppWindow, error: &ServiceError) -> SharedString {
    let m = app.global::<Messages>();
    let detail: SharedString = error.detail.as_str().into();
    match &error.kind {
        ErrorKind::UnsupportedPlatform => m.invoke_error_unsupported_platform(detail),
        ErrorKind::Runtime => m.invoke_error_runtime(detail),
        ErrorKind::ToolsUnavailable { dir } => m.invoke_error_tools_unavailable(dir.into(), detail),
        ErrorKind::VideoInfo => m.invoke_error_video_info(detail),
        ErrorKind::AudioUnreadable => m.invoke_error_audio_unreadable(detail),
        ErrorKind::AudioUnsupported => m.invoke_error_audio_unsupported(detail),
        ErrorKind::OutputDir => m.invoke_error_output_dir(detail),
        ErrorKind::ReferenceAudio => m.invoke_error_reference_audio(detail),
        ErrorKind::Alignment => m.invoke_error_alignment(detail),
        ErrorKind::Preview => m.invoke_error_preview(detail),
        ErrorKind::Job => m.invoke_error_job(detail),
        ErrorKind::Crashed => m.invoke_error_crashed(detail),
    }
}

/// 画面下部の通知の種類（画面の toast-kind と対応）
#[derive(Clone, Copy)]
enum ToastKind {
    Error = 0,
    Warning = 1,
}

/// 画面下部に通知を出す。種類を先に設定してから文言を出す
fn show_toast(app: &AppWindow, kind: ToastKind, text: SharedString) {
    app.set_toast_kind(kind as i32);
    app.set_toast_message(text);
}

/// 警告の文言を翻訳ファイルから引く
fn warning_text(app: &AppWindow, warning: &JobWarning) -> SharedString {
    let m = app.global::<Messages>();
    match warning {
        JobWarning::MuxedFallback => m.invoke_warning_muxed_fallback(),
        JobWarning::LossyAudio { codec } => m.invoke_warning_lossy_audio(codec.into()),
        JobWarning::SampleRate { actual } => {
            m.invoke_warning_sample_rate(actual.to_string().into())
        }
        JobWarning::BitDepth { actual } => m.invoke_warning_bit_depth(actual.to_string().into()),
        JobWarning::FloatSamples { normalized } => m.invoke_warning_float_samples(*normalized),
    }
}
