//! 枠のない窓の操作（つかんで動かす・閉じる）と、OS 標準の影と角丸。

use slint::ComponentHandle;
use slint::winit_031::WinitWindowAccessor;

/// 窓を `start_move` で動かせるようにし、影と角丸を付ける
pub fn setup<C: ComponentHandle + 'static>(
    component: &C,
    on_start_move: impl FnOnce(Box<dyn Fn()>),
) {
    let weak = component.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(c) = weak.upgrade() else { return };
        if c.window().winit_window().await.is_err() {
            return;
        }
        use slint::winit_031::winit::platform::windows::{CornerPreference, WindowExtWindows};
        c.window().with_winit_window(|w| {
            w.set_undecorated_shadow(true);
            w.set_corner_preference(CornerPreference::Round);
        });
    });
    let weak = component.as_weak();
    on_start_move(Box::new(move || {
        if let Some(c) = weak.upgrade() {
            c.window().with_winit_window(|w| {
                let _ = w.drag_window();
            });
        }
    }));
}

/// UAC の盾のアイコンを画面で使える画像にする。取れなければ空の画像
pub fn shield_image() -> slint::Image {
    crate::os::shield_icon()
        .map(|(width, height, rgba)| {
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &rgba, width, height,
            );
            slint::Image::from_rgba8(buffer)
        })
        .unwrap_or_default()
}

/// 既定のブラウザで開く（https だけ）
pub fn open_url(url: &str) {
    if url.starts_with("https://") {
        let _ = std::process::Command::new("explorer").arg(url).spawn();
    }
}

/// 文言を日本語にする（当面は日本語のみ）
pub fn select_language() -> Result<(), slint::PlatformError> {
    slint::select_bundled_translation("ja")
        .map_err(|e| slint::PlatformError::Other(format!("文言を読み込めません: {e}")))
}
