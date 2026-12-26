//! 曲名・アーティスト・アルバムのタブ区切り（メイン画面の Ctrl+C）。
//!
//! 表計算に貼ると列に分かれる。メモや検索欄にもそのまま貼れるように、見出しと最後の改行は付けない。

use crate::export::common::{make_file_name, validate, ExportError, ExportRequest, ExportResult};
use crate::model::{display_title, PlayedTrack};

/// 列と行がずれないように、値の中のタブや改行などの制御文字を空白にする。
fn cell(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// 1 曲分の行。無い項目は空にし、タブは残す（列をずらさない）。
fn row(track: &PlayedTrack) -> String {
    [
        cell(&display_title(track)),
        cell(track.artist.as_deref().unwrap_or_default()),
        cell(track.album.as_deref().unwrap_or_default()),
    ]
    .join("\t")
}

/// 時刻を出さないので、基準より前に始まった曲も除かない。
pub fn render_tracklist(request: &ExportRequest) -> Result<ExportResult, ExportError> {
    validate(request)?;
    Ok(ExportResult {
        text: request
            .tracks
            .iter()
            .map(row)
            .collect::<Vec<_>>()
            .join("\u{a}"),
        warnings: Vec::new(),
        file_name: make_file_name(request, "txt", "-tracks")?,
        encoding: "utf-8",
    })
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::model::{PlayedTime, PlayedTimeSource};

    fn track(
        n: i64,
        title: Option<&str>,
        artist: Option<&str>,
        album: Option<&str>,
    ) -> PlayedTrack {
        let at = Utc.with_ymd_and_hms(2026, 11, 1, 3, 0, 0).unwrap() + TimeDelta::minutes(n * 3);
        let mut t = PlayedTrack::minimal(&format!("sh{n}"), at);
        t.title = title.map(str::to_string);
        t.artist = artist.map(str::to_string);
        t.album = album.map(str::to_string);
        t
    }

    fn request(tracks: &[PlayedTrack]) -> ExportRequest<'_> {
        ExportRequest::new(
            tracks,
            PlayedTime {
                seconds: 15,
                source: PlayedTimeSource::SettingsFile,
            },
            "Asia/Tokyo",
            Utc.with_ymd_and_hms(2026, 11, 7, 0, 0, 0).unwrap(),
            "0.1.0",
        )
    }

    #[test]
    fn rows_keep_columns_and_have_no_trailing_newline() {
        let mut spotify = track(3, None, None, None);
        spotify.spotify_track_id = Some("abc".to_string());
        let tracks = [
            track(1, Some("曲1"), Some("Artist1"), Some("Album1")),
            track(2, Some("曲2"), Some("Artist2"), None),
            spotify,
        ];
        let result = render_tracklist(&request(&tracks)).unwrap();
        assert_eq!(
            result.text,
            "曲1\tArtist1\tAlbum1\n曲2\tArtist2\t\n(Spotify) abc\t\t"
        );
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn tabs_and_newlines_in_values_become_spaces() {
        let tracks = [track(1, Some("a\tb"), Some("c\nd"), Some("\"e\""))];
        let result = render_tracklist(&request(&tracks)).unwrap();
        assert_eq!(result.text, "a b\tc d\t\"e\"");
    }

    #[test]
    fn tracks_before_the_base_are_kept() {
        let tracks = [
            track(1, Some("A"), None, None),
            track(2, Some("B"), None, None),
        ];
        let mut req = request(&tracks);
        req.base_index = 1;
        let result = render_tracklist(&req).unwrap();
        assert_eq!(result.text, "A\t\t\nB\t\t");
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn empty_selection_is_an_error() {
        assert!(render_tracklist(&request(&[])).is_err());
    }
}
