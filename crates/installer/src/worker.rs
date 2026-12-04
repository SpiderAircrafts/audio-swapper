//! 作業役。画面から管理者権限で起動され、依頼のとおりにインストール・アンインストールする。
//!
//! インストール先は依頼で受け取らず、ここで決める（依頼のファイルを書き換えられても、
//! Program Files の決まった場所以外を触らないため）。

use std::path::Path;

use crate::files;
use crate::layout::{self, APP_EXE};
use crate::os::{self, Folder};
use crate::payload;
use crate::request::{self, Outcome, Request};

/// 依頼 `request_path` を処理して結果を書き、終了コードを返す。
/// `packed` は埋め込んだファイル（インストール時だけ使う）
pub fn run(request_path: &Path, packed: &[u8], version: &str) -> i32 {
    let outcome = execute(request_path, packed, version);
    let code = i32::from(outcome.is_err());
    let _ = request::write_result(request_path, &outcome);
    code
}

fn execute(request_path: &Path, packed: &[u8], version: &str) -> Outcome {
    if !os::can_write_machine_settings() {
        return Err("管理者権限で動いていません".into());
    }
    let request = request::read_request(request_path).map_err(|e| e.to_string())?;
    let program_files = os::folder(Folder::ProgramFiles).map_err(|e| e.to_string())?;
    let dir = layout::install_dir(&program_files);
    match request {
        Request::Install { desktop } => install(&dir, packed, version, desktop.as_deref()),
        Request::Uninstall { desktop, user_data } => {
            uninstall(&dir, desktop.as_deref(), user_data.as_deref())
        }
    }
}

fn install(dir: &Path, packed: &[u8], version: &str, desktop: Option<&Path>) -> Outcome {
    let text = |e: std::io::Error| e.to_string();
    let files = payload::unpack(packed).map_err(text)?;
    if files.is_empty() {
        return Err("このインストーラーには本体が含まれていません".into());
    }
    files::write_files(dir, &files).map_err(text)?;
    let size = files.iter().map(|(_, data)| data.len() as u64).sum();
    os::write_uninstall_entry(&layout::uninstall_entry(version, dir, size)).map_err(text)?;
    let app = dir.join(APP_EXE);
    let programs = os::folder(Folder::CommonPrograms).map_err(text)?;
    os::create_shortcut(&layout::shortcut(&programs), &app).map_err(text)?;
    if let Some(desktop) = desktop {
        os::create_shortcut(&layout::shortcut(desktop), &app).map_err(text)?;
    }
    Ok(())
}

fn uninstall(dir: &Path, desktop: Option<&Path>, user_data: Option<&Path>) -> Outcome {
    let text = |e: std::io::Error| e.to_string();
    let programs = os::folder(Folder::CommonPrograms).map_err(text)?;
    os::remove_if_exists(&layout::shortcut(&programs)).map_err(text)?;
    if let Some(desktop) = desktop {
        os::remove_if_exists(&layout::shortcut(desktop)).map_err(text)?;
    }
    files::remove_installed(dir).map_err(text)?;
    os::remove_uninstall_entry().map_err(text)?;
    if let Some(user_data) = user_data {
        files::remove_user_data(user_data).map_err(text)?;
    }
    Ok(())
}
