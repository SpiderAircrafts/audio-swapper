//! 画面と処理（[`MuxerService`]）のつなぎ込み。
//!
//! 環境に依存する操作（クリップボード・ファイル選択・既定のアプリで開く・窓操作）は
//! 実装側（デスクトップ版など）が受け持ち、このコントローラーのメソッドを呼ぶ。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use audio_swapper_service::{
    ErrorKind, JobEvent, JobOptions, JobRequest, JobWarning, MuxerService, ServiceError, ToolsEvent,
};
use slint::{ComponentHandle, JoinHandle, ModelRc, SharedString, VecModel};

use crate::format::{
    Status, audio_meta, is_toast_warning, job_status, size, tools_status, video_meta,
};
use crate::progress::{JobProgress, ToolsProgress};
use crate::{AppWindow, Messages, Screen};

/// 動画情報・音源の取得状態（画面の video-state / audio-state と対応）
mod state {
    pub const NONE: i32 = 0;
    pub const LOADING: i32 = 1;
    pub const READY: i32 = 2;
    pub const FAILED: i32 = 3;
}

#[derive(Default)]
struct State {
    tools_ready: bool,
    /// 取得済みの動画情報の URL
    video_url: Option<String>,
    /// 取得の世代。取得中に入力が変わった場合、古い結果を捨てるために使う
    video_generation: u64,
    audio: Option<PathBuf>,
    audio_generation: u64,
    /// 実行中の作成処理。中断（キャンセル）に使う
    job: Option<JoinHandle<()>>,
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
                    app.set_video_state(state::READY);
                    this.state.borrow_mut().video_url = Some(url);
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
                    app.set_audio_state(state::READY);
                    this.state.borrow_mut().audio = Some(path);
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

    /// 作成を始める（入力画面の次へ矢印）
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
            // 第1段階ではノーマライズの切り替えを画面に出さず、常に有効にする
            normalize: true,
            audio_offset_samples: 0,
        };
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
                    let meta = std::fs::metadata(&output.path)
                        .map(|m| size(m.len()))
                        .unwrap_or_default();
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
                    app.set_screen(Screen::Input);
                    show_toast(&app, ToastKind::Error, error_text(&app, &e));
                }
            }
        });
        self.state.borrow_mut().job = Some(handle);
    }

    /// 作成を中断する（作成中画面のキャンセル）。外部ツールも停止する
    pub fn cancel_job(self: &Rc<Self>) {
        if let Some(job) = self.state.borrow_mut().job.take() {
            job.abort();
        }
        if let Some(app) = self.app.upgrade() {
            app.set_screen(Screen::Input);
        }
    }

    /// 新しく作る（完了画面）。入力を空にして入力画面へ戻る
    pub fn new_job(self: &Rc<Self>) {
        self.clear_url();
        self.clear_audio();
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
