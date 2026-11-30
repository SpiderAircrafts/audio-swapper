//! 出力ファイルパスの決定。

use std::path::{Path, PathBuf};

/// 出力ファイルのパスを決める。
///
/// - `specified`: `-o` で指定されたパス
/// - `cwd`: 実行時のカレントディレクトリ
/// - `stem`: 動画タイトルから作ったファイル名（拡張子なし）
/// - `extension`: 結合方式に応じた拡張子（mkv / mov）
pub fn resolve_output(
    specified: Option<&Path>,
    cwd: &Path,
    stem: &str,
    extension: &str,
) -> PathBuf {
    match specified {
        Some(dir) if dir.is_dir() => dir.join(format!("{stem}.{extension}")),
        // 拡張子が ffmpeg の出力コンテナを決めるため、結合方式に合うものへ置き換える
        Some(file) => file.with_extension(extension),
        None => cwd.join(format!("{stem}.{extension}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn 出力先の指定が無ければカレントディレクトリに動画タイトル名で出力する() {
        let path = resolve_output(None, Path::new("cwd"), "タイトル", "mkv");

        assert_eq!(path, Path::new("cwd").join("タイトル.mkv"));
    }

    #[test]
    fn 出力先に既存のディレクトリを指定すればその中に動画タイトル名で出力する() {
        let dir = tempfile::tempdir().unwrap();

        let path = resolve_output(Some(dir.path()), Path::new("cwd"), "タイトル", "mov");

        assert_eq!(path, dir.path().join("タイトル.mov"));
    }

    #[test]
    fn 出力先にファイルパスを指定すれば拡張子を結合方式に合わせて出力する() {
        // 拡張子がコンテナ形式を決めるため、指定と異なる場合は結合方式に合うものへ置き換える
        let path = resolve_output(
            Some(Path::new("out/result.mp4")),
            Path::new("cwd"),
            "タイトル",
            "mkv",
        );

        assert_eq!(path, Path::new("out/result.mkv"));
    }
}
