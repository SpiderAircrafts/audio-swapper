//! 画面の組み立て・埋め込むファイルの用意・アイコンの組み込み。

use std::env;
use std::path::{Path, PathBuf};

#[path = "../../assets/icon/build_icon.rs"]
mod build_icon;
// 取り出す側（unpack）はビルド時には使わない
#[allow(dead_code)]
#[path = "src/payload.rs"]
mod payload;

/// 埋め込むファイルを置いたフォルダを指す環境変数。scripts/package.ps1 が、アプリ本体
/// （audio-swapper.exe）・アンインストーラー（uninstall.exe）・ライセンス（LICENSE.txt）を
/// 置いて指定する。指定が無ければ何も埋め込まない（開発中のビルド）
const PAYLOAD_DIR: &str = "AUDIO_SWAPPER_PAYLOAD_DIR";

fn main() {
    // 文言は翻訳ファイル（translations/<言語>/LC_MESSAGES/audio-swapper-installer.po）に集約する
    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/installer.slint", config)
        .expect("画面定義（.slint）のコンパイルに失敗しました");
    println!("cargo:rerun-if-changed=translations");

    write_payload();
    build_icon::embed_icon();
}

fn write_payload() {
    println!("cargo:rerun-if-env-changed={PAYLOAD_DIR}");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR が設定されていません"));
    let files = match env::var_os(PAYLOAD_DIR) {
        Some(dir) => read_files(Path::new(&dir)),
        None => Vec::new(),
    };
    let packed = if files.is_empty() {
        Vec::new()
    } else {
        payload::pack(&files).expect("埋め込むファイルを詰められませんでした")
    };
    std::fs::write(out.join("payload.bin"), packed)
        .expect("埋め込むファイルを書き出せませんでした");
}

/// フォルダの直下のファイルを、名前の順に読む
fn read_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{PAYLOAD_DIR}（{}）を読めません: {e}", dir.display()))
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| {
            let path = entry.path();
            println!("cargo:rerun-if-changed={}", path.display());
            let name = entry.file_name().to_string_lossy().into_owned();
            let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name} を読めません: {e}"));
            (name, data)
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}
