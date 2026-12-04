//! audio-swapper のコアロジック。
//!
//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）の制御と、
//! 映像ストリーム選定・尺補正・結合モード決定を担う。

pub mod align;
pub mod app_update;
pub mod binary;
pub mod duration;
pub mod error;
pub mod install;
pub mod loudness;
pub mod muxer;
pub mod naming;
pub mod pipeline;
pub mod probe;
pub mod progress;
pub mod runner;
pub mod thumbnail;
pub mod waveform;
pub mod ytdlp;
