fn main() {
    // 文言は翻訳ファイル（translations/<言語>/LC_MESSAGES/audio-swapper-ui.po）に集約し、
    // 実行ファイルへ組み込む。画面の定義には管理用のキーだけを書くため、キーの区別に
    // 部品名を使う既定の「文脈」は付けない
    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config)
        .expect("画面定義（.slint）のコンパイルに失敗しました");
    println!("cargo:rerun-if-changed=translations");
}
