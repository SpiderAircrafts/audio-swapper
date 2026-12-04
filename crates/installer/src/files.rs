//! インストール先へのファイルの書き込みと、アンインストール時の削除。
//!
//! 消すのは、自分が置いたと分かっているものだけにする（間違った場所を渡されても、
//! 関係の無いファイルを消さないため）。

use std::io;
use std::path::Path;

use crate::layout::{APP_NAME, INSTALLED_FILES};

/// インストール先 `dir` を作り、ファイルを書き込む。既にあれば置き換える。
/// 一度別名で書いてから置き換え、途中で失敗しても書きかけのファイルを残さない
pub fn write_files(dir: &Path, files: &[(String, Vec<u8>)]) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, data) in files {
        // 名前はフォルダの直下のファイルに限る（「..」や区切りを含む名前で外へ書かせない）
        let plain = Path::new(name)
            .file_name()
            .is_some_and(|file| file == name.as_str());
        if !plain {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("ファイル名ではありません: {name}"),
            ));
        }
        let path = dir.join(name);
        let partial = dir.join(format!("{name}.partial"));
        let written =
            std::fs::write(&partial, data).and_then(|()| std::fs::rename(&partial, &path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(e);
        }
    }
    Ok(())
}

/// インストール先 `dir` から、置いたファイルを消す。空になればフォルダも消す
pub fn remove_installed(dir: &Path) -> io::Result<()> {
    for name in INSTALLED_FILES {
        match std::fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    match std::fs::remove_dir(dir) {
        // 知らないファイルが残っている（空でない）・もともと無い場合は、そのままにする
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                || dir.read_dir().is_ok_and(|mut d| d.next().is_some()) =>
        {
            Ok(())
        }
        other => other,
    }
}

/// 利用者のデータ（外部ツールとキャッシュ。`%LOCALAPPDATA%udio-swapper`）を中身ごと消す。
/// フォルダ名がアプリ名でなければ消さない（間違った場所を消さないため）
pub fn remove_user_data(dir: &Path) -> io::Result<()> {
    if dir.file_name().is_none_or(|name| name != APP_NAME) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("アプリのデータのフォルダではありません: {}", dir.display()),
        ));
    }
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<(String, Vec<u8>)> {
        vec![
            ("audio-swapper.exe".into(), b"app".to_vec()),
            ("uninstall.exe".into(), b"uninstall".to_vec()),
            ("LICENSE.txt".into(), b"MIT".to_vec()),
        ]
    }

    #[test]
    fn インストール先を作ってファイルを書き込む() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("audio-swapper");

        write_files(&dir, &files()).unwrap();

        assert_eq!(
            std::fs::read(dir.join("audio-swapper.exe")).unwrap(),
            b"app"
        );
        assert_eq!(std::fs::read(dir.join("LICENSE.txt")).unwrap(), b"MIT");
    }

    #[test]
    fn 既にあるファイルは新しいもので置き換え_書きかけのファイルを残さない() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("audio-swapper");
        write_files(&dir, &files()).unwrap();

        write_files(&dir, &[("audio-swapper.exe".into(), b"new".to_vec())]).unwrap();

        assert_eq!(
            std::fs::read(dir.join("audio-swapper.exe")).unwrap(),
            b"new"
        );
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn フォルダの外を指す名前は書き込まない() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("audio-swapper");

        let result = write_files(&dir, &[("../evil.exe".into(), vec![])]);

        assert!(result.is_err());
        assert!(!root.path().join("evil.exe").exists());
    }

    #[test]
    fn アンインストールでは置いたファイルを消し_空になったフォルダも消す() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("audio-swapper");
        write_files(&dir, &files()).unwrap();

        remove_installed(&dir).unwrap();

        assert!(!dir.exists());
    }

    #[test]
    fn アンインストールでは知らないファイルとそのフォルダを残す() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("audio-swapper");
        write_files(&dir, &files()).unwrap();
        std::fs::write(dir.join("memo.txt"), b"user").unwrap();

        remove_installed(&dir).unwrap();

        assert!(!dir.join("audio-swapper.exe").exists());
        assert!(dir.join("memo.txt").exists());
    }

    #[test]
    fn インストールされていなければ何もせず成功する() {
        let root = tempfile::tempdir().unwrap();

        remove_installed(&root.path().join("audio-swapper")).unwrap();
    }

    #[test]
    fn 利用者のデータはアプリ名のフォルダだけを中身ごと消す() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("audio-swapper");
        std::fs::create_dir_all(data.join("bin")).unwrap();
        std::fs::write(data.join("bin").join("ffmpeg.exe"), b"x").unwrap();

        remove_user_data(&data).unwrap();

        assert!(!data.exists());
    }

    #[test]
    fn アプリ名でないフォルダは利用者のデータとして消さない() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("keep.txt"), b"x").unwrap();

        assert!(remove_user_data(root.path()).is_err());
        assert!(root.path().join("keep.txt").exists());
    }
}
