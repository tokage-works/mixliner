//! 読み取り（history）と出力（export）の間で受け渡す値。

use chrono::{DateTime, NaiveDate, Utc};

/// playedTime をどこから取ったか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayedTimeSource {
    SettingsFile,
    Manual,
    Fallback,
    /// Serato の履歴。時刻はデッキに読み込んだ時刻で、ずらさない（serato.rs）
    SeratoLoad,
    VirtualDj,
    VirtualDjDefault,
    VirtualDjManual,
    Traktor,
    TraktorDefault,
    TraktorManual,
}

impl PlayedTimeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SettingsFile => "settings_file",
            Self::Manual => "manual",
            Self::Fallback => "fallback",
            Self::SeratoLoad => "serato_load",
            Self::VirtualDj => "virtualdj_settings",
            Self::VirtualDjDefault => "virtualdj_default",
            Self::VirtualDjManual => "virtualdj_manual",
            Self::Traktor => "traktor_settings",
            Self::TraktorDefault => "traktor_default",
            Self::TraktorManual => "traktor_manual",
        }
    }
}

/// 履歴の 1 行（1 回の再生）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlayedTrack {
    /// djmdSongHistory.ID
    pub song_history_id: String,
    pub rowid: i64,
    pub history_id: Option<String>,
    pub track_no: Option<i64>,
    pub content_id: Option<String>,
    /// created_at を UTC にしたもの（ミリ秒まで）
    pub created_at_utc: DateTime<Utc>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub label: Option<String>,
    pub key: Option<String>,
    pub bpm: Option<f64>,
    pub length_seconds: Option<f64>,
    /// DB の長さが整数だったか。Python 版は DB の値をそのまま持つので、JSON の出力で
    /// 415 と 415.0 を同じに書き分けるために覚えておく
    pub length_is_integer: bool,
    /// Spotify の曲なら 22 桁の ID
    pub spotify_track_id: Option<String>,
    /// $A7: 形式で読めなかった項目（title / artist / album）
    pub encrypted_fields: Vec<String>,
    /// djmdContent.ImagePath（share 配下の相対パス）。なければ None
    pub image_path: Option<String>,
    /// 0〜5 に直した評価。なければ None
    pub rating: Option<i64>,
    /// djmdContent.Commnt（前後の空白を除く。改行は残す）
    pub comment: Option<String>,
    pub release_year: Option<i64>,
    pub play_count: Option<i64>,
    /// djmdContent.StockDate（rekordbox の追加日。YYYY-MM-DD）。なければ None
    pub date_added: Option<String>,
    pub remixer: Option<String>,
    pub composer: Option<String>,
    pub original_artist: Option<String>,
    /// マイタグ名（グループの順、タグの順）
    pub my_tags: Vec<String>,
}

impl PlayedTrack {
    /// 必須の項目だけを持つ値を作る。残りは None / 空。テストと、読み取りの組み立ての出発点に使う。
    pub fn minimal(song_history_id: &str, created_at_utc: DateTime<Utc>) -> PlayedTrack {
        PlayedTrack {
            song_history_id: song_history_id.to_string(),
            rowid: 0,
            history_id: None,
            track_no: None,
            content_id: None,
            created_at_utc,
            title: None,
            artist: None,
            album: None,
            genre: None,
            label: None,
            key: None,
            bpm: None,
            length_seconds: None,
            length_is_integer: false,
            spotify_track_id: None,
            encrypted_fields: Vec::new(),
            image_path: None,
            rating: None,
            comment: None,
            release_year: None,
            play_count: None,
            date_added: None,
            remixer: None,
            composer: None,
            original_artist: None,
            my_tags: Vec::new(),
        }
    }
}

/// 追加日の文字列を YYYY-MM-DD にそろえる。前後の空白は除く。形が違う、実在しない日付は None。
pub fn clean_date(text: &str) -> Option<String> {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() != 10 || !text.is_ascii() || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .map(|_| text.to_string())
}

/// 履歴プレイリスト（djmdSongHistory.HistoryID）ごとのまとまり。
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// None は HistoryID のない行のまとまり
    pub history_id: Option<String>,
    /// djmdHistory の Name を親から辿って "/" でつないだもの。分からなければ None
    pub name: Option<String>,
    pub track_count: usize,
    pub first_utc: DateTime<Utc>,
    pub last_utc: DateTime<Utc>,
}

/// 補正に使う再生時間設定。出力に必ず記録する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayedTime {
    pub seconds: i64,
    pub source: PlayedTimeSource,
}

impl PlayedTime {
    pub fn warning(self) -> Option<String> {
        matches!(
            self.source,
            PlayedTimeSource::VirtualDjDefault | PlayedTimeSource::TraktorDefault
        )
        .then(|| {
            format!(
                "設定を読めないため、初期値の {} 秒で開始時刻を求めました。",
                self.seconds
            )
        })
    }
}

/// 空文字は「ない」とみなす（Python の真偽値と同じ）
fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|text| !text.is_empty())
}

