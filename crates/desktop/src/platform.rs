//! 環境に依存する操作（クリップボード・ファイル選択・既定のアプリで開く）を画面につなぐ。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use audio_swapper_service::MuxerService;
use audio_swapper_ui::AppWindow;
use audio_swapper_ui::controller::Controller;
use slint::ComponentHandle;

pub fn setup<S: MuxerService + 'static>(app: &AppWindow, controller: &Rc<Controller<S>>) {
    let c = Rc::downgrade(controller);
    app.on_paste_requested(move || {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text());
        if let (Some(c), Ok(text)) = (c.upgrade(), text) {
            c.confirm_url(text);
        }
    });

    let c = Rc::downgrade(controller);
    app.on_choose_audio(move || {
        let file = rfd::FileDialog::new()
            .set_title("差し替える音声ファイルを選択")
            .add_filter(
                "音声ファイル",
                &[
                    "wav", "flac", "aif", "aiff", "mp3", "m4a", "aac", "ogg", "opus",
                ],
            )
            .add_filter("すべてのファイル", &["*"])
            .pick_file();
        if let (Some(c), Some(file)) = (c.upgrade(), file) {
            c.select_audio(file);
        }
    });

    let weak = app.as_weak();
    app.on_open_output(move || {
        let Some(app) = weak.upgrade() else { return };
        let path: Option<PathBuf> = app
            .get_output_data()
            .file_paths()
            .ok()
            .and_then(|mut paths| paths.next().map(PathBuf::from));
        if let Some(path) = path {
            open_with_default_app(&path);
        }
    });
}

/// 既定のアプリ（動画プレーヤー）で開く
fn open_with_default_app(path: &Path) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = result {
        eprintln!("既定のアプリで開けません: {e}");
    }
}
