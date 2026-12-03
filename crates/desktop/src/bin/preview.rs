//! 画面の確認用。偽の処理（YouTube へのアクセスや外部ツールの取得をしない）で画面を動かす。

use audio_swapper_desktop::fake::FakeService;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    audio_swapper_desktop::app::run(FakeService::new())?;
    Ok(())
}
