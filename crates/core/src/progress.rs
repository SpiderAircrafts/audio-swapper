//! ffmpeg の進捗出力（`-progress pipe:1`）の解釈。
//!
//! ffmpeg は `key=value` 形式の行を出力し、`progress=continue` / `progress=end` の行で
//! 1ブロックを区切る。

/// 1ブロック分の進捗。
#[derive(Debug, Clone, PartialEq)]
pub struct FfmpegProgress {
    /// 出力済みの再生時間（秒）。処理開始直後は不明
    pub out_time_secs: Option<f64>,
    /// 処理が完了したか（`progress=end`）
    pub finished: bool,
}

/// 進捗出力を1行ずつ受け取り、ブロックの区切りで進捗を返す。
#[derive(Debug, Default)]
pub struct ProgressParser {
    out_time_secs: Option<f64>,
}

impl ProgressParser {
    pub fn feed(&mut self, line: &str) -> Option<FfmpegProgress> {
        let (key, value) = line.split_once('=')?;
        match key {
            // out_time_ms も出力されるが、名前に反して中身はマイクロ秒のため使わない
            "out_time_us" => {
                self.out_time_secs = value.parse::<f64>().ok().map(|us| us / 1_000_000.0);
                None
            }
            "progress" => Some(FfmpegProgress {
                out_time_secs: self.out_time_secs,
                finished: value == "end",
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実際の `ffmpeg -progress pipe:1` の出力（1ブロック分）
    const END_BLOCK: &str = "frame=30
fps=0.00
stream_0_0_q=-1.0
bitrate=1878.8kbits/s
total_size=234845
out_time_us=1000000
out_time_ms=1000000
out_time=00:00:01.000000
dup_frames=0
drop_frames=0
speed= 130x
progress=end";

    fn feed_all(parser: &mut ProgressParser, block: &str) -> Vec<FfmpegProgress> {
        block.lines().filter_map(|l| parser.feed(l)).collect()
    }

    #[test]
    fn progress行でブロックの処理済み時間と完了を通知する() {
        let mut parser = ProgressParser::default();

        let events = feed_all(&mut parser, END_BLOCK);

        assert_eq!(
            events,
            vec![FfmpegProgress {
                out_time_secs: Some(1.0),
                finished: true,
            }]
        );
    }

    #[test]
    fn 処理中のブロックは未完了として通知する() {
        let mut parser = ProgressParser::default();

        let events = feed_all(
            &mut parser,
            "out_time_us=2500000
progress=continue",
        );

        assert_eq!(
            events,
            vec![FfmpegProgress {
                out_time_secs: Some(2.5),
                finished: false,
            }]
        );
    }

    #[test]
    fn 処理開始直後で時間がn_aなら時間は不明とする() {
        let mut parser = ProgressParser::default();

        let events = feed_all(
            &mut parser,
            "out_time_us=N/A
progress=continue",
        );

        assert_eq!(events[0].out_time_secs, None);
    }
}
