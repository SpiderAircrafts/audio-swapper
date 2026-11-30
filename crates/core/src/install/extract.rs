//! 配布アーカイブ（zip / tar.xz）からの実行ファイルの取り出し。

use std::fs::File;
use std::io;
use std::path::Path;

use super::AssetKind;

/// アーカイブ展開のエラー。
#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("アーカイブを読み書きできません: {0}")]
    Io(#[from] io::Error),
    #[error("zip を展開できません: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("アーカイブ内に {0} が見つかりません")]
    NotFound(String),
}

/// アーカイブ内のどのディレクトリにあっても、ファイル名が `names` に一致するものを
/// `dest_dir` 直下へ取り出す。
pub fn extract_files(
    archive: &Path,
    kind: AssetKind,
    names: &[&str],
    dest_dir: &Path,
) -> Result<(), ExtractError> {
    let mut found = Vec::new();
    match kind {
        AssetKind::Zip => {
            let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i)?;
                let Some(name) = matching_name(&entry.name()?, names) else {
                    continue;
                };
                io::copy(&mut entry, &mut File::create(dest_dir.join(name))?)?;
                found.push(name);
            }
        }
        AssetKind::TarXz | AssetKind::Executable => unimplemented!(),
    }
    if let Some(missing) = names.iter().find(|n| !found.contains(n)) {
        return Err(ExtractError::NotFound((*missing).to_string()));
    }
    Ok(())
}

/// エントリのパス末尾のファイル名が `names` のいずれかに一致すればそれを返す。
fn matching_name<'a>(entry_path: &str, names: &[&'a str]) -> Option<&'a str> {
    let file_name = entry_path.rsplit(['/', '\\']).next()?;
    names.iter().copied().find(|n| *n == file_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// ffmpeg の配布物と同じく、実行ファイルがサブディレクトリにある zip を作る
    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, data) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn zipからサブディレクトリにある指定ファイルを取り出す() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("ffmpeg.zip");
        make_zip(
            &archive,
            &[
                ("ffmpeg-master-latest-win64-gpl/bin/ffmpeg.exe", b"ffmpeg"),
                ("ffmpeg-master-latest-win64-gpl/bin/ffprobe.exe", b"ffprobe"),
                ("ffmpeg-master-latest-win64-gpl/doc/README.txt", b"readme"),
            ],
        );
        let dest = dir.path().join("out");
        std::fs::create_dir(&dest).unwrap();

        extract_files(
            &archive,
            AssetKind::Zip,
            &["ffmpeg.exe", "ffprobe.exe"],
            &dest,
        )
        .unwrap();

        assert_eq!(std::fs::read(dest.join("ffmpeg.exe")).unwrap(), b"ffmpeg");
        assert_eq!(std::fs::read(dest.join("ffprobe.exe")).unwrap(), b"ffprobe");
        assert!(!dest.join("README.txt").exists());
    }
}
