//! 実行ファイルにアイコンを組み込む（処理はインストーラーと共有する）。

#[path = "../../assets/icon/build_icon.rs"]
mod build_icon;

fn main() {
    build_icon::embed_icon();
}
