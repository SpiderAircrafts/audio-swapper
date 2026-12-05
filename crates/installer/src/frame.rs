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
            set_icon(w);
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

/// 実行ファイルに組み込んだアイコン（リソース番号 1）を、ウィンドウにも付ける。
/// 付けないと、タスクバーのプレビューやAlt+Tabの見出しに既定のアイコンが出るため。
/// 小さいアイコン（見出し用）とタスクバー用を、表示倍率に合った大きさで読み込む
fn set_icon(w: &dyn slint::winit_031::winit::window::Window) {
    use slint::winit_031::winit::dpi::PhysicalSize;
    use slint::winit_031::winit::platform::windows::WinIcon;
    use slint::winit_031::winit::platform::windows::WindowExtWindows;
    let scale = w.scale_factor();
    let load = |logical: f64| {
        let side = (logical * scale).round() as u32;
        WinIcon::from_resource(1, Some(PhysicalSize::new(side, side))).ok()
    };
    if let Some(icon) = load(16.0) {
        w.set_window_icon(Some(icon.into()));
    }
    if let Some(icon) = load(32.0) {
        w.set_taskbar_icon(Some(icon.into()));
    }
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

/// システムのライト・ダークに配色を合わせ、変わったら切り替える
pub fn follow_system_theme<C: ComponentHandle + 'static>(component: &C)
where
    for<'a> crate::Theme<'a>: slint::Global<'a, C>,
{
    use audio_swapper_system_theme::{Scheme, current, watch};
    fn apply<C: ComponentHandle>(component: &C, scheme: Scheme)
    where
        for<'a> crate::Theme<'a>: slint::Global<'a, C>,
    {
        component
            .global::<crate::Theme>()
            .set_dark(scheme == Scheme::Dark);
    }
    apply(component, current());
    let weak = component.as_weak();
    watch(move |scheme| {
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(component) = weak.upgrade() {
                apply(&component, scheme);
            }
        });
    });
}

/// 文言を日本語にする（当面は日本語のみ）
pub fn select_language() -> Result<(), slint::PlatformError> {
    slint::select_bundled_translation("ja")
        .map_err(|e| slint::PlatformError::Other(format!("文言を読み込めません: {e}")))
}
