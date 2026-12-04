//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe）の実行。
//!
//! 引数の組み立ては各モジュールの純粋関数に任せ、ここではプロセスの起動と
//! 出力の受け渡しだけを行う。

use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

use crate::binary::{Tool, Toolset};
use crate::error::Error;
use crate::loudness::{Loudness, build_measure_args, parse_loudnorm_output};
use crate::muxer::{MuxPaths, OutputPlan, build_ffmpeg_args};
use crate::probe::{SourceAudio, SourceVideo, parse_audio_probe, parse_video_probe};
use crate::progress::{FfmpegProgress, ProgressParser};
use crate::thumbnail::{glow_args, thumbnail_args};
use crate::waveform::{
    decode_args, decode_head_args, decode_range_args, decode_stereo_args, samples_from_f32le,
    samples_from_s16le,
};
use crate::ytdlp::{
    DownloadProgress, DownloadSource, VideoInfo, download_args, find_downloaded_file, info_args,
    parse_download_progress, parse_video_info,
};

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

    /// 作業用の一時フォルダ（ダウンロードした映像など）を作る場所
    pub fn temp_dir(&self) -> PathBuf {
        self.tools.temp_dir()
    }

    /// YouTube の動画情報（フォーマット一覧を含む）を取得する。
    pub async fn fetch_info(&self, url: &str) -> Result<VideoInfo, Error> {
        let output = self.run(Tool::YtDlp, info_args(&self.tools, url)).await?;
        parse_video_info(&output.stdout).map_err(Error::VideoInfo)
    }

    /// 指定フォーマット（映像に限らず、元動画の音声のみのものも）を `out_dir` へダウンロードし、
    /// 保存先のパスを返す。
    pub async fn download_video(
        &self,
        source: DownloadSource<'_>,
        format_id: &str,
        out_dir: &Path,
        mut on_progress: impl FnMut(DownloadProgress),
    ) -> Result<PathBuf, Error> {
        let args = download_args(&self.tools, source, format_id, out_dir);
        self.run_streaming(Tool::YtDlp, args, |line| {
            if let Some(progress) = parse_download_progress(line) {
                on_progress(progress);
            }
        })
        .await?;
        find_downloaded_file(out_dir).ok_or(Error::DownloadedFileMissing)
    }

    /// 映像ファイルを ffprobe で解析する。
    pub async fn probe_video(&self, path: &Path) -> Result<SourceVideo, Error> {
        let output = self.run(Tool::Ffprobe, probe_args(path)).await?;
        Ok(parse_video_probe(&output.stdout)?)
    }

    /// 音声ファイルを ffprobe で解析する。
    pub async fn probe_audio(&self, path: &Path) -> Result<SourceAudio, Error> {
        let output = self.run(Tool::Ffprobe, probe_args(path)).await?;
        Ok(parse_audio_probe(&output.stdout)?)
    }

    /// 音声のうち、`audio_offset_samples` だけずらした後の映像の長さの範囲の
    /// ラウドネスを測定する。
    pub async fn measure_loudness(
        &self,
        audio: &Path,
        video_duration_secs: f64,
        audio_offset_samples: i64,
    ) -> Result<Loudness, Error> {
        // 測定結果は info レベルで出力されるため -v error 等で絞らない
        let mut args: Vec<OsString> = vec!["-hide_banner".into(), "-nostats".into()];
        args.extend(build_measure_args(
            audio,
            video_duration_secs,
            audio_offset_samples,
        ));
        let output = self.run(Tool::Ffmpeg, args).await?;
        Ok(parse_loudnorm_output(&output.stderr)?)
    }

    /// 音声をモノラル・`sample_rate` の標本の列に復号する（波形の表示や位置合わせ用）。
    pub async fn decode_mono(&self, audio: &Path, sample_rate: u32) -> Result<Vec<f32>, Error> {
        let output = self
            .run_raw(Tool::Ffmpeg, decode_args(audio, sample_rate))
            .await?;
        Ok(samples_from_f32le(&output.stdout))
    }

    /// 試聴用に、音声をステレオ・`sample_rate` の 16bit 標本の列（左右交互）に復号する。
    pub async fn decode_stereo(&self, audio: &Path, sample_rate: u32) -> Result<Vec<i16>, Error> {
        let output = self
            .run_raw(Tool::Ffmpeg, decode_stereo_args(audio, sample_rate))
            .await?;
        Ok(samples_from_s16le(&output.stdout))
    }

    /// [`Self::decode_mono`] と同じく復号するが、先頭から `secs` 秒だけを読む。
    pub async fn decode_mono_head(
        &self,
        audio: &Path,
        sample_rate: u32,
        secs: f64,
    ) -> Result<Vec<f32>, Error> {
        let output = self
            .run_raw(Tool::Ffmpeg, decode_head_args(audio, sample_rate, secs))
            .await?;
        Ok(samples_from_f32le(&output.stdout))
    }

    /// 音声のうち `range`（`sample_rate` での標本番号）の範囲だけを、モノラルの標本の列に復号する。
    pub async fn decode_mono_range(
        &self,
        audio: &Path,
        sample_rate: u32,
        range: Range<i64>,
    ) -> Result<Vec<f32>, Error> {
        let output = self
            .run_raw(Tool::Ffmpeg, decode_range_args(audio, sample_rate, range))
            .await?;
        Ok(samples_from_f32le(&output.stdout))
    }

    /// `video` の `at_secs` 秒の1コマをサムネイル画像として `dest` へ書き出す。
    pub async fn extract_thumbnail(
        &self,
        video: &Path,
        at_secs: f64,
        dest: &Path,
    ) -> Result<(), Error> {
        let mut args: Vec<OsString> = ["-hide_banner", "-nostdin", "-v", "error", "-y"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.extend(thumbnail_args(video, at_secs, dest));
        self.run(Tool::Ffmpeg, args).await?;
        Ok(())
    }

    /// サムネイル画像 `thumbnail` から、シアターブラーの画像を `dest` へ書き出す。
    pub async fn make_glow(&self, thumbnail: &Path, dest: &Path) -> Result<(), Error> {
        let mut args: Vec<OsString> = ["-hide_banner", "-nostdin", "-v", "error", "-y"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.extend(glow_args(thumbnail, dest));
        self.run(Tool::Ffmpeg, args).await?;
        Ok(())
    }

    /// 映像と音声を結合する。進捗はブロックごとに `on_progress` へ通知する。
    ///
    /// 出力先が既に存在する場合は上書きする。同名ファイルを避けるかどうかは、
    /// 出力パスを決める呼び出し側（CLI / GUI）が判断する。
    pub async fn mux(
        &self,
        paths: &MuxPaths,
        plan: &OutputPlan,
        mut on_progress: impl FnMut(FfmpegProgress),
    ) -> Result<(), Error> {
        let tool = Tool::Ffmpeg;
        #[rustfmt::skip]
        let mut args: Vec<OsString> = [
            "-hide_banner", "-nostdin", "-nostats", "-v", "error",
            "-progress", "pipe:1",
            "-y",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        args.extend(build_ffmpeg_args(paths, plan));

        let mut parser = ProgressParser::default();
        self.run_streaming(tool, args, |line| {
            if let Some(progress) = parser.feed(line) {
                on_progress(progress);
            }
        })
        .await
    }

    /// 標準出力を1行ずつ `on_line` へ渡しながら実行する（進捗の読み取り用）。
    async fn run_streaming(
        &self,
        tool: Tool,
        args: Vec<OsString>,
        mut on_line: impl FnMut(&str),
    ) -> Result<(), Error> {
        let mut child = self
            .command(tool)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| Error::Spawn { tool, source })?;
        let stdout = child.stdout.take().expect("stdout は piped で起動している");
        let mut stderr = child.stderr.take().expect("stderr は piped で起動している");

        // 片方のパイプだけを読むと、もう片方のバッファが溢れて子プロセスが停止し得るため並行して読む
        let read_stdout = async {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                on_line(&line);
            }
        };
        let read_stderr = async {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        };
        let ((), stderr_text) = tokio::join!(read_stdout, read_stderr);

        let status = child
            .wait()
            .await
            .map_err(|source| Error::Spawn { tool, source })?;
        if !status.success() {
            return Err(Error::Failed {
                tool,
                status,
                stderr: stderr_text,
            });
        }
        Ok(())
    }

    async fn run(&self, tool: Tool, args: Vec<OsString>) -> Result<Output, Error> {
        let output = self.run_raw(tool, args).await?;
        Ok(Output {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    /// 標準出力を加工せずに受け取る（復号した音声などのバイナリ用）。
    async fn run_raw(
        &self,
        tool: Tool,
        args: Vec<OsString>,
    ) -> Result<std::process::Output, Error> {
        let output = self
            .command(tool)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|source| Error::Spawn { tool, source })?;
        if !output.status.success() {
            return Err(Error::Failed {
                tool,
                status: output.status,
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }
        Ok(output)
    }

    fn command(&self, tool: Tool) -> Command {
        let mut command = Command::new(self.tools.path(tool));
        // 処理の中断（Future の破棄）時に子プロセスを残さない
        command.kill_on_drop(true);
        if let Some(cache) = self.tools.cache_dir() {
            // yt-dlp の実行ファイル自身も一時フォルダへ展開されるため、一時フォルダも差し替える。
            // yt-dlp から起動される deno のキャッシュも同じ置き場所にする
            let temp = self.tools.temp_dir();
            command
                .env("TEMP", &temp)
                .env("TMP", &temp)
                .env("TMPDIR", &temp)
                .env("DENO_DIR", cache.join("deno"));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 外部ツールを起動するときの環境変数（名前 → 値）
    fn envs(runner: &Runner, tool: Tool) -> Vec<(String, Option<String>)> {
        runner
            .command(tool)
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn 作業用の置き場所を指定すると外部ツールの一時ファイルとdenoのキャッシュもそこに置かせる() {
        // yt-dlp の実行ファイル自身も一時フォルダへ展開されるため、一時フォルダも差し替える
        let runner = Runner::new(Toolset::new("bin").with_work_dirs("work", "cache"));

        let envs = envs(&runner, Tool::YtDlp);

        let has = |key: &str, value: &Path| {
            envs.contains(&(key.to_string(), Some(value.display().to_string())))
        };
        assert!(has("TEMP", Path::new("work")), "{envs:?}");
        assert!(has("TMP", Path::new("work")), "{envs:?}");
        assert!(
            has("DENO_DIR", &Path::new("cache").join("deno")),
            "{envs:?}"
        );
    }

    #[test]
    fn 作業用の置き場所を指定しなければ環境変数を変えない() {
        let runner = Runner::new(Toolset::new("bin"));

        assert!(envs(&runner, Tool::YtDlp).is_empty());
    }
}
