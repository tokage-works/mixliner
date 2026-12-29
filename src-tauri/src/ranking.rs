//! よく掛けた曲のランキング。期間内の再生履歴を曲ごとに数える（純粋関数）。

use std::collections::{HashMap, HashSet};

use chrono::offset::LocalResult;
use chrono::{DateTime, Datelike, Months, NaiveDate, Offset, TimeDelta, TimeZone, Utc};

use crate::model::{display_line, display_title, PlayedTrack};
use crate::rewind::Play;
use crate::timing::{resolve_zone, start_time, to_local};

/// 数える期間
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankPeriod {
    /// 表示の時刻帯での 1 年（1/1〜12/31）
    Year(i32),
    /// 今日から 12 か月前の同じ日〜今
    Recent,
}

/// 期間。`from..to` は「開始時刻（記録時刻 − 再生時間設定）」で比べる UTC の範囲（`to` は含まない）。
/// `first_day..=last_day` は表示の時刻帯での日付（期間の表示に使う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodRange {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub first_day: NaiveDate,
    pub last_day: NaiveDate,
}

/// 表示の時刻帯のその日の 0 時を UTC にする。
/// 夏時間の扱いは app/input.rs の `parse_local_input` と同じ（重なりは早い方、欠けは進む前のずれ）。
fn local_midnight(day: NaiveDate, zone_name: &str) -> Option<DateTime<Utc>> {
    let naive = day.and_hms_opt(0, 0, 0)?;
    let zone = resolve_zone(zone_name);
    match zone.from_local_datetime(&naive) {
        LocalResult::Single(local) => Some(local.with_timezone(&Utc)),
        LocalResult::Ambiguous(earliest, _) => Some(earliest.with_timezone(&Utc)),
        LocalResult::None => {
            let before = naive.checked_sub_signed(TimeDelta::try_hours(3)?)?;
            let offset = i64::from(
                zone.from_local_datetime(&before)
                    .earliest()?
                    .offset()
                    .fix()
                    .local_minus_utc(),
            );
            let utc = naive.checked_sub_signed(TimeDelta::try_seconds(offset)?)?;
            Some(DateTime::from_naive_utc_and_offset(utc, Utc))
        }
    }
}

/// 期間を表示の時刻帯で決める。年が範囲外なら None。
pub fn period_range(period: &RankPeriod, now: DateTime<Utc>, zone: &str) -> Option<PeriodRange> {
    match period {
        RankPeriod::Year(year) => {
            let first_day = NaiveDate::from_ymd_opt(*year, 1, 1)?;
            let last_day = NaiveDate::from_ymd_opt(*year, 12, 31)?;
            let next = NaiveDate::from_ymd_opt(year.checked_add(1)?, 1, 1)?;
            Some(PeriodRange {
                from: local_midnight(first_day, zone)?,
                to: local_midnight(next, zone)?,
                first_day,
                last_day,
            })
        }
        RankPeriod::Recent => {
            let last_day = to_local(now, zone).date_naive();
            let first_day = last_day.checked_sub_months(Months::new(12))?;
            Some(PeriodRange {
                from: local_midnight(first_day, zone)?,
                to: now,
                first_day,
                last_day,
            })
        }
    }
}

/// 年末年始（表示の時刻帯の 12/1〜1/31）に振り返る年。12 月はその年、1 月は前の年。ほかの月は None。
/// Rewind で最初に出す期間と、メインの画面の「Rewind 2026」の年に使う。
pub fn season_year(now: DateTime<Utc>, zone: &str) -> Option<i32> {
    let today = to_local(now, zone);
    match today.month() {
        12 => Some(today.year()),
        1 => today.year().checked_sub(1),
        _ => None,
    }
}

/// 1 つ前の期間（前の年、またはその前の 12 か月）
pub fn previous_range(range: &PeriodRange, period: &RankPeriod, zone: &str) -> Option<PeriodRange> {
    let first_day = match period {
        RankPeriod::Year(year) => NaiveDate::from_ymd_opt(year.checked_sub(1)?, 1, 1)?,
        RankPeriod::Recent => range.first_day.checked_sub_months(Months::new(12))?,
    };
    Some(PeriodRange {
        from: local_midnight(first_day, zone)?,
        to: range.from,
        first_day,
        last_day: range.first_day.pred_opt()?,
    })
}

