//! 環境に依存する操作（クリップボード・ファイル選択・既定のアプリで開く）を画面につなぐ。

use std::path::PathBuf;
use std::rc::Rc;

use audio_swapper_service::MuxerService;
use audio_swapper_ui::controller::Controller;
use audio_swapper_ui::{AppWindow, Messages};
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
    let weak = app.as_weak();
    app.on_choose_audio(move || {
        let Some(app) = weak.upgrade() else { return };
        // 文言は翻訳ファイルから引く
        let m = app.global::<Messages>();
        let file = rfd::FileDialog::new()
            .set_title(m.invoke_dialog_choose_audio_title().as_str())
            .add_filter(
                m.invoke_dialog_filter_audio().as_str(),
                &[
                    "wav", "flac", "aif", "aiff", "mp3", "m4a", "aac", "ogg", "opus",
                ],
            )
            .add_filter(m.invoke_dialog_filter_all().as_str(), &["*"])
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
            open_with_default_app(path.as_os_str());
        }
    });

    // このアプリについての、入手元などのリンク。https 以外は開かない
    app.on_open_url(|url| {
        if url.starts_with("https://") {
            open_with_default_app(std::ffi::OsStr::new(url.as_str()));
        }
    });
}

/// 既定のアプリ（動画プレーヤー・ブラウザ）で開く
fn open_with_default_app(path: &std::ffi::OsStr) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = result {
        eprintln!("既定のアプリで開けません: {e}");
    }
}
