//! 画面（管理者権限なし）から作業役（管理者権限）へ渡す依頼と、その結果。
//!
//! 管理者権限での起動（ShellExecuteEx の runas）では標準入出力をつなげないため、利用者の
//! 一時フォルダのファイルで受け渡す。利用者ごとの場所（デスクトップ・アプリのデータ）は、
//! 権限を上げる前に画面側で決めて渡す（別の管理者の資格情報で権限を上げた場合に、
//! その管理者の場所を使わないため）。

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 依頼の内容
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// インストール（上書きを含む）。`desktop` があればそこにショートカットを作る
    Install { desktop: Option<PathBuf> },
    /// アンインストール。`desktop` のショートカットと、利用者のデータ `user_data` も消す
    Uninstall {
        desktop: Option<PathBuf>,
        user_data: Option<PathBuf>,
    },
}

/// 作業役の結果（失敗なら利用者に見せる理由）
pub type Outcome = Result<(), String>;

pub fn write_request(path: &Path, request: &Request) -> io::Result<()> {
    std::fs::write(path, serde_json::to_vec(request)?)
}

pub fn read_request(path: &Path) -> io::Result<Request> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

/// 結果は依頼のファイルの横（拡張子を変えたもの）に書く
fn result_path(request_path: &Path) -> PathBuf {
    request_path.with_extension("result.json")
}

pub fn write_result(request_path: &Path, outcome: &Outcome) -> io::Result<()> {
    std::fs::write(result_path(request_path), serde_json::to_vec(outcome)?)
}

/// 結果を読む。読めなければ（作業役が途中で落ちた場合など）失敗とする
pub fn read_result(request_path: &Path) -> Outcome {
    let bytes = std::fs::read(result_path(request_path)).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 書いた依頼をそのまま読める() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("request.json");
        let request = Request::Uninstall {
            desktop: Some(PathBuf::from(r"C:\Users\利用者\Desktop")),
            user_data: Some(PathBuf::from(
                r"C:\Users\利用者\AppData\Local\audio-swapper",
            )),
        };

        write_request(&path, &request).unwrap();

        assert_eq!(read_request(&path).unwrap(), request);
    }

    #[test]
    fn 成功の結果を読むとokになる() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("request.json");

        write_result(&path, &Ok(())).unwrap();

        assert_eq!(read_result(&path), Ok(()));
    }

    #[test]
    fn 失敗の結果を読むと理由が分かる() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("request.json");

        write_result(&path, &Err("使用中です".into())).unwrap();

        assert_eq!(read_result(&path), Err("使用中です".to_string()));
    }

    #[test]
    fn 結果が無ければ失敗として扱う() {
        // 作業役が途中で落ちた場合など
        let root = tempfile::tempdir().unwrap();

        assert!(read_result(&root.path().join("request.json")).is_err());
    }
}