/// 1 つのセットとみなすまとまり。HistoryID が無い記録は、表示の時刻帯での開始日ごとに 1 つ
pub(crate) fn set_key(track: &PlayedTrack, played_seconds: i64, zone: &str) -> String {
    match track.history_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => format!("history:{id}"),
        None => {
            let start = start_time(track.created_at_utc, played_seconds);
            format!("date:{}", to_local(start, zone).format("%Y-%m-%d"))
        }
    }
}

/// ランキングの 1 行
#[derive(Debug, Clone, PartialEq)]
pub struct RankEntry {
    /// 1 から。同じセット数は同じ順位（1, 1, 3 の数え方）
    pub rank: usize,
    /// 期間内で最後に掛けたときの曲（表示の値はこれを使う）
    pub track: PlayedTrack,
    /// 掛けたセットの数
    pub sets: usize,
    /// 期間内の記録の行数
    pub plays: usize,
    /// 期間内で最初に掛けた開始時刻
    pub first_start: DateTime<Utc>,
    pub last_start: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ranking {
    pub range: PeriodRange,
    pub entries: Vec<RankEntry>,
    /// 期間内の記録全体のセットの数
    pub set_count: usize,
    /// 期間内の記録全体の行数
    pub play_count: usize,
}

struct Acc<'a> {
    track: &'a PlayedTrack,
    sets: HashSet<String>,
    plays: usize,
    first_start: DateTime<Utc>,
    last_start: DateTime<Utc>,
}

/// 期間内の再生を曲（content_id）ごとに数える。呼ぶ側が広めに読んでも、ここで期間に絞る。
pub fn rank(
    tracks: &[PlayedTrack],
    range: PeriodRange,
    played_seconds: i64,
    zone: &str,
) -> Ranking {
    let mut all_sets: HashSet<String> = HashSet::new();
    let mut play_count = 0;
    let mut by_content: HashMap<&str, Acc> = HashMap::new();
    for track in tracks {
        let start = start_time(track.created_at_utc, played_seconds);
        if start < range.from || start >= range.to {
            continue;
        }
        play_count += 1;
        let set_key = set_key(track, played_seconds, zone);
        all_sets.insert(set_key.clone());
        let Some(content_id) = track.content_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let acc = by_content.entry(content_id).or_insert_with(|| Acc {
            track,
            sets: HashSet::new(),
            plays: 0,
            first_start: start,
            last_start: start,
        });
        acc.sets.insert(set_key);
        acc.plays += 1;
        acc.first_start = acc.first_start.min(start);
        // 同時刻なら後から出てきた記録を使う
        if start >= acc.last_start {
            acc.last_start = start;
            acc.track = track;
        }
    }

    let mut accs: Vec<(&str, Acc)> = by_content.into_iter().collect();
    accs.sort_by(|(id_a, a), (id_b, b)| {
        b.sets
            .len()
            .cmp(&a.sets.len())
            .then(b.plays.cmp(&a.plays))
            .then(b.last_start.cmp(&a.last_start))
            .then_with(|| display_title(a.track).cmp(&display_title(b.track)))
            .then(id_a.cmp(id_b))
    });

    let mut entries: Vec<RankEntry> = Vec::with_capacity(accs.len());
    for (index, (_, acc)) in accs.into_iter().enumerate() {
        let sets = acc.sets.len();
        let rank = match entries.last() {
            Some(prev) if prev.sets == sets => prev.rank,
            _ => index + 1,
        };
        entries.push(RankEntry {
            rank,
            track: acc.track.clone(),
            sets,
            plays: acc.plays,
            first_start: acc.first_start,
            last_start: acc.last_start,
        });
    }
    Ranking {
        range,
        entries,
        set_count: all_sets.len(),
        play_count,
    }
}

/// 履歴がある年（表示の時刻帯）。新しい順。
pub fn years(plays: &[Play], played_seconds: i64, zone: &str) -> Vec<i32> {
    let zone = resolve_zone(zone);
    let mut found: Vec<i32> = plays
        .iter()
        .map(|play| {
            start_time(play.created_at_utc, played_seconds)
                .with_timezone(&zone)
                .year()
        })
        .collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found.dedup();
    found
}

/// 見出し（「2025 年によく掛けた曲」）
pub fn heading(_range: &PeriodRange, period: &RankPeriod) -> String {
    match period {
        RankPeriod::Year(year) => format!("{year} 年によく掛けた曲"),
        RankPeriod::Recent => "直近 1 年によく掛けた曲".to_string(),
    }
}

