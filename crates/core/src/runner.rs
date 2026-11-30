//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe）の実行。
//!
//! 引数の組み立ては各モジュールの純粋関数に任せ、ここではプロセスの起動と
//! 出力の受け渡しだけを行う。

use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use crate::binary::{Tool, Toolset};
use crate::error::Error;
use crate::loudness::{Loudness, build_measure_args, parse_loudnorm_output};
use crate::probe::{SourceVideo, parse_video_probe};

/// 外部バイナリの実行窓口。
#[derive(Debug, Clone)]
pub struct Runner {
    tools: Toolset,
}

/// 実行結果の標準出力・標準エラー出力（UTF-8 として解釈できない部分は置換）。
struct Output {
    stdout: String,
    stderr: String,
}

impl Runner {
    pub fn new(tools: Toolset) -> Self {
        Self { tools }
    }

    /// 映像ファイルを ffprobe で解析する。
    pub async fn probe_video(&self, path: &Path) -> Result<SourceVideo, Error> {
        let output = self.run(Tool::Ffprobe, probe_args(path)).await?;
        Ok(parse_video_probe(&output.stdout)?)
    }

    /// 音声のうち映像の長さの範囲のラウドネスを測定する。
    pub async fn measure_loudness(
        &self,
        audio: &Path,
        video_duration_secs: f64,
    ) -> Result<Loudness, Error> {
        // 測定結果は info レベルで出力されるため -v error 等で絞らない
        let mut args: Vec<OsString> = vec!["-hide_banner".into(), "-nostats".into()];
        args.extend(build_measure_args(audio, video_duration_secs));
        let output = self.run(Tool::Ffmpeg, args).await?;
        Ok(parse_loudnorm_output(&output.stderr)?)
    }

    async fn run(&self, tool: Tool, args: Vec<OsString>) -> Result<Output, Error> {
        let output = self
            .command(tool)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|source| Error::Spawn { tool, source })?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if !output.status.success() {
            return Err(Error::Failed {
                tool,
                status: output.status,
                stderr,
            });
        }
        Ok(Output { stdout, stderr })
    }

    fn command(&self, tool: Tool) -> Command {
        let mut command = Command::new(self.tools.path(tool));
        // 処理の中断（Future の破棄）時に子プロセスを残さない
        command.kill_on_drop(true);
        #[cfg(windows)]
        {
            // GUI 版から起動した際にコンソールウィンドウが一瞬表示されるのを防ぐ
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }
}

fn probe_args(path: &Path) -> Vec<OsString> {
    vec![
        "-v".into(),
        "error".into(),
        "-print_format".into(),
        "json".into(),
        "-show_format".into(),
        "-show_streams".into(),
        path.into(),
    ]
}