/// 表示と出力に使う曲名。読めない Spotify の曲は ID を出す。
pub fn display_title(track: &PlayedTrack) -> String {
    if let Some(title) = non_empty(&track.title) {
        return title.to_string();
    }
    if let Some(id) = non_empty(&track.spotify_track_id) {
        return format!("(Spotify) {id}");
    }
    "(不明な曲)".to_string()
}

/// 「アーティスト - 曲名」。アーティストがなければ曲名だけ。
pub fn display_line(track: &PlayedTrack) -> String {
    let title = display_title(track);
    match non_empty(&track.artist) {
        Some(artist) => format!("{artist} - {title}"),
        None => title,
    }
}

/// djmdContent.Rating を 0〜5 に直す。
///
/// 0〜5 は四捨五入（0.5 は切り上げ）。5 より大きく 255 以下は 51 刻みとみなして 5 段階にする
/// （値の範囲は未検証。docs/rekordbox-history.md の仮説 6）。それ以外は None。
/// 数値でない値と bool は、呼ぶ側が None にする。ここは数値だけを受ける。
pub fn normalize_rating(value: f64) -> Option<i64> {
    if !value.is_finite() {
        return None;
    }
    if (0.0..=5.0).contains(&value) {
        return Some((value + 0.5).floor() as i64);
    }
    if value > 5.0 && value <= 255.0 {
        // Python の round は偶数への丸め
        let rounded = (value / 51.0).round_ties_even() as i64;
        return Some(rounded.clamp(0, 5));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::clean_date;

    #[test]
    fn clean_date_accepts_only_real_dates() {
        assert_eq!(clean_date("2025-12-17").as_deref(), Some("2025-12-17"));
        assert_eq!(clean_date(" 2024-02-29\n").as_deref(), Some("2024-02-29"));
        for bad in [
            "",
            "2025-02-29",
            "2025-13-01",
            "2025-1-1",
            "2025/12/17",
            "20251217",
            "2025-12-17 01:00",
            "２０２５-12-17",
        ] {
            assert_eq!(clean_date(bad), None, "{bad}");
        }
    }

    use super::*;

    fn track() -> PlayedTrack {
        let created = DateTime::from_timestamp(1_793_000_000, 0).unwrap();
        PlayedTrack::minimal("sh1", created)
    }

    #[test]
    fn played_time_source_names() {
        assert_eq!(PlayedTimeSource::SettingsFile.as_str(), "settings_file");
        assert_eq!(PlayedTimeSource::Manual.as_str(), "manual");
        assert_eq!(PlayedTimeSource::Fallback.as_str(), "fallback");
        assert_eq!(PlayedTimeSource::SeratoLoad.as_str(), "serato_load");
    }

    #[test]
    fn minimal_track_is_empty() {
        let t = track();
        assert_eq!(t.song_history_id, "sh1");
        assert!(t.title.is_none() && t.rating.is_none() && t.bpm.is_none());
        assert!(t.encrypted_fields.is_empty() && t.my_tags.is_empty());
    }

    #[test]
    fn display_title_and_line() {
        let mut t = track();
        assert_eq!(display_title(&t), "(不明な曲)");
        assert_eq!(display_line(&t), "(不明な曲)");
        t.spotify_track_id = Some("abc".to_string());
        assert_eq!(display_title(&t), "(Spotify) abc");
        t.title = Some(String::new());
        assert_eq!(display_title(&t), "(Spotify) abc");
        t.title = Some("Song".to_string());
        assert_eq!(display_title(&t), "Song");
        t.artist = Some(String::new());
        assert_eq!(display_line(&t), "Song");
        t.artist = Some("Artist".to_string());
        assert_eq!(display_line(&t), "Artist - Song");
    }

    #[test]
    fn normalize_rating_matches_python() {
        let cases: &[(f64, Option<i64>)] = &[
            (0.0, Some(0)),
            (0.4, Some(0)),
            (0.5, Some(1)),
            (1.5, Some(2)),
            (2.49, Some(2)),
            (4.5, Some(5)),
            (5.0, Some(5)),
            (51.0, Some(1)),
            (102.0, Some(2)),
            (153.0, Some(3)),
            (204.0, Some(4)),
            (255.0, Some(5)),
            (6.0, Some(0)),
            (25.0, Some(0)),
            (76.0, Some(1)),
            (26.0, Some(1)),
            (77.0, Some(2)),
            (200.5, Some(4)),
            // 25.5 / 51 = 0.5 ちょうど。偶数への丸めで 0（Python の round(0.5) == 0）
            (25.5, Some(0)),
            // 76.5 / 51 = 1.5 ちょうど。偶数への丸めで 2
            (76.5, Some(2)),
            // 127.5 / 51 = 2.5 ちょうど。偶数への丸めで 2
            (127.5, Some(2)),
            (178.5, Some(4)),
            (-1.0, None),
            (-0.1, None),
            (256.0, None),
            (1000.0, None),
            (f64::NAN, None),
            (f64::INFINITY, None),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize_rating(*raw), *expected, "{raw}");
        }
    }
}
