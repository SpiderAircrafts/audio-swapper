//! 枠のないウィンドウの操作（移動・サイズ変更・システムメニュー・影と角丸）。
//!
//! winit の機能を直接使うのはここだけにする。Slint が OS 連携を標準で備えたら置き換える

use audio_swapper_ui::AppWindow;
use slint::ComponentHandle;
use slint::winit_031::WinitWindowAccessor;
use slint::winit_031::winit::dpi::{LogicalPosition, Position};
use slint::winit_031::winit::window::ResizeDirection;

/// 窓操作を画面につなぐ。
pub fn setup(app: &AppWindow) {
    // winit のウィンドウはイベントループの開始後に作られるため、作られるのを待ってから設定する。
    // 取得した Arc を持ち続けるとウィンドウが破棄されなくなるため、待つだけにして都度借りる
    let weak = app.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(app) = weak.upgrade() else { return };
        if app.window().winit_window().await.is_err() {
            return;
        }
        apply_frame_style(&app);
    });

    let weak = app.as_weak();
    app.on_start_move(move || {
        with_window(&weak, |w| {
            let _ = w.drag_window();
        });
    });

    let weak = app.as_weak();
    app.on_start_resize(move |direction| {
        let direction = match direction {
            0 => ResizeDirection::West,
            1 => ResizeDirection::East,
            2 => ResizeDirection::North,
            3 => ResizeDirection::South,
            4 => ResizeDirection::NorthWest,
            5 => ResizeDirection::NorthEast,
            6 => ResizeDirection::SouthWest,
            _ => ResizeDirection::SouthEast,
        };
        with_window(&weak, |w| {
            let _ = w.drag_resize_window(direction);
        });
    });

    let weak = app.as_weak();
    app.on_show_system_menu(move |x, y| {
        with_window(&weak, |w| {
            w.show_window_menu(Position::Logical(LogicalPosition::new(x as f64, y as f64)));
        });
    });
}

/// 枠なしでも OS 標準の影と角丸を付ける（Windows 11）
#[cfg(windows)]
fn apply_frame_style(app: &AppWindow) {
    use slint::winit_031::winit::platform::windows::{CornerPreference, WindowExtWindows};
    app.window().with_winit_window(|w| {
        w.set_undecorated_shadow(true);
        w.set_corner_preference(CornerPreference::Round);
        set_icon(w);
    });
}

/// 実行ファイルに組み込んだアイコン（リソース番号 1）を、ウィンドウにも付ける。
/// 付けないと、タスクバーのプレビューやAlt+Tabの見出しに既定のアイコンが出るため。
/// 小さいアイコン（見出し用）とタスクバー用を、表示倍率に合った大きさで読み込む
#[cfg(windows)]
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

#[cfg(not(windows))]
fn apply_frame_style(_app: &AppWindow) {}

fn with_window(
    weak: &slint::Weak<AppWindow>,
    f: impl FnOnce(&dyn slint::winit_031::winit::window::Window),
) {
    if let Some(app) = weak.upgrade() {
        app.window().with_winit_window(f);
    }
}
