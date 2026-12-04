//! 画面と処理（[`MuxerService`]）のつなぎ込み。
//!
//! 環境に依存する操作（クリップボード・ファイル選択・既定のアプリで開く・窓操作）は
//! 実装側（デスクトップ版など）が受け持ち、このコントローラーのメソッドを呼ぶ。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use audio_swapper_service::{
    CacheEntry, CacheKind, ErrorKind, JobEvent, JobOptions, JobRequest, JobWarning, MuxerService,
    PreviewMix, ServiceError, ToolsEvent, Waveform,
};
use slint::{ComponentHandle, JoinHandle, ModelRc, SharedString, VecModel};

use crate::format::{
    SEPARATOR, Status, audio_meta, is_toast_warning, job_status, requires_normalize,
    signed_samples, size, tools_status, video_meta,
};
use crate::progress::{JobProgress, ToolsProgress};
use crate::waveform::{MAX_COLUMNS, columns, path_commands};
use crate::{AppWindow, CacheRow, Format, Messages, Screen};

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
    /// 試聴の音を準備した動画と音源の組
    preview_prepared_for: Option<(String, PathBuf)>,
    /// 試聴中に再生位置を画面へ反映するタイマー（止めると破棄する）
    preview_timer: Option<slint::Timer>,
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
        app.on_toggle_play(move || {
            if let Some(c) = c.upgrade() {
                c.toggle_play();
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
        let c = Rc::downgrade(&controller);
        app.on_open_cache(move || {
            if let Some(c) = c.upgrade() {
                c.open_cache();
            }
        });
        let c = Rc::downgrade(&controller);
        app.on_clear_cache(move || {
            if let Some(c) = c.upgrade() {
                c.clear_cache();
            }
        });
        app.set_app_version(env!("CARGO_PKG_VERSION").into());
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
        self.check_app_update();
    }

    /// アプリの新しい版を確かめ、あれば入力画面に「更新があります」を出す
    fn check_app_update(self: &Rc<Self>) {
        let this = Rc::clone(self);
        spawn(async move {
            let Some(url) = this.service.check_app_update().await else {
                return;
            };
            if let Some(app) = this.app.upgrade() {
                app.set_update_url(url.into());
            }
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

        self.stop_preview();
        let (waveform, duration, locked) = {
            let mut s = self.state.borrow_mut();
            // 前の組の取得・推定は結果を使わないため止める
            for task in s.align_tasks.drain(..) {
                task.abort();
            }
            s.aligned_for = Some(key);
            // 元動画の音声を取得し直すため、試聴の音も読み込み直す
            s.preview_prepared_for = None;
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

    /// キャッシュの削除のダイアログを開き、消すものの大きさを調べて出す
    pub fn open_cache(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.set_cache_state(cache::MEASURING);
        let this = Rc::clone(self);
        spawn(async move {
            let result = this.service.cache_usage().await;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            // 調べている間に閉じられていたら出さない
            if app.get_cache_state() != cache::MEASURING {
                return;
            }
            match result {
                Ok(entries) => {
                    let rows: Vec<CacheRow> = entries
                        .iter()
                        .map(|entry| CacheRow {
                            kind: cache_kind_index(entry.kind),
                            size: size(entry.bytes).into(),
                        })
                        .collect();
                    app.set_cache_rows(ModelRc::new(VecModel::from(rows)));
                    app.set_cache_total(size(total_bytes(&entries)).into());
                    app.set_cache_state(cache::READY);
                }
                Err(e) => {
                    app.set_cache_state(cache::CLOSED);
                    show_toast(&app, ToastKind::Error, error_text(&app, &e));
                }
            }
        });
    }

    /// キャッシュを削除する。終わったらダイアログを閉じて知らせる
    pub fn clear_cache(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.set_cache_state(cache::CLEARING);
        let this = Rc::clone(self);
        spawn(async move {
            let result = this.service.clear_cache().await;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            app.set_cache_state(cache::CLOSED);
            match result {
                Ok(_) => {
                    let text = app.global::<Messages>().invoke_toast_cache_cleared();
                    show_toast(&app, ToastKind::Success, text);
                }
                Err(e) => show_toast(&app, ToastKind::Error, error_text(&app, &e)),
            }
        });
    }

    /// 入力画面へ戻る（位置合わせ画面）。合わせた状態は、動画と音源が同じなら残る
    pub fn back_to_input(self: &Rc<Self>) {
        self.stop_preview();
        if let Some(app) = self.app.upgrade() {
            app.set_screen(Screen::Input);
        }
    }

    /// 試聴の再生・停止を切り替える（位置合わせ画面の再生ボタン・スペースキー）。
    /// 初めて鳴らすときは、元動画の音声と音源を読み込んでから再生する
    pub fn toggle_play(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if app.get_playing() {
            self.stop_preview();
            return;
        }
        // 元動画の音声を読み込み終えるまでは鳴らさない（元動画の音声を含めて準備するため）
        if app.get_preview_preparing() || app.get_reference_state() == reference::LOADING {
            return;
        }
        let Some(key) = self.state.borrow().aligned_for.clone() else {
            return;
        };
        if self.state.borrow().preview_prepared_for.as_ref() == Some(&key) {
            self.play_preview();
            return;
        }
        app.set_preview_preparing(true);
        let this = Rc::clone(self);
        let service = Rc::clone(&self.service);
        let task = spawn(async move {
            let (url, audio) = key.clone();
            let result = service.prepare_preview(url, audio).await;
            let Some(app) = this.app.upgrade() else {
                return;
            };
            app.set_preview_preparing(false);
            match result {
                Ok(()) => {
                    this.state.borrow_mut().preview_prepared_for = Some(key);
                    this.play_preview();
                }
                Err(e) => show_toast(&app, ToastKind::Error, error_text(&app, &e)),
            }
        });
        self.state.borrow_mut().align_tasks.push(task);
    }

    /// 目印のハンドルの位置から試聴を再生し、再生位置と重ね方を定期的に画面とやり取りする
    fn play_preview(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let from = f64::from(app.get_handle_ratio()) * f64::from(app.get_align_duration());
        if let Err(e) = self.service.play_preview(from, preview_mix(&app)) {
            show_toast(&app, ToastKind::Error, error_text(&app, &e));
            return;
        }
        app.set_play_position(from as f32);
        app.set_playing(true);
        let timer = slint::Timer::default();
        let this = Rc::downgrade(self);
        timer.start(slint::TimerMode::Repeated, PREVIEW_TICK, move || {
            let Some(this) = this.upgrade() else {
                return;
            };
            let Some(app) = this.app.upgrade() else {
                return;
            };
            match this.service.preview_position() {
                Some(position) => {
                    app.set_play_position(position as f32);
                    // 再生中に変えたずらす量・混ぜ具合なども、すぐに音へ反映する
                    this.service.set_preview_mix(preview_mix(&app));
                }
                // 最後まで再生した
                None => this.stop_preview(),
            }
        });
        self.state.borrow_mut().preview_timer = Some(timer);
    }

    /// 試聴を止める。目印のハンドルは動かさない（同じ箇所を繰り返し聴き比べられるように）
    fn stop_preview(&self) {
        self.service.stop_preview();
        // タイマー自身の処理から呼ばれることがあるため、破棄せず止めるだけにする
        // （次に再生するときに置き換える）
        if let Some(timer) = &self.state.borrow().preview_timer {
            timer.stop();
        }
        if let Some(app) = self.app.upgrade() {
            app.set_playing(false);
        }
    }

    /// 作成を始める（位置合わせ画面の次へ矢印）
    pub fn start_job(self: &Rc<Self>) {
        self.stop_preview();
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
                    // サムネイルとシアターブラーは表示のためだけなので、読み込めなければ出さない
                    let load = |path: Option<PathBuf>| {
                        path.and_then(|p| slint::Image::load_from_path(&p).ok())
                            .unwrap_or_default()
                    };
                    app.set_thumbnail(load(output.thumbnail));
                    app.set_output_glow(load(output.glow));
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
        self.stop_preview();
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

/// 試聴中に再生位置と重ね方を画面とやり取りする間隔（画面の書き換えに足りる程度）
const PREVIEW_TICK: std::time::Duration = std::time::Duration::from_millis(30);

/// 画面の状態から、試聴の重ね方を求める
fn preview_mix(app: &AppWindow) -> PreviewMix {
    PreviewMix {
        offset_samples: i64::from(app.get_align_offset()),
        balance: app.get_preview_balance(),
        split: app.get_preview_split(),
        // ノーマライズするなら、出力と同じく下げた音量で聴く
        audio_gain: if app.get_normalize() {
            app.get_normalized_gain()
        } else {
            1.0
        },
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
        ErrorKind::Cache => m.invoke_error_cache(detail),
        ErrorKind::Crashed => m.invoke_error_crashed(detail),
    }
}

/// 画面下部の通知の種類（画面の toast-kind と対応）
#[derive(Clone, Copy)]
enum ToastKind {
    Error = 0,
    Warning = 1,
    Success = 2,
}

/// キャッシュの削除のダイアログの状態（画面の cache-state と対応）
mod cache {
    pub const CLOSED: i32 = 0;
    pub const MEASURING: i32 = 1;
    pub const READY: i32 = 2;
    pub const CLEARING: i32 = 3;
}

/// キャッシュの種類を、画面の行の種類（CacheRow.kind）にする
fn cache_kind_index(kind: CacheKind) -> i32 {
    match kind {
        CacheKind::Thumbnails => 0,
        CacheKind::Work => 1,
        CacheKind::YtDlp => 2,
        CacheKind::Deno => 3,
    }
}

fn total_bytes(entries: &[CacheEntry]) -> u64 {
    entries.iter().map(|entry| entry.bytes).sum()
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
