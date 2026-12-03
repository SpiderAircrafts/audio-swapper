//! 画面の確認用。偽の処理（YouTube へのアクセスや外部ツールの取得をしない）で画面を動かす。
//!
//! 使い方: `audio-swapper-preview [--input <音声ファイル> | --align <音声ファイル>]`
//! `--input` を付けると、偽の URL と指定のファイル（中身は読まない）を入力画面に入れる。
//! `--align` を付けると、さらに位置合わせ画面まで進める。

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use audio_swapper_desktop::fake::FakeService;

/// 偽の準備・動画情報の取得・音源の解析が終わるまでの待ち時間
const WAIT_BEFORE_ALIGN: Duration = Duration::from_secs(4);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (audio, open_align) = match args.as_slice() {
        [flag, path] if flag == "--input" => (Some(PathBuf::from(path)), false),
        [flag, path] if flag == "--align" => (Some(PathBuf::from(path)), true),
        _ => (None, false),
    };
    audio_swapper_desktop::app::run_with(FakeService::new(), move |controller| {
        let Some(audio) = audio else { return };
        controller.confirm_url("https://youtu.be/preview".into());
        controller.select_audio(audio);
        if open_align {
            let controller = Rc::clone(controller);
            slint::Timer::single_shot(WAIT_BEFORE_ALIGN, move || controller.open_align());
        }
    })?;
    Ok(())
}
