//! Rewind で選んだ履歴だけを一緒に扱う。元の行、一覧・書き出しに使う ID は変えない。
use std::collections::HashMap;

use chrono::{DateTime, Utc};

use super::input::session_key;
use crate::model::PlayedTrack;
use crate::rewind::Play;
use crate::settings::HistorySource;
use crate::timing::{start_time, to_local};

/// 別のソフトの同じ ID は別セット。履歴 ID のない行はソフトごと・開始日ごとに区切る。
fn history(source: &str, id: Option<&str>, start: DateTime<Utc>, zone: &str) -> String {
    match id.filter(|id| !id.is_empty()) {
        Some(id) => format!("{source}:h:{id}"),
        None => format!("{source}:orphan:{}", to_local(start, zone).date_naive()),
    }
}

/// カレンダーに残った履歴から、元のソフトと一覧のキーに戻す。
pub(super) fn target(history: &str) -> Option<(HistorySource, String)> {
    let (source, rest) = history.split_once(':')?;
    let (kind, id) = rest.split_once(':')?;
    let key = match kind {
        "h" => session_key(Some(id)),
        "orphan" => session_key(None),
        _ => return None,
    };
    Some((HistorySource::parse(source)?, key))
}

pub(super) fn prepare(
    source: HistorySource,
    seconds: i64,
    zone: &str,
    tracks: &mut [PlayedTrack],
    plays: &mut [Play],
) {
    let name = source.as_str();
    for track in tracks {
        track.created_at_utc = start_time(track.created_at_utc, seconds);
        track.history_id = Some(history(
            name,
            track.history_id.as_deref(),
            track.created_at_utc,
            zone,
        ));
        if let Some(id) = track.content_id.as_mut().filter(|id| !id.is_empty()) {
            *id = format!("{name}:{id}");
        }
    }
    // 活動歴では最後の記録時刻も必要。元の時刻を保ち、回を区切るときに補正する。
    for play in plays {
        let start = start_time(play.created_at_utc, seconds);
        play.history_id = Some(history(name, play.history_id.as_deref(), start, zone));
    }
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// 同じ曲名・アーティストの組をほかのソフトの曲と結ぶ。括弧内のミックス名や記号は残す。
/// 1 つのソフトで複数の ID が当てはまるときは、そのソフトの曲を結ばない。
pub(super) fn match_tracks(tracks: &mut [PlayedTrack]) {
    // 期間中に同じ ID の表記が変わった場合も、別の曲まで連鎖してまとめない。
    let mut by_id = HashMap::new();
    // 同じ表記ゆれでアーティストの順位や画像の人数も分かれないよう、最後の表記を使う。
    let mut artists = HashMap::new();
    for track in tracks.iter_mut().rev() {
        let Some(artist) = track.artist.as_mut().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let artist_key = normalized(artist);
        let display = artists
            .entry(artist_key.clone())
            .or_insert_with(|| artist.trim().to_owned());
        if artist != display {
            artist.clone_from(display);
        }
        let (Some(id), Some(title)) = (
            track.content_id.as_deref().filter(|id| !id.is_empty()),
            track.title.as_deref().filter(|s| !s.trim().is_empty()),
        ) else {
            continue;
        };
        let pair = (normalized(title), artist_key);
        by_id
            .entry(id)
            .and_modify(|value: &mut Option<_>| {
                if value.as_ref() != Some(&pair) {
                    *value = None;
                }
            })
            .or_insert(Some(pair));
    }
    let mut groups = HashMap::new();
    for (id, pair) in by_id {
        let (Some(pair), Some((source, _))) = (pair, id.split_once(':')) else {
            continue;
        };
        groups
            .entry(pair)
            .or_insert_with(HashMap::new)
            .entry(source)
            .and_modify(|candidate| *candidate = None)
            .or_insert(Some(id));
    }
    let mut replace = HashMap::new();
    for group in groups.values() {
        let mut ids = group.values().flatten().copied().collect::<Vec<_>>();
        if ids.len() < 2 {
            continue;
        }
        ids.sort_unstable();
        for id in &ids[1..] {
            replace.insert((*id).to_owned(), ids[0].to_owned());
        }
    }
    for track in tracks {
        if let Some(id) = track.content_id.as_mut() {
            if let Some(common) = replace.get(id) {
                id.clone_from(common);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ranking::{period_range, rank, RankPeriod};
    use chrono::TimeZone;

    fn track(id: &str, name: &str, artist: &str) -> PlayedTrack {
        let mut t =
            PlayedTrack::minimal("row", Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 15).unwrap());
        t.history_id = Some("set:1".to_owned());
        t.content_id = Some(id.to_owned());
        t.title = Some(name.to_owned());
        t.artist = Some(artist.to_owned());
        t
    }

    #[test]
    fn names_match_across_software_only_when_unambiguous() {
        let mut tracks = vec![
            track("rekordbox:1", "A Song", "A Band"),
            track("serato:1", "  a  song ", "a　band"),
            track("traktor:2", "A Song (Club Mix)", "A Band"),
            track("virtualdj:7", "A Song", "B Band"),
            track("virtualdj:8", "A Song", ""),
            track("traktor:3", "A Song", ""),
            track("traktor:4", "", "A Band"),
            track("serato:2", "", "A Band"),
            track("rekordbox:2", "Two", "A Band"),
            track("rekordbox:3", "Two", "A Band"),
            track("traktor:5", "Two", "A Band"),
            track("virtualdj:9", "Two", "A Band"),
            track("serato:3", "Two", "A Band"),
            track("serato:3", "A Song", "A Band"),
        ];
        match_tracks(&mut tracks);
        let ids: Vec<&str> = tracks
            .iter()
            .map(|t| t.content_id.as_deref().unwrap())
            .collect();
        assert_eq!(ids[0], ids[1]);
        assert_eq!(tracks[0].artist, tracks[1].artist);
        assert_eq!(ids[10], ids[11]);
        assert_eq!(ids[12], ids[13]);
        let unique: std::collections::HashSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), 11);
    }

    #[test]
    fn local_ids_and_orphans_cannot_collide_between_sources() {
        let mut tracks = Vec::new();
        for source in [HistorySource::Rekordbox, HistorySource::Serato] {
            let mut rows = vec![track("id", "Sampler", "DJ"); 4];
            rows[1].history_id = None;
            rows[2].history_id = None;
            rows[3].history_id = None;
            rows[3].created_at_utc += chrono::TimeDelta::days(1);
            let mut plays: Vec<Play> = rows.iter().map(Play::from).collect();
            prepare(source, 10, "UTC", &mut rows, &mut plays);
            assert_eq!(
                target(plays[0].history_id.as_deref().unwrap()),
                Some((source, "h:set:1".into()))
            );
            assert_eq!(
                target(plays[1].history_id.as_deref().unwrap()),
                Some((source, "orphan".into()))
            );
            assert_eq!(plays[1].history_id, rows[1].history_id);
            assert_eq!(
                rows[1].created_at_utc.timestamp(),
                plays[1].created_at_utc.timestamp() - 10
            );
            tracks.extend(rows);
        }
        match_tracks(&mut tracks);
        let range = period_range(&RankPeriod::Year(2026), tracks[0].created_at_utc, "UTC").unwrap();
        let summary = rank(&tracks, range, 0, "UTC");
        assert_eq!(summary.entries.len(), 1);
        assert_eq!(summary.set_count, 6);
        assert_eq!(summary.entries[0].sets, 6);
        assert_eq!(summary.entries[0].plays, 8);
    }
}
