//! 画面の組み立てと起動（本体とプレビューで共通）。

use std::rc::Rc;
use std::time::Duration;

use audio_swapper_service::MuxerService;
use audio_swapper_ui::AppWindow;
use audio_swapper_ui::controller::Controller;
use slint::ComponentHandle;

use crate::{platform, window};

/// 画面を組み立て、`service` をつないで起動する（ウィンドウを閉じるまで戻らない）
pub fn run<S: MuxerService + 'static>(service: S) -> Result<(), slint::PlatformError> {
    let app = AppWindow::new()?;
    // 画面の文言は翻訳ファイルに集約しているため、言語を選ばないと管理用のキーが表示される。
    // 当面は日本語のみ
    slint::select_bundled_translation("ja")
        .map_err(|e| slint::PlatformError::Other(format!("文言を読み込めません: {e}")))?;
    window::setup(&app);
    let controller = Controller::new(&app, service);
    platform::setup(&app, &controller);
    // 外部ツールの用意はイベントループの開始直後に始める
    let c = Rc::clone(&controller);
    slint::Timer::single_shot(Duration::ZERO, move || c.start());
    app.run()
}
