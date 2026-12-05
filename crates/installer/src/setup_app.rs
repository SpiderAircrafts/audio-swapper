//! インストーラーの画面と処理のつなぎ。

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::elevate::{self, WorkerResult};
use crate::layout::{self, APP_EXE};
use crate::os::{self, Folder};
use crate::request::Request;
use crate::{Messages, SetupWindow, frame};

/// ライセンスの全文（GitHub）
const LICENSE_URL: &str = "https://github.com/SpiderAircrafts/audio-swapper/blob/main/LICENSE";

/// 画面を出す（閉じるまで戻らない）。`has_payload` は本体を埋め込んでいるか
pub fn run(version: &str, has_payload: bool) -> Result<(), slint::PlatformError> {
    let window = SetupWindow::new()?;
    frame::follow_system_theme(&window);
    // 翻訳は画面を作った後でないと選べない
    frame::select_language()?;
    let program_files =
        os::folder(Folder::ProgramFiles).map_err(|e| slint::PlatformError::Other(e.to_string()))?;
    let dir = layout::install_dir(&program_files);
    let app_exe = Rc::new(dir.join(APP_EXE));

    window.set_version(version.into());
    window.set_installed_version(os::installed_version().unwrap_or_default().into());
    window.set_install_dir(dir.display().to_string().into());
    window.set_shield(frame::shield_image());
    window.set_has_payload(has_payload);
    if !has_payload {
        window.set_message(window.global::<Messages>().invoke_no_payload());
    }

    let w = window.as_weak();
    frame::setup(&window, move |start_move| {
        if let Some(w) = w.upgrade() {
            w.on_start_move(start_move);
        }
    });
    window.on_close_requested(|| {
        let _ = slint::quit_event_loop();
    });
    window.on_open_license(|| frame::open_url(LICENSE_URL));

    // 本体が起動中かを確かめ続ける（閉じたらすぐ押せるように）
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
    window.on_install(move || {
        let Some(window) = w.upgrade() else { return };
        if !has_payload {
            return;
        }
        let desktop = if window.get_desktop_shortcut() {
            os::folder(Folder::Desktop).ok()
        } else {
            None
        };
        window.set_message("".into());
        window.set_step(1);
        let w = window.as_weak();
        elevate::start(Request::Install { desktop }, move |result| {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = w.upgrade() {
                    finish(&window, result);
                }
            });
        });
    });

    let w = window.as_weak();
    let exe = Rc::clone(&app_exe);
    window.on_launch(move || {
        launch(&exe);
        if let Some(w) = w.upgrade() {
            let _ = w.hide();
        }
        let _ = slint::quit_event_loop();
    });

    window.run()
}

fn finish(window: &SetupWindow, result: WorkerResult) {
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

/// インストールした本体を、この利用者の権限で起動する
fn launch(exe: &PathBuf) {
    let mut command = std::process::Command::new(exe);
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    let _ = command.spawn();
}
