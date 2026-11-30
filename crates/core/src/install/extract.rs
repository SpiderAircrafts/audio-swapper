//! 配布アーカイブ（zip / tar.xz）からの実行ファイルの取り出し。

use std::fs::File;
use std::io::{self, Seek};
use std::path::Path;

use super::AssetKind;

/// アーカイブ展開のエラー。
#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("アーカイブを読み書きできません: {0}")]
    Io(#[from] io::Error),
    #[error("zip を展開できません: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("xz を展開できません: {0}")]
    Xz(String),
    #[error("アーカイブ内に {0} が見つかりません")]
    NotFound(String),
    #[error("実行ファイル単体の配布物は展開できません")]
    NotAnArchive,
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
        AssetKind::TarXz => {
            // xz の展開結果（数百 MB）をメモリに載せないよう、一時ファイルへ書き出してから読む
            let mut tar_file = tempfile::tempfile()?;
            lzma_rs::xz_decompress(&mut io::BufReader::new(File::open(archive)?), &mut tar_file)
                .map_err(|e| ExtractError::Xz(e.to_string()))?;
            tar_file.seek(io::SeekFrom::Start(0))?;
            let mut tar = tar::Archive::new(tar_file);
            for entry in tar.entries()? {
                let mut entry = entry?;
                let path = entry.path()?.to_string_lossy().into_owned();
                let Some(name) = matching_name(&path, names) else {
                    continue;
                };
                io::copy(&mut entry, &mut File::create(dest_dir.join(name))?)?;
                found.push(name);
            }
        }
        AssetKind::Executable => return Err(ExtractError::NotAnArchive),
    }
    #[cfg(unix)]
    for name in &found {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest_dir.join(name), std::fs::Permissions::from_mode(0o755))?;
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

    /// Linux 向け ffmpeg の配布物と同じ構成の tar.xz を作る
    fn make_tar_xz(path: &Path, entries: &[(&str, &[u8])]) {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut xz = Vec::new();
        lzma_rs::xz_compress(&mut tar.as_slice(), &mut xz).unwrap();
        std::fs::write(path, xz).unwrap();
    }

    #[test]
    fn tar_xzからサブディレクトリにある指定ファイルを取り出す() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("ffmpeg.tar.xz");
        make_tar_xz(
            &archive,
            &[
                ("ffmpeg-master-latest-linux64-gpl/bin/ffmpeg", b"ffmpeg"),
                ("ffmpeg-master-latest-linux64-gpl/bin/ffprobe", b"ffprobe"),
            ],
        );
        let dest = dir.path().join("out");
        std::fs::create_dir(&dest).unwrap();

        extract_files(&archive, AssetKind::TarXz, &["ffmpeg", "ffprobe"], &dest).unwrap();

        assert_eq!(std::fs::read(dest.join("ffmpeg")).unwrap(), b"ffmpeg");
        assert_eq!(std::fs::read(dest.join("ffprobe")).unwrap(), b"ffprobe");
    }

    #[test]
    fn 指定ファイルがアーカイブに無ければエラーにする() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("deno.zip");
        make_zip(&archive, &[("README.md", b"readme")]);

        let result = extract_files(&archive, AssetKind::Zip, &["deno.exe"], dir.path());

        assert!(matches!(result, Err(ExtractError::NotFound(name)) if name == "deno.exe"));
    }
}
