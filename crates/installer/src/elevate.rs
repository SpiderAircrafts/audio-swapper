//! 画面から作業役を管理者権限で起動し、結果を受け取る。

use std::path::PathBuf;

use crate::os::{self, Elevated};
use crate::request::{self, Request};

/// 作業役に渡す引数の目印
pub const WORKER_FLAG: &str = "--worker";

/// 作業役の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerResult {
    Done,
    /// 利用者が UAC の確認で許可しなかった
    Cancelled,
    /// 失敗した（理由）
    Failed(String),
}

/// 自分自身を管理者権限の作業役として起動し、終わったら `on_done` を呼ぶ。
/// 待つのは別のスレッドで行い、`on_done` もそのスレッドから呼ぶ
pub fn start(request: Request, on_done: impl FnOnce(WorkerResult) + Send + 'static) {
    std::thread::spawn(move || on_done(run(&request)));
}

fn run(request: &Request) -> WorkerResult {
    let failed = |e: &dyn std::fmt::Display| WorkerResult::Failed(e.to_string());
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return failed(&e),
    };
    let dir = work_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return failed(&e);
    }
    let request_path = dir.join("request.json");
    let result = match request::write_request(&request_path, request) {
        Err(e) => failed(&e),
        Ok(()) => {
            // 一時フォルダのパスに引用符は含まれない
            let args = format!("{WORKER_FLAG} \"{}\"", request_path.display());
            match os::run_elevated(&exe, &args) {
                Err(e) => failed(&e),
                Ok(Elevated::Cancelled) => WorkerResult::Cancelled,
                Ok(Elevated::Exited(_)) => match request::read_result(&request_path) {
                    Ok(()) => WorkerResult::Done,
                    Err(reason) => WorkerResult::Failed(reason),
                },
            }
        }
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// 依頼と結果を置く、この起動だけのフォルダ
fn work_dir() -> PathBuf {
    std::env::temp_dir().join(format!("audio-swapper-installer-{}", std::process::id()))
}
