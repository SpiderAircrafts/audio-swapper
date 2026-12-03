//! audio-swapper の画面と表示ロジック。
//!
//! service のトレイトと型だけに依存し、処理の実体（デスクトップ版 / Web 版）には依存しない。

pub mod controller;
pub mod format;
pub mod progress;
pub mod waveform;

slint::include_modules!();
