//! テンプレートの見本に出す架空の曲。履歴が無くても、テンプレートの見た目を確かめられるようにする。
//!
//! 崩れやすいもの（長い曲名、空のアーティスト・キー・アートワーク）も混ぜる。

use chrono::{DateTime, TimeDelta, Utc};

use crate::model::PlayedTrack;

/// 見本のタイトルと DJ 名（設定に DJ 名があれば、そちらを使う）
pub(super) const SAMPLE_TITLE: &str = "Sample Night";
pub(super) const SAMPLE_DJ: &str = "DJ SAMPLE";

/// 1 曲目の時刻（UTC。日本時間の 2026-11-21 22:00）
const START: &str = "2026-11-21T13:00:00Z";

struct Song {
    title: &'static str,
    artist: &'static str,
    album: &'static str,
    genre: &'static str,
    label: &'static str,
    key: &'static str,
    bpm: f64,
    /// 次の曲までの秒数
    seconds: i64,
    /// ジャケットの色（上、下）。空ならジャケットなし
    art: (&'static str, &'static str),
}

const fn song(
    names: [&'static str; 5],
    key: &'static str,
    bpm: f64,
    seconds: i64,
    art: (&'static str, &'static str),
) -> Song {
    let [title, artist, album, genre, label] = names;
    Song {
        title,
        artist,
        album,
        genre,
        label,
        key,
        bpm,
        seconds,
        art,
    }
}

#[rustfmt::skip]
const SONGS: &[Song] = &[
    song(["Opening Lights", "Sample Artist", "First Steps", "House", "Demo Records"], "8A", 122.0, 262, ("#f2a65a", "#772f1a")),
    song(["夜明けのプラットフォーム", "みほんトリオ", "始発", "House", "見本レーベル"], "9A", 122.0, 305, ("#355c7d", "#c06c84")),
    song(["Paper Moon", "The Placeholders", "Cut & Fold", "Deep House", "Demo Records"], "9A", 123.0, 288, ("#e8d5b7", "#0e2431")),
    song(["Neon Rain (Extended Mix)", "Example Unit feat. Someone", "Neon Rain EP", "House", "Mock Up"], "10A", 124.0, 341, ("#7f00ff", "#e100ff")),
    song(["Untitled 04", "", "", "", ""], "", 124.0, 216, ("", "")),
    song(["とても長い曲名が入ったときに、どこで省かれるか、折り返すかを確かめるための曲 (Original Extended Club Mix)", "長い名前のアーティスト with Friends & The Sample Orchestra", "長い名前のアルバム デラックス エディション", "Progressive House", "見本レーベル"], "10B", 125.0, 372, ("#134e5e", "#71b280")),
    song(["Glass Elevator", "Sample Artist", "First Steps", "Tech House", "Demo Records"], "11B", 126.0, 254, ("#c9d6ff", "#5a6b9a")),
    song(["Sunday Drive", "Dummy Data", "Weekend", "Nu Disco", "Mock Up"], "11A", 126.0, 298, ("#fdc830", "#f37335")),
    song(["あまい重力", "みほんトリオ", "始発", "Nu Disco", "見本レーベル"], "12A", 127.0, 267, ("#ff9a9e", "#fecfef")),
    song(["Static Bloom", "Example Unit", "Neon Rain EP", "Techno", "Mock Up"], "1A", 128.5, 319, ("#232526", "#6d7478")),
    song(["Last Train Home", "The Placeholders", "Cut & Fold", "Techno", "Demo Records"], "2A", 128.0, 333, ("#141e30", "#4c74a8")),
    song(["See You Again Soon", "Sample Artist & Dummy Data", "Weekend", "House", "Demo Records"], "2B", 124.0, 300, ("#f8b195", "#6c5b7b")),
];

fn text(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

/// 見本の曲（再生した順）
pub(super) fn sample_tracks() -> Vec<PlayedTrack> {
    // 固定の文字列なので、読めないことはない
    let mut at: DateTime<Utc> = START.parse().expect("見本の時刻");
    SONGS
        .iter()
        .enumerate()
        .map(|(index, song)| {
            let mut track = PlayedTrack::minimal(&format!("sample-{index}"), at);
            at += TimeDelta::seconds(song.seconds);
            let number = i64::try_from(index).unwrap_or(0);
            track.title = text(song.title);
            track.artist = text(song.artist);
            track.album = text(song.album);
            track.genre = text(song.genre);
            track.label = text(song.label);
            track.key = text(song.key);
            track.bpm = Some(song.bpm);
            track.length_seconds = Some(song.seconds as f64 + 45.0);
            if !song.artist.is_empty() {
                track.rating = Some(3 + number % 3);
                track.release_year = Some(2018 + number % 9);
                track.play_count = Some(4 + number);
                track.comment = Some("コメントの見本".to_string());
                track.my_tags = vec!["夜".to_string(), "定番".to_string()];
                track.remixer = Some("Remixer".to_string());
                track.composer = Some("Composer".to_string());
                track.original_artist = Some("Original Artist".to_string());
            }
            if !song.art.0.is_empty() {
                track.image_path = Some(track.song_history_id.clone());
            }
            track
        })
        .collect()
}

/// 見本のジャケット。2 色のグラデーションと円の SVG を data URI にする
pub(super) fn sample_artwork(path: Option<&str>) -> Option<String> {
    let index: usize = path?.strip_prefix("sample-")?.parse().ok()?;
    let (top, bottom) = SONGS.get(index)?.art;
    if top.is_empty() {
        return None;
    }
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 200' width='200' height='200'>\
         <defs><linearGradient id='g' x2='0' y2='1'><stop stop-color='{top}'/>\
         <stop offset='1' stop-color='{bottom}'/></linearGradient></defs>\
         <rect width='200' height='200' fill='url(#g)'/>\
         <circle cx='{}' cy='{}' r='52' fill='{top}' opacity='.7'/></svg>",
        60 + (index * 37) % 90,
        70 + (index * 53) % 80,
    );
    let mut uri = "data:image/svg+xml,".to_string();
    for c in svg.chars() {
        match c {
            '<' => uri.push_str("%3C"),
            '>' => uri.push_str("%3E"),
            '#' => uri.push_str("%23"),
            '\'' => uri.push_str("%27"),
            ' ' => uri.push_str("%20"),
            c => uri.push(c),
        }
    }
    Some(uri)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_cover_the_cases_that_break_layouts() {
        let tracks = sample_tracks();
        assert_eq!(tracks.len(), SONGS.len());
        assert!(tracks
            .windows(2)
            .all(|pair| pair[0].created_at_utc < pair[1].created_at_utc));
        assert!(tracks.iter().any(|t| t.artist.is_none() && t.key.is_none()));
        assert!(tracks.iter().any(|t| t
            .title
            .as_ref()
            .is_some_and(|title| title.chars().count() > 50)));
        let art = |t: &PlayedTrack| sample_artwork(t.image_path.as_deref());
        assert!(tracks.iter().any(|t| art(t).is_none()));
        assert!(tracks
            .iter()
            .filter_map(art)
            .all(|uri| uri.starts_with("data:image/svg+xml,%3Csvg") && !uri.contains('#')));
        assert_eq!(sample_artwork(None), None);
        assert_eq!(sample_artwork(Some("sample-999")), None);
    }
}
