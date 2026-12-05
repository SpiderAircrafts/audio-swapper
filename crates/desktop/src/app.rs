//! 画面の組み立てと起動（本体とプレビューで共通）。

use std::rc::Rc;
use std::time::Duration;

use audio_swapper_service::MuxerService;
use audio_swapper_ui::AppWindow;
use audio_swapper_ui::controller::Controller;
use slint::ComponentHandle;

use crate::{platform, window};

/// システムのライト・ダークに配色を合わせ、変わったら切り替える。
/// プレビューでは環境変数 AUDIO_SWAPPER_PREVIEW_THEME（light / dark）で固定できる（見た目の確認用）
fn follow_system_theme(app: &AppWindow) {
    use audio_swapper_system_theme::{Scheme, current, watch};
    let apply = |app: &AppWindow, scheme: Scheme| {
        app.global::<audio_swapper_ui::Theme>()
            .set_dark(scheme == Scheme::Dark);
    };
    match std::env::var("AUDIO_SWAPPER_PREVIEW_THEME").as_deref() {
        Ok("light") => return apply(app, Scheme::Light),
        Ok("dark") => return apply(app, Scheme::Dark),
        _ => {}
    }
    apply(app, current());
    let weak = app.as_weak();
    watch(move |scheme| {
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = weak.upgrade() {
                apply(&app, scheme);
            }
        });
    });
}

/// 画面を組み立て、`service` をつないで起動する（ウィンドウを閉じるまで戻らない）
pub fn run<S: MuxerService + 'static>(service: S) -> Result<(), slint::PlatformError> {
    run_with(service, |_| {})
}

/// [`run`] と同じく起動し、起動直後に `after_start` で画面を操作する
/// （プレビューで特定の画面まで進めて確認するため）
pub fn run_with<S: MuxerService + 'static>(
    service: S,
    after_start: impl FnOnce(&Rc<Controller<S>>) + 'static,
) -> Result<(), slint::PlatformError> {
    let app = AppWindow::new()?;
    // 画面の文言は翻訳ファイルに集約しているため、言語を選ばないと管理用のキーが表示される。
    // 当面は日本語のみ
    slint::select_bundled_translation("ja")
        .map_err(|e| slint::PlatformError::Other(format!("文言を読み込めません: {e}")))?;
    window::setup(&app);
    follow_system_theme(&app);
    let controller = Controller::new(&app, service);
    platform::setup(&app, &controller);
    // 外部ツールの用意はイベントループの開始直後に始める
    let c = Rc::clone(&controller);
    slint::Timer::single_shot(Duration::ZERO, move || {
        c.start();
        after_start(&c);
    });
    app.run()
}
