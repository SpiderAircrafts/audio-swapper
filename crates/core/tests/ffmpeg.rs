//! 実際の ffmpeg / ffprobe（`.dev-bin`）を使う結合テスト。
//!
//! 外部バイナリの起動を伴い時間がかかるため `#[ignore]` にしている。
//! 実行: `cargo test -p audio-swapper-core --test ffmpeg -- --ignored`
//! 事前に `scripts/setup-dev-bin.*` で `.dev-bin` を用意すること。

use std::path::{Path, PathBuf};
use std::process::Command;

mod song;

use audio_swapper_core::binary::{Tool, Toolset, default_bin_dir};
use audio_swapper_core::muxer::{MuxOptions, MuxPaths, plan_output};
use audio_swapper_core::pipeline::{
    Event, OffsetEstimate, Warning, estimate_offset, load_waveform, mux_local,
};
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
        .measure_loudness(&audio, 2.0, 0)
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
    // 音声は 24bit の FLAC（Windows 標準のメディアプレーヤーでも鳴る）で、映像も音声も既定のトラック
    assert_eq!(
        stream_props(&tools, &paths.output, "a"),
        "codec_name=flac|bits_per_raw_sample=24|disposition:default=1"
    );
    assert!(stream_props(&tools, &paths.output, "v").ends_with("disposition:default=1"));
}

