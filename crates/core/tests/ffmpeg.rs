//! 実際の ffmpeg / ffprobe（`.dev-bin`）を使う結合テスト。
//!
//! 外部バイナリの起動を伴い時間がかかるため `#[ignore]` にしている。
//! 実行: `cargo test -p audio-swapper-core --test ffmpeg -- --ignored`
//! 事前に `scripts/setup-dev-bin.*` で `.dev-bin` を用意すること。

use std::path::{Path, PathBuf};
use std::process::Command;

use audio_swapper_core::binary::{Tool, Toolset, default_bin_dir};
use audio_swapper_core::muxer::{MuxOptions, MuxPaths, plan_output};
use audio_swapper_core::pipeline::{Event, Warning, mux_local};
use audio_swapper_core::probe::AudioWarning;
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

/// ストリームの実際の終端時刻（最後のパケットの pts + duration）。
/// Matroska はストリーム単位の duration を持たず、format の duration は
/// 最長ストリームに合わせられるため、パケットから求める
fn stream_end_secs(tools: &Toolset, file: &Path, stream: &str) -> f64 {
    let output = Command::new(tools.path(Tool::Ffprobe))
        .args(["-v", "error", "-select_streams", &format!("{stream}:0")])
        .args(["-show_entries", "packet=pts_time,duration_time"])
        .args(["-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap();
    let (pts, dur) = last.trim().trim_end_matches(',').split_once(',').unwrap();
    pts.parse::<f64>().unwrap() + dur.parse::<f64>().unwrap()
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで無劣化結合し音声を映像の長さちょうどに揃え進捗を通知する() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    // 音声（3秒）は映像（2秒）より長い
    let audio = hot_float_audio(&tools, dir.path());
    let runner = Runner::new(tools.clone());
    let source = runner.probe_video(&video).await.unwrap();
    let mut plan = plan_output(&source, &MuxOptions::default());
    plan.audio_gain_db = -10.0;
    let paths = MuxPaths {
        video,
        audio,
        output: dir.path().join(format!("out.{}", plan.extension())),
    };

    let mut events = Vec::new();
    runner.mux(&paths, &plan, |p| events.push(p)).await.unwrap();

    assert_eq!(stream_end_secs(&tools, &paths.output, "v"), 2.0);
    assert_eq!(stream_end_secs(&tools, &paths.output, "a"), 2.0);
    assert!(events.last().unwrap().finished, "{events:?}");
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで10bit_hdr映像をdnxhr_hqxで1440pへアップスケールし色情報を引き継ぐ() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    let audio = hot_float_audio(&tools, dir.path());
    let runner = Runner::new(tools.clone());
    let source = runner.probe_video(&video).await.unwrap();
    let options = MuxOptions {
        upscale: true,
        ..Default::default()
    };
    let plan = plan_output(&source, &options);
    let paths = MuxPaths {
        video,
        audio,
        output: dir.path().join(format!("out.{}", plan.extension())),
    };

    runner.mux(&paths, &plan, |_| {}).await.unwrap();

    let output = runner.probe_video(&paths.output).await.unwrap();
    assert_eq!(paths.output.extension().unwrap(), "mov");
    assert_eq!((output.width, output.height), (2560, 1440));
    assert_eq!(output.bit_depth, 10);
    assert_eq!(output.color_primaries.as_deref(), Some("bt2020"));
    assert_eq!(output.color_transfer.as_deref(), Some("smpte2084"));
    assert_eq!(output.color_space.as_deref(), Some("bt2020nc"));
    assert_eq!(stream_end_secs(&tools, &paths.output, "a"), 2.0);
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffprobeで音声の形式と尺を解析できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let audio = hot_float_audio(&tools, dir.path());

    let source = Runner::new(tools).probe_audio(&audio).await.unwrap();

    assert_eq!(source.codec, "pcm_f32le");
    assert_eq!(source.sample_rate, Some(48000));
    assert_eq!(source.duration_secs, 3.0);
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 出力先に既存ファイルがあれば上書きする() {
    // 同名ファイルの回避は出力パスを決める呼び出し側（GUI 等）の責務とし、core は上書きする
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    let audio = hot_float_audio(&tools, dir.path());
    let runner = Runner::new(tools.clone());
    let source = runner.probe_video(&video).await.unwrap();
    let plan = plan_output(&source, &MuxOptions::default());
    let output = dir.path().join(format!("out.{}", plan.extension()));
    std::fs::write(&output, b"existing").unwrap();
    let paths = MuxPaths {
        video,
        audio,
        output,
    };

    runner.mux(&paths, &plan, |_| {}).await.unwrap();

    assert_eq!(stream_end_secs(&tools, &paths.output, "v"), 2.0);
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn ダウンロード済み映像と音声から解析_測定_結合までを行い警告と進捗を通知する() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    let audio = hot_float_audio(&tools, dir.path());
    let runner = Runner::new(tools.clone());
    let out_dir = dir.path().to_path_buf();

    let mut events = Vec::new();
    let output = mux_local(
        &runner,
        &video,
        &audio,
        &MuxOptions::default(),
        |ext| out_dir.join(format!("result.{ext}")),
        &mut |e| events.push(e),
    )
    .await
    .unwrap();

    assert_eq!(output, dir.path().join("result.mkv"));
    assert!(events.contains(&Event::Warning(Warning::Audio(AudioWarning::FloatSamples))));
    assert!(events.contains(&Event::Muxing { fraction: 1.0 }));
    // 0dBFS 超えの音声がノーマライズされ、音割れせずに出力されていること
    let measured = runner.measure_loudness(&output, 2.0).await.unwrap();
    assert!(measured.true_peak_dbtp <= -1.0, "{measured:?}");
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで動画のサムネイル画像を書き出せる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    let dest = dir.path().join("thumb.png");
    let runner = Runner::new(tools.clone());

    runner.extract_thumbnail(&video, 1.0, &dest).await.unwrap();

    // 静止画は尺を持たず probe_video では読めないため、幅だけを ffprobe で確かめる
    let output = Command::new(tools.path(Tool::Ffprobe))
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=width",
            "-of",
            "csv=p=0",
        ])
        .arg(&dest)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "640");
}
