//! インストールするものの名前と置き場所、「インストールされているアプリ」への登録内容。

use std::path::{Path, PathBuf};

/// アプリ名（インストール先・利用者のデータのフォルダ名、ショートカット名）
pub const APP_NAME: &str = "audio-swapper";
/// アプリ本体
pub const APP_EXE: &str = "audio-swapper.exe";
/// アンインストーラー
pub const UNINSTALL_EXE: &str = "uninstall.exe";
/// ライセンス
pub const LICENSE: &str = "LICENSE.txt";
/// インストール先に置くファイル（アンインストールではこれだけを消す）
pub const INSTALLED_FILES: [&str; 3] = [APP_EXE, UNINSTALL_EXE, LICENSE];

/// 「インストールされているアプリ」の登録先（HKEY_LOCAL_MACHINE の下）
pub const UNINSTALL_KEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\audio-swapper";

/// レジストリの値
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Text(String),
    Number(u32),
}

/// インストール先（`program_files` は Program Files のフォルダ）
pub fn install_dir(program_files: &Path) -> PathBuf {
    program_files.join(APP_NAME)
}

/// ショートカットのファイル（`dir` はスタートメニューやデスクトップのフォルダ）
pub fn shortcut(dir: &Path) -> PathBuf {
    dir.join(format!("{APP_NAME}.lnk"))
}

/// 「インストールされているアプリ」に登録する内容（`size_bytes` はインストールしたファイルの合計）
pub fn uninstall_entry(
    version: &str,
    install_dir: &Path,
    size_bytes: u64,
) -> Vec<(&'static str, RegValue)> {
    let text = |s: String| RegValue::Text(s);
    let app = install_dir.join(APP_EXE).display().to_string();
    let uninstall = install_dir.join(UNINSTALL_EXE).display().to_string();
    vec![
        ("DisplayName", text(APP_NAME.into())),
        ("DisplayVersion", text(version.into())),
        ("Publisher", text("SpiderAircrafts".into())),
        ("DisplayIcon", text(format!("{app},0"))),
        ("InstallLocation", text(install_dir.display().to_string())),
        ("UninstallString", text(format!("\"{uninstall}\""))),
        (
            "URLInfoAbout",
            text("https://github.com/SpiderAircrafts/audio-swapper".into()),
        ),
        (
            "EstimatedSize",
            RegValue::Number(u32::try_from(size_bytes.div_ceil(1024)).unwrap_or(u32::MAX)),
        ),
        ("NoModify", RegValue::Number(1)),
        ("NoRepair", RegValue::Number(1)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn インストール先はprogram_filesの下のアプリ名のフォルダ() {
        assert_eq!(
            install_dir(Path::new(r"C:\Program Files")),
            Path::new(r"C:\Program Files").join("audio-swapper")
        );
    }

    #[test]
    fn 登録内容に名前_版_発行者_アイコン_場所_アンインストールの方法_大きさを入れる() {
        let dir = Path::new(r"C:\Program Files\audio-swapper");

        let entry = uninstall_entry("0.5.0", dir, 30_000_000);

        let text = |name: &str| {
            entry
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        };
        let app = dir.join("audio-swapper.exe").display().to_string();
        let uninstall = dir.join("uninstall.exe").display().to_string();
        assert_eq!(
            text("DisplayName"),
            Some(RegValue::Text("audio-swapper".into()))
        );
        assert_eq!(text("DisplayVersion"), Some(RegValue::Text("0.5.0".into())));
        assert_eq!(
            text("Publisher"),
            Some(RegValue::Text("SpiderAircrafts".into()))
        );
        assert_eq!(
            text("DisplayIcon"),
            Some(RegValue::Text(format!("{app},0")))
        );
        assert_eq!(
            text("InstallLocation"),
            Some(RegValue::Text(dir.display().to_string()))
        );
        // 空白を含む場所でも動くよう、引用符で囲む
        assert_eq!(
            text("UninstallString"),
            Some(RegValue::Text(format!("\"{uninstall}\"")))
        );
        // 大きさは KB 単位（切り上げ）
        assert_eq!(text("EstimatedSize"), Some(RegValue::Number(29_297)));
        // 変更・修復の操作は無い
        assert_eq!(text("NoModify"), Some(RegValue::Number(1)));
        assert_eq!(text("NoRepair"), Some(RegValue::Number(1)));
    }

    #[test]
    fn ショートカットはアプリ名のlnk() {
        assert_eq!(
            shortcut(Path::new("desk")),
            Path::new("desk").join("audio-swapper.lnk")
        );
    }
}
