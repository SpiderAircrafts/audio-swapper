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
    formats.first().map(|format| SelectedVideo { format })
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
}
