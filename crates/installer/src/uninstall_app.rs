//! アンインストーラーの画面と処理のつなぎ。
//!
//! 動いている実行ファイルは自分を消せないため、インストール先から起動されたら一時フォルダへ
//! 自分を写して起動し直す。写したものは終了時に消す。

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::elevate::{self, WorkerResult};
use crate::layout::{self, APP_EXE, APP_NAME};
use crate::os::{self, Folder};
use crate::request::Request;
use crate::{Messages, UninstallWindow, frame};

/// 一時フォルダへ写して起動し直したことを示す引数
pub const FROM_TEMP_FLAG: &str = "--from-temp";

/// インストール先から起動されていれば、一時フォルダへ写して起動し直す。起動し直したら `true`
/// （呼び出し側はすぐ終了する）
pub fn relaunch_from_temp() -> std::io::Result<bool> {
    let me = std::env::current_exe()?;
    let dir = install_dir()?;
    // 「設定」から起動された場合などに大文字・小文字が違うことがあるため、区別せず比べる
    let same = |a: &std::path::Path, b: &std::path::Path| {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    };
    if !me.parent().is_some_and(|parent| same(parent, &dir)) {
        return Ok(false);
    }
    let copy =
        std::env::temp_dir().join(format!("{APP_NAME}-uninstall-{}.exe", std::process::id()));
    std::fs::copy(&me, &copy)?;
    std::process::Command::new(&copy)
        .arg(FROM_TEMP_FLAG)
        .spawn()?;
    Ok(true)
}

fn install_dir() -> std::io::Result<PathBuf> {
    Ok(layout::install_dir(&os::folder(Folder::ProgramFiles)?))
}

/// 画面を出す（閉じるまで戻らない）
pub fn run() -> Result<(), slint::PlatformError> {
    let other = |e: std::io::Error| slint::PlatformError::Other(e.to_string());
    let window = UninstallWindow::new()?;
    // 翻訳は画面を作った後でないと選べない
    frame::select_language()?;
    let dir = install_dir().map_err(other)?;
    let user_data = os::folder(Folder::LocalAppData)
        .map_err(other)?
        .join(APP_NAME);
    let app_exe = Rc::new(dir.join(APP_EXE));

    window.set_install_dir(dir.display().to_string().into());
    window.set_user_data_dir(user_data.display().to_string().into());
    window.set_installed_version(os::installed_version().unwrap_or_default().into());
    window.set_shield(frame::shield_image());

    let w = window.as_weak();
    frame::setup(&window, move |start_move| {
        if let Some(w) = w.upgrade() {
            w.on_start_move(start_move);
        }
    });
    window.on_close_requested(|| {
        let _ = slint::quit_event_loop();
    });

    let timer = slint::Timer::default();
    let w = window.as_weak();
    let exe = Rc::clone(&app_exe);
    let check = move || {
        if let Some(w) = w.upgrade()
            && w.get_step() == 0
        {
            w.set_app_running(os::is_running(&exe));
        }
    };
    check();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), check);

    let w = window.as_weak();
    window.on_uninstall(move || {
        let Some(window) = w.upgrade() else { return };
        window.set_message("".into());
        window.set_step(1);
        let request = Request::Uninstall {
            desktop: os::folder(Folder::Desktop).ok(),
            user_data: Some(user_data.clone()),
        };
        let w = window.as_weak();
        elevate::start(request, move |result| {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = w.upgrade() {
                    finish(&window, result);
                }
            });
        });
    });

    window.run()
}

fn finish(window: &UninstallWindow, result: WorkerResult) {
    let m = window.global::<Messages>();
    match result {
        WorkerResult::Done => window.set_step(2),
        WorkerResult::Cancelled => {
            window.set_step(0);
            window.set_message(m.invoke_cancelled());
        }
        WorkerResult::Failed(reason) => {
            window.set_step(0);
            window.set_message(m.invoke_failed(reason.into()));
        }
    }
}

/// 一時フォルダへ写した自分を、終了後に消す
pub fn delete_self_if_temp(args: &[String]) {
    if args.iter().any(|a| a == FROM_TEMP_FLAG) {
        let _ = self_replace::self_delete();
    }
}
