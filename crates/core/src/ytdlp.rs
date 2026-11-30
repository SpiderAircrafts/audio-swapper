//! yt-dlp のメタデータ（`-J` 出力）の解釈と、最高品質の映像ストリーム選定。

/// yt-dlp が返す `formats` 配列の1要素。選定に必要な項目のみ保持する。
#[derive(Debug, Clone, PartialEq)]
pub struct Format {
    pub format_id: String,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// 選定結果。
#[derive(Debug, PartialEq)]
pub struct SelectedVideo<'a> {
    pub format: &'a Format,
}

/// `formats` から結合に使う最高品質の映像ストリームを選ぶ。
pub fn select_best_video(formats: &[Format]) -> Option<SelectedVideo<'_>> {
    formats
        .iter()
        .find(|f| f.has_video())
        .map(|format| SelectedVideo { format })
}

impl Format {
    fn has_video(&self) -> bool {
        self.vcodec.as_deref() != Some("none")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_only(id: &str) -> Format {
        Format {
            format_id: id.to_string(),
            vcodec: Some("vp9".to_string()),
            acodec: Some("none".to_string()),
            width: Some(1920),
            height: Some(1080),
        }
    }

    #[test]
    fn 映像のみのフォーマットが一つならそれを選ぶ() {
        let formats = vec![video_only("303")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
    }

    #[test]
    fn フォーマットが空ならnoneを返す() {
        assert_eq!(select_best_video(&[]), None);
    }

    fn audio_only(id: &str) -> Format {
        Format {
            format_id: id.to_string(),
            vcodec: Some("none".to_string()),
            acodec: Some("opus".to_string()),
            width: None,
            height: None,
        }
    }

    #[test]
    fn 音声のみのフォーマットは選ばない() {
        let formats = vec![audio_only("251"), video_only("303")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
    }

    #[test]
    fn ストーリーボードは選ばない() {
        // ストーリーボード（サムネイル画像列）は vcodec / acodec ともに "none" で返る
        let storyboard = Format {
            format_id: "sb0".to_string(),
            vcodec: Some("none".to_string()),
            acodec: Some("none".to_string()),
            width: Some(320),
            height: Some(180),
        };

        assert_eq!(select_best_video(&[storyboard]), None);
    }

    #[test]
    fn 音声のみしか無ければnoneを返す() {
        assert_eq!(select_best_video(&[audio_only("251")]), None);
    }
}
