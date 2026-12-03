mod output;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use audio_swapper_core::binary::{Toolset, default_bin_dir};
use audio_swapper_core::install::ReleaseAssets;
use audio_swapper_core::install::http::HttpRemote;
use audio_swapper_core::install::update::{InstallEvent, ensure_tools};
use audio_swapper_core::muxer::MuxOptions;
use audio_swapper_core::pipeline::{Event, Warning, swap_audio};
use audio_swapper_core::probe::AudioWarning;
use audio_swapper_core::runner::Runner;
use clap::Parser;
use indicatif::{ProgressBar, ProgressStyle};

use crate::output::resolve_output;

/// YouTube 動画の音源を差し替えた動画ファイルを作る。
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// 元動画の YouTube URL
    url: String,
    /// 差し替える音声ファイル（推奨: 48kHz / 24bit リニア PCM WAV）
    audio: PathBuf,
    /// 出力先（ファイル、または既存のディレクトリ）。
    /// 省略時はカレントディレクトリに動画タイトル名で出力する。既存ファイルは上書きする
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// 短辺 1440 未満の映像を 1440p へアップスケールする（DNxHR / MOV で出力）
    #[arg(long)]
    upscale: bool,
    /// YouTube の再生音量（-14 LUFS）に合わせて音声を下げる処理を行わない
    #[arg(long)]
    no_normalize: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    match run(&args).await {
        Ok(path) => {
            println!("完了: {}", path.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("エラー: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: &Args) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let tools = Toolset::new(default_bin_dir().ok_or("外部ツールの配置先を決定できません")?);
    let assets = ReleaseAssets::current().ok_or("このプラットフォームには対応していません")?;
    let cwd = std::env::current_dir()?;
    let options = MuxOptions {
        upscale: args.upscale,
        normalize: !args.no_normalize,
    };
    let bar = ProgressBar::new_spinner();
    bar.enable_steady_tick(Duration::from_millis(100));

    let ensured = ensure_tools(
        &HttpRemote::new()?,
        &tools,
        &assets,
        &mut |event| match event {
            InstallEvent::Checking => bar.set_message("外部ツールの更新を確認中…"),
            InstallEvent::Planned(_) => {}
            InstallEvent::Downloading(package) => {
                bar.set_message(format!("{package} をダウンロード中…"))
            }
            InstallEvent::Progress {
                package,
                downloaded,
                total: Some(total),
            } if total > 0 => bar.set_message(format!(
                "{package} をダウンロード中… {:.0}%",
                downloaded as f64 / total as f64 * 100.0
            )),
            InstallEvent::Progress { .. } => {}
        },
    )
    .await;
    let ensured = match ensured {
        Ok(report) => report,
        Err(e) => {
            bar.finish_and_clear();
            return Err(format!(
                "外部ツールを用意できません（配置先: {}）: {e}",
                tools.dir().display()
            )
            .into());
        }
    };
    if !ensured.installed.is_empty() {
        let names: Vec<String> = ensured.installed.iter().map(ToString::to_string).collect();
        say(
            &bar,
            format!("外部ツールを取得しました: {}", names.join(", ")),
        );
    }
    if let Some(reason) = &ensured.check_failed {
        say(
            &bar,
            format!(
                "警告: 外部ツールの更新を確認できなかったため、配置済みの版で続行します（{reason}）"
            ),
        );
    }

    let output = swap_audio(
        &Runner::new(tools),
        &args.url,
        &args.audio,
        &options,
        |stem, ext| resolve_output(args.output.as_deref(), &cwd, stem, ext),
        &mut |event| report(&bar, &options, event),
    )
    .await;
    bar.finish_and_clear();
    Ok(output?)
}

/// 進行状況を端末に表示する。
fn report(bar: &ProgressBar, options: &MuxOptions, event: Event) {
    match event {
        Event::FetchingInfo => bar.set_message("動画情報を取得中…"),
        Event::VideoSelected {
            format_id,
            width,
            height,
            vcodec,
            dynamic_range,
        } => say(
            bar,
            format!(
                "映像: {}x{} {} {}（format {format_id}）",
                width.map_or("?".to_string(), |w| w.to_string()),
                height.map_or("?".to_string(), |h| h.to_string()),
                vcodec.as_deref().unwrap_or("?"),
                dynamic_range.as_deref().unwrap_or("SDR"),
            ),
        ),
        Event::Downloading { fraction } => bar.set_message(match fraction {
            Some(f) => format!("映像をダウンロード中… {:.0}%", f * 100.0),
            None => "映像をダウンロード中…".to_string(),
        }),
        Event::Analyzing => bar.set_message("映像・音声を解析中…"),
        Event::MeasuringLoudness => bar.set_message("音声のラウドネスを測定中…"),
        Event::Muxing { fraction } => {
            if bar.length().is_none() {
                bar.set_length(1000);
                bar.set_style(
                    ProgressStyle::with_template("{msg} [{bar:40}] {percent:>3}%")
                        .expect("固定のテンプレート")
                        .progress_chars("=> "),
                );
                bar.set_message("結合中");
            }
            bar.set_position((fraction * 1000.0) as u64);
        }
        Event::Warning(warning) => say(bar, format!("警告: {}", describe(&warning, options))),
    }
}

/// プログレスバーを崩さずに1行表示する。
///
/// 端末以外（パイプ・ファイルへのリダイレクト）ではプログレスバーが非表示になり、
/// `ProgressBar::println` の出力も捨てられるため、直接標準エラー出力へ書く
fn say(bar: &ProgressBar, message: String) {
    if bar.is_hidden() {
        eprintln!("{message}");
    } else {
        bar.println(message);
    }
}

fn describe(warning: &Warning, options: &MuxOptions) -> String {
    match warning {
        Warning::MuxedFallback => {
            "映像のみのストリームが無いため、映像・音声一体型のストリーム（低画質の可能性）を使います"
                .to_string()
        }
        Warning::Audio(AudioWarning::Lossy { codec }) => {
            format!("音声が非可逆圧縮（{codec}）です。失われた音質は変換しても戻りません")
        }
        Warning::Audio(AudioWarning::SampleRate { actual }) => {
            format!("音声のサンプルレートが {actual}Hz です。48kHz へ変換します")
        }
        Warning::Audio(AudioWarning::BitDepth { actual }) => format!(
            "音声が {actual}bit です。24bit へ変換しますが、失われた階調は戻りません"
        ),
        Warning::Audio(AudioWarning::FloatSamples) => {
            if options.normalize {
                "音声が浮動小数点 PCM です。0dBFS を超える部分はノーマライズで音割れを防ぎます"
                    .to_string()
            } else {
                "音声が浮動小数点 PCM です。0dBFS を超える部分は 24bit 変換で音割れする恐れがあります"
                    .to_string()
            }
        }
    }
}
