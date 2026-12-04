//! 「キャッシュの削除」で消すもの（サムネイル・作業中のもの・yt-dlp と deno のキャッシュ）。
//! 作った動画と外部ツールは消さない。

use std::path::{Path, PathBuf};

use audio_swapper_service::CacheKind;

use crate::output::AppDirs;

/// 消すもの（種類とフォルダ）を、画面に出す順に返す
pub fn targets(dirs: &AppDirs) -> [(CacheKind, PathBuf); 4] {
    [
        (CacheKind::Thumbnails, dirs.thumbnails.clone()),
        (CacheKind::Work, dirs.temp.clone()),
        (CacheKind::YtDlp, dirs.cache.join("yt-dlp")),
        (CacheKind::Deno, dirs.cache.join("deno")),
    ]
}

/// フォルダの中のファイルの大きさの合計（入れ子も含む）。無い・読めないものは 0 として数える
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            // シンボリックリンクの先はたどらない（キャッシュの外を数えないため）
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// フォルダを中身ごと消し、消した大きさを返す。無ければ何もしない
/// （使う側は書き込む前にフォルダを作り直すため、フォルダ自体も消してよい）
pub fn clear_dir(dir: &Path) -> std::io::Result<u64> {
    let size = dir_size(dir);
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(size),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn 消すのはサムネイル_作業中のもの_yt_dlpとdenoのキャッシュ() {
        let dirs = AppDirs::portable(Path::new("app"));

        let targets = targets(&dirs);

        assert_eq!(
            targets,
            [
                (CacheKind::Thumbnails, dirs.thumbnails.clone()),
                (CacheKind::Work, dirs.temp.clone()),
                (CacheKind::YtDlp, dirs.cache.join("yt-dlp")),
                (CacheKind::Deno, dirs.cache.join("deno")),
            ]
        );
    }

    #[test]
    fn 作った動画と外部ツールは消す対象に含めない() {
        for dirs in [
            AppDirs::portable(Path::new("app")),
            AppDirs::installed(Path::new("bin"), Path::new("tmp"), Path::new("local")),
        ] {
            for (_, dir) in targets(&dirs) {
                assert!(!dirs.output.starts_with(&dir), "{dir:?}");
                assert!(!dirs.bin.starts_with(&dir), "{dir:?}");
            }
        }
    }

    #[test]
    fn 大きさはフォルダの中のファイルを入れ子まで合計する() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("a.bin"), 10);
        write(&root.path().join("sub").join("b.bin"), 32);

        assert_eq!(dir_size(root.path()), 42);
    }

    #[test]
    fn 無いフォルダの大きさは0() {
        let root = tempfile::tempdir().unwrap();

        assert_eq!(dir_size(&root.path().join("none")), 0);
    }

    #[test]
    fn 削除するとフォルダの中身を消して消した大きさを返す() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("cache");
        write(&dir.join("a.bin"), 10);
        write(&dir.join("sub").join("b.bin"), 32);

        let freed = clear_dir(&dir).unwrap();

        assert_eq!(freed, 42);
        assert!(!dir.exists());
    }

    #[test]
    fn 無いフォルダの削除は何もせず成功する() {
        let root = tempfile::tempdir().unwrap();

        assert_eq!(clear_dir(&root.path().join("none")).unwrap(), 0);
    }
}
