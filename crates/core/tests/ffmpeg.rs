//! 実際の ffmpeg / ffprobe（`.dev-bin`）を使う結合テスト。
//!
//! 外部バイナリの起動を伴い時間がかかるため `#[ignore]` にしている。
//! 実行: `cargo test -p audio-swapper-core --test ffmpeg -- --ignored`
//! 事前に `scripts/setup-dev-bin.*` で `.dev-bin` を用意すること。

use std::path::{Path, PathBuf};
use std::process::Command;

use audio_swapper_core::binary::{Tool, Toolset, default_bin_dir};
use audio_swapper_core::runner::Runner;

fn tools() -> Toolset {
    let tools = Toolset::new(default_bin_dir().unwrap());
    assert_eq!(
        tools.missing(),
        vec![],
        "scripts/setup-dev-bin.* で .dev-bin を用意してください"
    );
    tools
}

/// テスト用の素材を ffmpeg の lavfi 入力から生成する。
fn generate(tools: &Toolset, out: &Path, args: &[&str]) -> PathBuf {
    let status = Command::new(tools.path(Tool::Ffmpeg))
        .args(["-v", "error", "-y"])
        .args(args)
        .arg(out)
        .status()
        .unwrap();
    assert!(status.success(), "素材の生成に失敗: {out:?}");
    out.to_path_buf()
}

/// 1920x1080 / 2秒 / 10bit HDR10 タグ付きの VP9 映像（YouTube の HDR 配信を模したもの）
fn hdr_video(tools: &Toolset, dir: &Path) -> PathBuf {
    #[rustfmt::skip]
    let args = [
        "-f", "lavfi", "-i", "testsrc2=s=1920x1080:d=2:r=30",
        "-pix_fmt", "yuv420p10le", "-c:v", "libvpx-vp9", "-profile:v", "2",
        "-deadline", "realtime", "-cpu-used", "8", "-b:v", "2M",
        "-color_primaries", "bt2020", "-color_trc", "smpte2084", "-colorspace", "bt2020nc",
    ];
    generate(tools, &dir.join("video.webm"), &args)
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffprobeで映像の解像度_尺_ビット深度_色情報を解析できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());

    let source = Runner::new(tools).probe_video(&video).await.unwrap();

    assert_eq!((source.width, source.height), (1920, 1080));
    assert_eq!(source.duration_secs, 2.0);
    assert_eq!(source.bit_depth, 10);
    assert_eq!(source.color_transfer.as_deref(), Some("smpte2084"));
}

/// 0dBFS を超える 32bit 浮動小数点 WAV（3秒、+6.9dBFS 付近）
fn hot_float_audio(tools: &Toolset, dir: &Path) -> PathBuf {
    #[rustfmt::skip]
    let args = [
        "-f", "lavfi", "-i", "sine=f=440:d=3:r=48000,volume=25dB",
        "-c:a", "pcm_f32le",
    ];
    generate(tools, &dir.join("hot.wav"), &args)
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで映像の長さの範囲の音声ラウドネスを測定できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let audio = hot_float_audio(&tools, dir.path());

    let measured = Runner::new(tools)
        .measure_loudness(&audio, 2.0)
        .await
        .unwrap();

    // 0dBFS 超えの浮動小数点値をクリップせずに測れていること
    assert!(measured.true_peak_dbtp > 6.0, "{measured:?}");
    assert!(measured.integrated_lufs > 0.0, "{measured:?}");
}
