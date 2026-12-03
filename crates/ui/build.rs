fn main() {
    slint_build::compile("ui/app.slint").expect("画面定義（.slint）のコンパイルに失敗しました");
}