/// 期間の日付（`2025/01/01〜2025/12/31`）
pub fn period_label(range: &PeriodRange) -> String {
    format!(
        "{}〜{}",
        range.first_day.format("%Y/%m/%d"),
        range.last_day.format("%Y/%m/%d")
    )
}

/// 上位 `count` 件をコピー用の文字にする。
pub fn ranking_text(ranking: &Ranking, period: &RankPeriod, count: usize) -> String {
    let head = heading(&ranking.range, period);
    let mut text = String::new();
    if ranking.entries.is_empty() {
        text.push_str(&head);
        text.push('\n');
        text.push_str("掛けた曲はありません\n");
        return text;
    }
    let shown = count.min(ranking.entries.len());
    text.push_str(&format!("{head} Top {shown}\n"));
    if matches!(period, RankPeriod::Recent) {
        text.push_str(&format!("（{}）\n", period_label(&ranking.range)));
    }
    for entry in ranking.entries.iter().take(shown) {
        text.push_str(&format!(
            "{}. {}（{} セット）",
            entry.rank,
            display_line(&entry.track),
            entry.sets
        ));
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    fn play(
        id: &str,
        history: Option<&str>,
        content: Option<&str>,
        at: DateTime<Utc>,
    ) -> PlayedTrack {
        let mut t = PlayedTrack::minimal(id, at);
        t.history_id = history.map(str::to_string);
        t.content_id = content.map(str::to_string);
        t.title = content.map(|c| format!("曲{c}"));
        t
    }

    fn year_range(year: i32, zone: &str) -> PeriodRange {
        period_range(&RankPeriod::Year(year), utc(2026, 12, 20, 0, 0, 0), zone).unwrap()
    }

    #[test]
    fn year_range_follows_the_zone() {
        let tokyo = year_range(2025, "Asia/Tokyo");
        assert_eq!(tokyo.from, utc(2024, 12, 31, 15, 0, 0));
        assert_eq!(tokyo.to, utc(2025, 12, 31, 15, 0, 0));
        let utc_range = year_range(2025, "UTC");
        assert_eq!(utc_range.from, utc(2025, 1, 1, 0, 0, 0));
        assert_eq!(utc_range.to, utc(2026, 1, 1, 0, 0, 0));
        assert_eq!(utc_range.first_day.to_string(), "2025-01-01");
        assert_eq!(utc_range.last_day.to_string(), "2025-12-31");
        assert_eq!(period_label(&utc_range), "2025/01/01〜2025/12/31");
    }

    #[test]
    fn recent_range_goes_back_twelve_months() {
        let now = utc(2026, 12, 20, 3, 0, 0);
        let r = period_range(&RankPeriod::Recent, now, "Asia/Tokyo").unwrap();
        assert_eq!(r.first_day.to_string(), "2025-12-20");
        assert_eq!(r.last_day.to_string(), "2026-12-20");
        assert_eq!(r.from, utc(2025, 12, 19, 15, 0, 0));
        assert_eq!(r.to, now);
        // 2/29 の 12 か月前は 2/28
        let leap = period_range(&RankPeriod::Recent, utc(2028, 2, 29, 12, 0, 0), "UTC").unwrap();
        assert_eq!(leap.first_day.to_string(), "2027-02-28");
        // 時刻帯の日付で決める（UTC では 12/19 の 20:00 は東京で 12/20）
        let local = period_range(
            &RankPeriod::Recent,
            utc(2026, 12, 19, 20, 0, 0),
            "Asia/Tokyo",
        )
        .unwrap();
        assert_eq!(local.last_day.to_string(), "2026-12-20");
    }

    #[test]
    fn season_year_covers_december_and_january() {
        for (at, zone, expected) in [
            (utc(2026, 11, 30, 23, 59, 59), "UTC", None),
            (utc(2026, 12, 1, 0, 0, 0), "UTC", Some(2026)),
            (utc(2026, 12, 31, 23, 59, 59), "UTC", Some(2026)),
            (utc(2027, 1, 1, 0, 0, 0), "UTC", Some(2026)),
            (utc(2027, 1, 31, 23, 59, 59), "UTC", Some(2026)),
            (utc(2027, 2, 1, 0, 0, 0), "UTC", None),
            // 表示の時刻帯の日付で決める（東京は 9 時間早い）
            (utc(2026, 11, 30, 14, 59, 59), "Asia/Tokyo", None),
            (utc(2026, 11, 30, 15, 0, 0), "Asia/Tokyo", Some(2026)),
            (utc(2027, 1, 31, 14, 59, 59), "Asia/Tokyo", Some(2026)),
            (utc(2027, 1, 31, 15, 0, 0), "Asia/Tokyo", None),
        ] {
            assert_eq!(season_year(at, zone), expected, "{at} {zone}");
        }
    }

    #[test]
    fn same_set_counts_once_and_ties_share_rank() {
        let t = utc(2025, 5, 1, 12, 0, 0);
        let min = |m: i64| t + TimeDelta::try_minutes(m).unwrap();
        let tracks = vec![
            // A：2 セット（1 つのセットに 2 回）、B：2 セット、C：1 セット
            play("1", Some("h1"), Some("A"), min(0)),
            play("2", Some("h1"), Some("A"), min(10)),
            play("3", Some("h2"), Some("A"), min(1440)),
            play("4", Some("h1"), Some("B"), min(20)),
            play("5", Some("h2"), Some("B"), min(1450)),
            play("6", Some("h2"), Some("C"), min(1460)),
        ];
        let r = rank(&tracks, year_range(2025, "UTC"), 0, "UTC");
        assert_eq!(r.set_count, 2);
        assert_eq!(r.play_count, 6);
        let got: Vec<(usize, &str, usize, usize)> = r
            .entries
            .iter()
            .map(|e| {
                (
                    e.rank,
                    e.track.content_id.as_deref().unwrap(),
                    e.sets,
                    e.plays,
                )
            })
            .collect();
        // sets が同じ A と B は plays の多い A が先で、順位は同じ
        assert_eq!(got, vec![(1, "A", 2, 3), (1, "B", 2, 2), (3, "C", 1, 1)]);
    }

    #[test]
    fn ties_are_ordered_by_plays_last_start_title_and_id() {
        let t = utc(2025, 5, 1, 12, 0, 0);
        let min = |m: i64| t + TimeDelta::try_minutes(m).unwrap();
        let mut tracks = vec![
            // 1 セット 1 回ずつ。last_start の新しい順（Z が最新）
            play("1", Some("h1"), Some("X"), min(0)),
            play("2", Some("h1"), Some("Y"), min(5)),
            play("3", Some("h1"), Some("Z"), min(10)),
        ];
        // 同時刻は曲名の順、さらに ID の順
        tracks.push(play("4", Some("h1"), Some("P2"), min(20)));
        tracks.push(play("5", Some("h1"), Some("P1"), min(20)));
        let mut same_title = play("6", Some("h1"), Some("P0"), min(20));
        same_title.title = Some("曲P1".to_string());
        tracks.push(same_title);
        let r = rank(&tracks, year_range(2025, "UTC"), 0, "UTC");
        let ids: Vec<&str> = r
            .entries
            .iter()
            .map(|e| e.track.content_id.as_deref().unwrap())
            .collect();
        assert_eq!(ids, vec!["P0", "P1", "P2", "Z", "Y", "X"]);
        assert!(r.entries.iter().all(|e| e.rank == 1));
    }

    #[test]
    fn records_without_content_id_only_count_in_totals() {
        let t = utc(2025, 5, 1, 12, 0, 0);
        let tracks = vec![
            play("1", Some("h1"), None, t),
            play("2", Some("h2"), Some(""), t),
            play("3", Some("h2"), Some("A"), t),
        ];
        let r = rank(&tracks, year_range(2025, "UTC"), 0, "UTC");
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0].sets, 1);
        assert_eq!(r.set_count, 2);
        assert_eq!(r.play_count, 3);
    }

    #[test]
    fn records_without_history_id_form_one_set_per_day() {
        let tracks = vec![
            // 東京では 5/2 の 08:00 と 23:00、5/3 の 00:30
            play("1", None, Some("A"), utc(2025, 5, 1, 23, 0, 0)),
            play("2", None, Some("A"), utc(2025, 5, 2, 14, 0, 0)),
            play("3", Some(""), Some("A"), utc(2025, 5, 2, 15, 30, 0)),
            // history_id が "date:2025-05-02" でも、日付のセットとは混ざらない
            play(
                "4",
                Some("date:2025-05-02"),
                Some("A"),
                utc(2025, 5, 2, 15, 40, 0),
            ),
        ];
        let r = rank(&tracks, year_range(2025, "Asia/Tokyo"), 0, "Asia/Tokyo");
        assert_eq!(r.set_count, 3);
        assert_eq!(r.entries[0].sets, 3);
        assert_eq!(r.entries[0].plays, 4);
    }

    #[test]
    fn start_time_decides_the_year() {
        // 12/31 23:59:50 に記録、再生時間 15 秒なら開始は 12/31 23:59:35（前の年）
        let at = utc(2025, 1, 1, 0, 0, 5);
        let tracks = vec![play("1", Some("h"), Some("A"), at)];
        let prev = rank(&tracks, year_range(2024, "UTC"), 15, "UTC");
        assert_eq!(prev.entries.len(), 1);
        let this = rank(&tracks, year_range(2025, "UTC"), 15, "UTC");
        assert!(this.entries.is_empty());
        assert_eq!(this.play_count, 0);
        // 再生時間 0 なら同じ記録は 2025 年
        assert_eq!(
            rank(&tracks, year_range(2025, "UTC"), 0, "UTC").play_count,
            1
        );
        // 終端は含まない
        let edge = vec![play("2", Some("h"), Some("A"), utc(2026, 1, 1, 0, 0, 0))];
        assert!(rank(&edge, year_range(2025, "UTC"), 0, "UTC")
            .entries
            .is_empty());
    }

    #[test]
    fn track_is_the_latest_play_in_the_period() {
        let mut old = play("1", Some("h1"), Some("A"), utc(2025, 2, 1, 0, 0, 0));
        old.title = Some("旧".into());
        let mut new = play("2", Some("h2"), Some("A"), utc(2025, 3, 1, 0, 0, 0));
        new.title = Some("新".into());
        let r = rank(&[new, old], year_range(2025, "UTC"), 0, "UTC");
        let e = &r.entries[0];
        assert_eq!(e.track.title.as_deref(), Some("新"));
        assert_eq!(e.first_start, utc(2025, 2, 1, 0, 0, 0));
        assert_eq!(e.last_start, utc(2025, 3, 1, 0, 0, 0));
    }

    #[test]
    fn years_are_unique_and_newest_first() {
        let s = |at: DateTime<Utc>| Play {
            created_at_utc: at,
            history_id: None,
            content_id: None,
        };
        let plays = vec![
            s(utc(2024, 5, 1, 0, 0, 0)),
            s(utc(2024, 5, 1, 1, 0, 0)),
            // 東京の 2025/12/31 23:59 と翌日
            s(utc(2025, 12, 31, 14, 59, 0)),
            s(utc(2025, 12, 31, 15, 30, 0)),
        ];
        assert_eq!(years(&plays, 0, "Asia/Tokyo"), vec![2026, 2025, 2024]);
        assert_eq!(years(&plays, 0, "UTC"), vec![2025, 2024]);
        // 再生時間設定のずれで前の年になる
        let edge = vec![s(utc(2026, 1, 1, 0, 0, 5))];
        assert_eq!(years(&edge, 15, "UTC"), vec![2025]);
        assert!(years(&[], 15, "UTC").is_empty());
    }

    #[test]
    fn ranking_text_shapes() {
        let t = utc(2025, 5, 1, 12, 0, 0);
        let mut a = play("1", Some("h1"), Some("A"), t);
        a.artist = Some("DJ".into());
        a.date_added = Some("2025-04-01".into());
        let b = play("2", Some("h1"), Some("B"), t);
        let tracks = vec![a, b];

        let year = RankPeriod::Year(2025);
        let r = rank(&tracks, year_range(2025, "UTC"), 0, "UTC");
        assert_eq!(
            ranking_text(&r, &year, 10),
            "2025 年によく掛けた曲 Top 2\n1. DJ - 曲A（1 セット）\n1. 曲B（1 セット）\n"
        );
        assert_eq!(
            ranking_text(&r, &year, 1),
            "2025 年によく掛けた曲 Top 1\n1. DJ - 曲A（1 セット）\n"
        );

        let recent = RankPeriod::Recent;
        let range = period_range(&recent, utc(2025, 12, 20, 0, 0, 0), "UTC").unwrap();
        let r = rank(&tracks, range, 0, "UTC");
        assert_eq!(
            ranking_text(&r, &recent, 5),
            "直近 1 年によく掛けた曲 Top 2\n（2024/12/20〜2025/12/20）\n1. DJ - 曲A（1 セット）\n1. 曲B（1 セット）\n"
        );

        let empty = rank(&tracks, year_range(2020, "UTC"), 0, "UTC");
        assert_eq!(
            ranking_text(&empty, &year, 10),
            "2025 年によく掛けた曲\n掛けた曲はありません\n"
        );
        assert_eq!(
            ranking_text(&empty, &recent, 10),
            "直近 1 年によく掛けた曲\n掛けた曲はありません\n"
        );
    }
}