/// 最初の `stream`（"v" / "a"）の形式・ビット深度・既定のトラックかを、ffprobe の書式で返す
fn stream_props(tools: &Toolset, file: &Path, stream: &str) -> String {
    let output = Command::new(tools.path(Tool::Ffprobe))
        .args(["-v", "error", "-select_streams", &format!("{stream}:0")])
        .args([
            "-show_entries",
            "stream=codec_name,bits_per_raw_sample:stream_disposition=default",
        ])
        .args(["-of", "compact=p=0"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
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
    let measured = runner.measure_loudness(&output, 2.0, 0).await.unwrap();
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

/// `at_sample` 標本目にだけ音（クリック）がある、2秒・モノラルの音声
fn click_audio(tools: &Toolset, dir: &Path, rate: u32, at_sample: u32) -> PathBuf {
    let source = format!("aevalsrc=exprs='if(eq(n,{at_sample}),0.9,0)':s={rate}:d=2");
    generate(
        tools,
        &dir.join(format!("click_{rate}.wav")),
        &["-f", "lavfi", "-i", &source, "-c:a", "pcm_s24le"],
    )
}

/// 出力の音声を復号した標本（モノラル）
fn decode_samples(tools: &Toolset, file: &Path) -> Vec<i32> {
    let output = Command::new(tools.path(Tool::Ffmpeg))
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-map", "0:a:0", "-f", "s32le", "-c:a", "pcm_s32le", "-"])
        .output()
        .unwrap();
    let (frames, _) = output.stdout.as_chunks::<4>();
    frames.iter().map(|&b| i32::from_le_bytes(b)).collect()
}

/// 振幅が最大の標本の位置（クリックの位置）
fn click_position(samples: &[i32]) -> usize {
    samples
        .iter()
        .enumerate()
        .max_by_key(|&(_, v)| v.unsigned_abs())
        .unwrap()
        .0
}

/// 音源を `offset` 標本ずらして結合した出力を作る
async fn mux_with_offset(runner: &Runner, video: &Path, audio: &Path, offset: i64) -> PathBuf {
    let source = runner.probe_video(video).await.unwrap();
    let options = MuxOptions {
        audio_offset_samples: offset,
        ..Default::default()
    };
    let plan = plan_output(&source, &options);
    let dir = audio.parent().unwrap();
    let paths = MuxPaths {
        video: video.to_path_buf(),
        audio: audio.to_path_buf(),
        output: dir.join(format!("shift_{offset}.{}", plan.extension())),
    };
    runner.mux(&paths, &plan, |_| {}).await.unwrap();
    paths.output
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで音源を1標本単位で遅らせたり早めたりできる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    // 1秒の位置（24000標本目）にだけクリックがある 48kHz の音源
    let audio = click_audio(&tools, dir.path(), 48_000, 24_000);
    let runner = Runner::new(tools.clone());

    for (offset, expected) in [
        (0, 24_000),
        (1, 24_001),
        (10, 24_010),
        (-1, 23_999),
        (-10, 23_990),
    ] {
        let output = mux_with_offset(&runner, &video, &audio, offset).await;
        let samples = decode_samples(&tools, &output);

        assert_eq!(click_position(&samples), expected, "ずらす量 {offset}");
        // ずらしても、音声は映像の長さちょうど（2秒 = 96000標本）のまま。
        // パケットの時刻から求めると MKV の時刻の丸めで誤差が出るため、復号した標本数で確かめる
        assert_eq!(samples.len(), 96_000, "ずらす量 {offset}");
    }
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで48khz以外の音源も出力の1標本単位でずらせる() {
    // ずらす量は出力（48kHz）の標本数のため、44.1kHz の音源でも 48kHz の1標本ずつずれる
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let video = hdr_video(&tools, dir.path());
    let audio = click_audio(&tools, dir.path(), 44_100, 22_050);
    let runner = Runner::new(tools.clone());

    let position = async |offset| {
        let output = mux_with_offset(&runner, &video, &audio, offset).await;
        click_position(&decode_samples(&tools, &output))
    };
    let base = position(0).await;
    let later = position(1).await;
    let earlier = position(-10).await;

    assert_eq!(later, base + 1);
    assert_eq!(earlier, base - 10);
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで音声をモノラル_指定のサンプルレートの標本の列に復号できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    // 1秒目（48000標本目）にだけクリックがある、2秒の 48kHz 音源
    let audio = click_audio(&tools, dir.path(), 48_000, 48_000);
    let runner = Runner::new(tools.clone());

    let samples = runner.decode_mono(&audio, 8_000).await.unwrap();

    // 2秒 × 8000Hz
    assert_eq!(samples.len(), 16_000);
    // クリックは 8kHz でも1秒目（8000標本目）の付近に残る
    let peak = samples
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap()
        .0;
    assert!((7_995..=8_005).contains(&peak), "{peak}");
}

/// 元動画の音声を模した、20秒・48kHz の opus（YouTube の音声と同じ形式）。
/// 周期性のない桃色雑音を、音楽の代わりに使う
fn original_opus(tools: &Toolset, dir: &Path, seed: u32) -> PathBuf {
    let source = format!("anoisesrc=d=20:c=pink:r=48000:a=0.3:seed={seed}");
    generate(
        tools,
        &dir.join(format!("original_{seed}.webm")),
        &[
            "-f", "lavfi", "-i", &source, "-c:a", "libopus", "-b:a", "160k",
        ],
    )
}

/// 元動画の音声と同じ録音の別ミックスを模した音源（音色と音量を変えた 24bit WAV）。
/// `filter` で冒頭を削ったり無音を足したりして、元動画の音声とずらす
fn remixed_wav(tools: &Toolset, dir: &Path, seed: u32, filter: &str, rate: u32) -> PathBuf {
    let source = format!("anoisesrc=d=20:c=pink:r=48000:a=0.3:seed={seed}");
    let filters = format!("{filter},treble=g=-6,bass=g=3,volume=0.6,aresample={rate}");
    generate(
        tools,
        &dir.join(format!("remix_{seed}_{rate}_{}.wav", filter.len())),
        &[
            "-f",
            "lavfi",
            "-i",
            &source,
            "-af",
            &filters,
            "-c:a",
            "pcm_s24le",
        ],
    )
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで同じ録音の別ミックスのズレを標本単位で推定できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let original = original_opus(&tools, dir.path(), 7);
    let runner = Runner::new(tools.clone());

    // 音源の冒頭 1234 標本が欠けている → 1234 標本遅らせれば重なる
    let trimmed = remixed_wav(
        &tools,
        dir.path(),
        7,
        "atrim=start_sample=1234,asetpts=PTS-STARTPTS",
        48_000,
    );
    // 音源の冒頭に 2000 標本の無音がある → 2000 標本早めれば重なる
    let padded = remixed_wav(&tools, dir.path(), 7, "adelay=delays=2000S:all=1", 48_000);

    // 同じ録音どうしは波形で比べるため、標本単位で求まり、自信もある
    let confident = |samples| {
        Some(OffsetEstimate {
            samples,
            confident: true,
        })
    };
    assert_eq!(
        estimate_offset(&runner, &original, &trimmed).await.unwrap(),
        confident(1234)
    );
    assert_eq!(
        estimate_offset(&runner, &original, &padded).await.unwrap(),
        confident(-2000)
    );
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで44_1khzの音源も出力の標本単位でズレを推定できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let original = original_opus(&tools, dir.path(), 7);
    let runner = Runner::new(tools.clone());
    let trimmed = remixed_wav(
        &tools,
        dir.path(),
        7,
        "atrim=start_sample=1234,asetpts=PTS-STARTPTS",
        44_100,
    );

    let estimate = estimate_offset(&runner, &original, &trimmed)
        .await
        .unwrap()
        .unwrap();

    // 44.1kHz へ変換した時点で標本の位置は丸められるため、1標本の誤差は許す
    assert!((1233..=1235).contains(&estimate.samples), "{estimate:?}");
    assert!(estimate.confident);
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで別の音声どうしなら自信を持って提案しない() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let original = original_opus(&tools, dir.path(), 7);
    let unrelated = remixed_wav(&tools, dir.path(), 8, "anull", 48_000);
    let runner = Runner::new(tools.clone());

    let estimate = estimate_offset(&runner, &original, &unrelated)
        .await
        .unwrap();

    // 候補の位置を返す場合も、自信が低いと知らせる
    assert!(estimate.is_none_or(|e| !e.confident), "{estimate:?}");
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegでキーを変えた音源も音の出だしと和音の流れで位置を推定できる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let samples = song::render(1);
    let opus = ["-c:a", "libopus", "-b:a", "160k"];
    let wav = ["-c:a", "pcm_s24le"];
    let original = song::write(
        &tools,
        &samples,
        "anull",
        &opus,
        &dir.path().join("orig.webm"),
    );
    // 同じ録音のキーだけを +3 半音にし、冒頭を 1.5 秒切る → 72000 標本遅らせれば重なる
    let up3 = 2f32.powf(3.0 / 12.0);
    let filter = format!("rubberband=pitch={up3},atrim=start=1.5,asetpts=PTS-STARTPTS");
    let shifted = song::write(&tools, &samples, &filter, &wav, &dir.path().join("up3.wav"));
    let runner = Runner::new(tools.clone());

    let estimate = estimate_offset(&runner, &original, &shifted)
        .await
        .unwrap()
        .unwrap();

    // キーを変えると波形が一致しないため標本単位にはならない。キーを変える処理自体の
    // 遅れ（数 ms）もあるため、10ms（480 標本）までの誤差は許す
    assert!((estimate.samples - 72_000).abs() <= 480, "{estimate:?}");
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegで音声ファイルから10msごとの波形を作れる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    // 1秒目にだけクリックがある、2秒の音源
    let audio = click_audio(&tools, dir.path(), 48_000, 48_000);
    let runner = Runner::new(tools.clone());

    let peaks = load_waveform(&runner, &audio).await.unwrap();

    // 2秒 × 100区間
    assert_eq!(peaks.len(), 200);
    let loudest = peaks
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    assert!((99..=100).contains(&loudest), "{loudest}");
}

/// 画像の `x`, `y` の画素の透明度（0=透明 … 255=不透明）
fn alpha_at(tools: &Toolset, image: &Path, x: u32, y: u32) -> u8 {
    let output = Command::new(tools.path(Tool::Ffmpeg))
        .args(["-v", "error", "-i"])
        .arg(image)
        .args([
            "-vf",
            &format!("crop=1:1:{x}:{y},format=rgba"),
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    output.stdout[3]
}

#[tokio::test]
#[ignore = "実際の ffmpeg を使うため明示実行のみ"]
async fn 実際のffmpegでサムネイルから端が透明に溶けるシアターブラーの画像を作れる() {
    let tools = tools();
    let dir = tempfile::tempdir().unwrap();
    let thumbnail = generate(
        &tools,
        &dir.path().join("thumb.png"),
        &["-f", "lavfi", "-i", "testsrc2=s=640x360", "-frames:v", "1"],
    );
    let glow = dir.path().join("glow.png");
    let runner = Runner::new(tools.clone());

    runner.make_glow(&thumbnail, &glow).await.unwrap();

    // 画像の端は透明で、中央（動画に重なる部分）は不透明
    assert_eq!(alpha_at(&tools, &glow, 0, 0), 0);
    assert_eq!(alpha_at(&tools, &glow, 192, 150), 255);
}
