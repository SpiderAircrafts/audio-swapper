//! 実行ファイルにアイコンを組み込む。
//!
//! アイコンは assets/icon/icon.svg（scripts/gen-icon.py で生成）を正とし、ビルドのたびに
//! .ico を作る。.ico をリポジトリに置かないのは、SVG を直したときに古いまま残らないようにするため。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use resvg::{tiny_skia, usvg};

/// .ico に入れる大きさ。Windows のタスクバー・エクスプローラー・Alt+Tab で使われる大きさと、
/// その表示倍率（125%・150%・200%）での大きさ
const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn main() {
    let svg_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/icon.svg");
    println!("cargo:rerun-if-changed={}", svg_path.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR が設定されていません"));
    let ico_path = out_dir.join("icon.ico");
    fs::write(&ico_path, build_ico(&svg_path)).expect(".ico を書き出せませんでした");

    // rc の文字列ではバックスラッシュがエスケープとして扱われるため、区切りを / にする
    let rc_path = out_dir.join("icon.rc");
    let ico = ico_path.to_string_lossy().replace('\\', "/");
    fs::write(&rc_path, format!("1 ICON \"{ico}\"\n")).expect(".rc を書き出せませんでした");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .expect("アイコンのリソースをコンパイルできませんでした");
}

/// SVG を大きさごとに描き、PNG のまま格納した .ico を作る（Windows Vista 以降はどの大きさでも読める）。
/// 縮小ではなく大きさごとにベクターから描くため、小さいアイコンもにじまない
fn build_ico(svg_path: &Path) -> Vec<u8> {
    let data = fs::read(svg_path).expect("アイコンの SVG を読めませんでした");
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default())
        .expect("アイコンの SVG を解釈できませんでした");

    let pngs: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&size| {
            let mut pixmap =
                tiny_skia::Pixmap::new(size, size).expect("画像を確保できませんでした");
            let scale = size as f32 / tree.size().width();
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(scale, scale),
                &mut pixmap.as_mut(),
            );
            (
                size,
                pixmap.encode_png().expect("PNG に変換できませんでした"),
            )
        })
        .collect();

    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes()); // 予約
    ico.extend_from_slice(&1u16.to_le_bytes()); // 種類: アイコン
    ico.extend_from_slice(&(pngs.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * pngs.len() as u32;
    for (size, png) in &pngs {
        // 幅・高さの 0 は 256 を表す
        let side = (*size % 256) as u8;
        ico.extend_from_slice(&[side, side, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes()); // 面の数
        ico.extend_from_slice(&32u16.to_le_bytes()); // 1 画素のビット数
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &pngs {
        ico.extend_from_slice(png);
    }
    ico
}
