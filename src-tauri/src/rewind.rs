//! Rewind（1 年の DJ のまとめ）。再生の時刻から、DJ した回数、時間、カレンダー、記録、活動歴を数える（純粋関数）。
//!
//! rekordbox の履歴（HistoryID）は、開きっぱなしなら昼と夜が 1 つになり、開き直せば 1 回の DJ が 2 つに分かれる。
//! そのため回数は履歴では数えず、曲の続き方で区切った「まとまり」で数える。
//! 練習と本番は履歴からは区別できない。

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Datelike, Days, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;

use crate::model::PlayedTrack;
use crate::ranking::{previous_range, set_key, PeriodRange, RankPeriod};
use crate::timing::{resolve_zone, start_time};

/// 曲の記録の間がこれ以上空いたら、別のまとまりにする
pub const BREAK_SECONDS: i64 = 30 * 60;
/// これ以上続いたまとまりを、DJ した 1 回と数える
pub const MIN_DJ_SECONDS: i64 = 20 * 60;
/// アーティストの順位に出す数
const TOP_COUNT: usize = 10;

/// 画像のヒートマップの 1 マス
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HeatmapUnit {
    #[default]
    Day,
    Week,
}

impl HeatmapUnit {
    pub const ALL: [Self; 2] = [Self::Day, Self::Week];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.as_str() == text)
    }
}

/// 1 回の再生の記録。全期間を数えるために、時刻と ID だけを持つ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Play {
    pub created_at_utc: DateTime<Utc>,
    pub history_id: Option<String>,
    pub content_id: Option<String>,
}

impl From<&PlayedTrack> for Play {
    fn from(track: &PlayedTrack) -> Self {
        Play {
            created_at_utc: track.created_at_utc,
            history_id: track.history_id.clone(),
            content_id: track.content_id.clone(),
        }
    }
}

/// 間を空けずに続いた再生のまとまり
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    start: DateTime<Utc>,
    /// 始まった日（表示の時刻帯）。日をまたいでも 1 日に入れる
    day: NaiveDate,
    /// 最初の曲の開始から最後の曲の記録まで。最後の曲をいつまで流したかは分からないので入れない
    seconds: i64,
    /// 掛けた曲の数（同じ履歴の中の同じ曲は 1 回）
    songs: usize,
    /// 最初の曲の HistoryID
    history_id: Option<String>,
}

impl Block {
    fn counts(&self) -> bool {
        self.seconds >= MIN_DJ_SECONDS
    }
}

/// カレンダーの 1 日
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub date: NaiveDate,
    /// DJ した回数（短いものは入れない。0 の日もある）
    pub djs: usize,
    /// DJ した時間（短いものは入れない）
    pub seconds: i64,
    pub songs: usize,
    /// 開く履歴。DJ した回があればその最初、無ければその日の最初
    pub history_id: Option<String>,
}

impl Day {
    /// 濃さ（1〜4）。1 は、回数に数えない短いものだけの日
    pub fn level(&self) -> u8 {
        match self.seconds {
            _ if self.djs == 0 => 1,
            ..3600 => 2,
            3600..7200 => 3,
            _ => 4,
        }
    }
}

/// 名前と曲数の順位の 1 行
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameCount {
    /// 1 から。同じ数は同じ順位
    pub rank: usize,
    pub name: String,
    pub songs: usize,
}

/// 期間の中の記録。DJ した回が無ければ、どれも None
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Records {
    /// いちばん長い DJ（秒、始まった日）
    pub longest: Option<(i64, NaiveDate)>,
    /// 曲がいちばん多い日
    pub most_songs: Option<(usize, NaiveDate)>,
    /// いちばん回数の多い月（年、月、回数）
    pub month: Option<(i32, u32, usize)>,
    /// いちばん回数の多い曜日（月曜が 0、回数）
    pub weekday: Option<(u32, usize)>,
    /// 続けて DJ した週（週の数、最初に DJ した日、最後に DJ した日）
    pub streak: Option<(usize, NaiveDate, NaiveDate)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YearCount {
    pub year: i32,
    pub djs: usize,
    pub seconds: i64,
}

/// 全期間の活動。残っている履歴で数える
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Career {
    pub first_day: NaiveDate,
    pub djs: usize,
    pub seconds: i64,
    /// 最初の年から最後の年まで（履歴の無い年も 0 で入れる）。古い順
    pub years: Vec<YearCount>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewind {
    pub djs: usize,
    pub seconds: i64,
    /// DJ した日の数
    pub dj_days: usize,
    /// 期間の中で掛けた曲の数（同じ履歴の中の同じ曲は 1 回）
    pub songs: usize,
    /// 履歴のある日。古い順
    pub days: Vec<Day>,
    pub artists: Vec<NameCount>,
    pub records: Records,
    /// 1 つ前の期間の回数と時間。DJ した回が無ければ None
    pub previous: Option<(usize, i64)>,
    /// 履歴が 1 つも無ければ None
    pub career: Option<Career>,
}

/// 再生を、間の空いた所で区切る
fn blocks<'a>(plays: impl Iterator<Item = (&'a Play, i64)>, zone: Tz) -> Vec<Block> {
    // ソフトをまたぐと補正が違う。開始順で区切り、長さの終点には最後の記録時刻を使う。
    let mut sorted: Vec<_> = plays
        .map(|(play, seconds)| (start_time(play.created_at_utc, seconds), play))
        .collect();
    sorted.sort_by_key(|(start, _)| *start);
    sorted
        .chunk_by(|a, b| (b.0 - a.0).num_seconds() < BREAK_SECONDS)
        .filter_map(|chunk| {
            let (start, first) = *chunk.first()?;
            let end = chunk.iter().map(|(_, play)| play.created_at_utc).max()?;
            let mut seen: HashSet<(&str, &str)> = HashSet::new();
            let songs = chunk
                .iter()
                .filter(|(_, play)| match play.content_id.as_deref() {
                    Some(id) if !id.is_empty() => {
                        seen.insert((play.history_id.as_deref().unwrap_or(""), id))
                    }
                    _ => true,
                })
                .count();
            Some(Block {
                start,
                day: start.with_timezone(&zone).date_naive(),
                seconds: (end - start).num_seconds(),
                songs,
                history_id: first.history_id.clone().filter(|id| !id.is_empty()),
            })
        })
        .collect()
}

fn days(blocks: &[&Block]) -> Vec<Day> {
    let mut by_date: BTreeMap<NaiveDate, Day> = BTreeMap::new();
    for block in blocks {
        let day = by_date.entry(block.day).or_insert_with(|| Day {
            date: block.day,
            djs: 0,
            seconds: 0,
            songs: 0,
            history_id: block.history_id.clone(),
        });
        day.songs += block.songs;
        if block.counts() {
            if day.djs == 0 {
                day.history_id.clone_from(&block.history_id);
            }
            day.djs += 1;
            day.seconds += block.seconds;
        }
    }
    by_date.into_values().collect()
}

/// 月曜からの週の番号。前の週とは 1 違う
fn week_number(day: NaiveDate) -> i32 {
    let monday = day
        .checked_sub_days(Days::new(u64::from(day.weekday().num_days_from_monday())))
        .unwrap_or(day);
    monday.num_days_from_ce().div_euclid(7)
}

fn longest_streak(dj_days: &[NaiveDate]) -> Option<(usize, NaiveDate, NaiveDate)> {
    let mut best: Option<(usize, NaiveDate, NaiveDate)> = None;
    for run in dj_days.chunk_by(|a, b| week_number(*b) - week_number(*a) <= 1) {
        let (first, last) = (*run.first()?, *run.last()?);
        let weeks = usize::try_from(week_number(last) - week_number(first) + 1).unwrap_or(1);
        // 同じ長さなら新しいほう
        if best.is_none_or(|(longest, _, _)| weeks >= longest) {
            best = Some((weeks, first, last));
        }
    }
    best
}

/// 回数がいちばん多いもの。同じ回数なら時間の長いほう
fn busiest<K: Copy + Ord>(counted: &[&Block], key: impl Fn(&Block) -> K) -> Option<(K, usize)> {
    let mut totals: BTreeMap<K, (usize, i64)> = BTreeMap::new();
    for block in counted {
        let total = totals.entry(key(block)).or_default();
        total.0 += 1;
        total.1 += block.seconds;
    }
    totals
        .into_iter()
        .max_by_key(|(_, total)| *total)
        .map(|(key, (djs, _))| (key, djs))
}

fn records(counted: &[&Block], days: &[Day]) -> Records {
    if counted.is_empty() {
        return Records::default();
    }
    let dj_days: Vec<NaiveDate> = days.iter().filter(|d| d.djs > 0).map(|d| d.date).collect();
    Records {
        longest: counted
            .iter()
            .max_by_key(|block| block.seconds)
            .map(|block| (block.seconds, block.day)),
        most_songs: days
            .iter()
            .max_by_key(|day| day.songs)
            .map(|day| (day.songs, day.date)),
        month: busiest(counted, |block| (block.day.year(), block.day.month()))
            .map(|((year, month), djs)| (year, month, djs)),
        weekday: busiest(counted, |block| block.day.weekday().num_days_from_monday()),
        streak: longest_streak(&dj_days),
    }
}

/// 名前ごとの曲数。空の名前は数えない
fn top_names<'a>(names: impl Iterator<Item = Option<&'a str>>) -> Vec<NameCount> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in names
        .flatten()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        *counts.entry(name).or_default() += 1;
    }
    let mut sorted: Vec<(&str, usize)> = counts.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut top: Vec<NameCount> = Vec::new();
    for (index, (name, songs)) in sorted.into_iter().take(TOP_COUNT).enumerate() {
        let rank = match top.last() {
            Some(before) if before.songs == songs => before.rank,
            _ => index + 1,
        };
        top.push(NameCount {
            rank,
            name: name.to_string(),
            songs,
        });
    }
    top
}

fn career(all: &[Block]) -> Option<Career> {
    let (first, last) = (all.first()?, all.last()?);
    let mut years: Vec<YearCount> = (first.day.year()..=last.day.year())
        .map(|year| YearCount {
            year,
            djs: 0,
            seconds: 0,
        })
        .collect();
    let (mut djs, mut seconds) = (0, 0);
    for block in all.iter().filter(|block| block.counts()) {
        djs += 1;
        seconds += block.seconds;
        if let Some(total) = years.iter_mut().find(|t| t.year == block.day.year()) {
            total.djs += 1;
            total.seconds += block.seconds;
        }
    }
    Some(Career {
        first_day: first.day,
        djs,
        seconds,
        years,
    })
}

/// まとめる。plays は全期間の記録、tracks は期間を含む曲（広めに読んでも、ここで期間に絞る）。
/// 回数と日は、まとまりの始まりが期間に入るものを数える（年をまたいだ DJ は始まった年に入る）。
pub fn rewind(
    plays: &[Play],
    tracks: &[PlayedTrack],
    period: &RankPeriod,
    range: PeriodRange,
    played_seconds: i64,
    zone_name: &str,
) -> Rewind {
    rewind_with_delays(
        plays.iter().map(|play| (play, played_seconds)),
        tracks,
        period,
        range,
        played_seconds,
        zone_name,
    )
}

/// 履歴ごとに補正秒数が異なる場合。期間の曲を開始時刻にそろえてあるときは played_seconds を 0 にする。
pub(crate) fn rewind_with_delays<'a>(
    plays: impl Iterator<Item = (&'a Play, i64)>,
    tracks: &[PlayedTrack],
    period: &RankPeriod,
    range: PeriodRange,
    played_seconds: i64,
    zone_name: &str,
) -> Rewind {
    let zone = resolve_zone(zone_name);
    let all = blocks(plays, zone);
    let within = |range: &PeriodRange| -> Vec<&Block> {
        all.iter()
            .filter(|block| range.from <= block.start && block.start < range.to)
            .collect()
    };
    let current = within(&range);
    let counted: Vec<&Block> = current.iter().copied().filter(|b| b.counts()).collect();
    let days = days(&current);

    let mut seen: HashSet<(String, &str)> = HashSet::new();
    let songs: Vec<&PlayedTrack> = tracks
        .iter()
        .filter(|track| {
            let start = start_time(track.created_at_utc, played_seconds);
            range.from <= start && start < range.to
        })
        .filter(|track| match track.content_id.as_deref() {
            Some(id) if !id.is_empty() => {
                seen.insert((set_key(track, played_seconds, zone_name), id))
            }
            _ => true,
        })
        .collect();

    let previous = previous_range(&range, period, zone_name).and_then(|before| {
        let counted: Vec<&Block> = within(&before).into_iter().filter(|b| b.counts()).collect();
        (!counted.is_empty()).then(|| (counted.len(), counted.iter().map(|b| b.seconds).sum()))
    });
    Rewind {
        djs: counted.len(),
        seconds: counted.iter().map(|block| block.seconds).sum(),
        dj_days: days.iter().filter(|day| day.djs > 0).count(),
        songs: songs.len(),
        artists: top_names(songs.iter().map(|track| track.artist.as_deref())),
        records: records(&counted, &days),
        days,
        previous,
        career: career(&all),
    }
}

/// 期間の日の範囲（最初の日、最後の日）。今日より後は入れない
pub fn calendar_range(
    range: &PeriodRange,
    now: DateTime<Utc>,
    zone: &str,
) -> (NaiveDate, NaiveDate) {
    let today = now.with_timezone(&resolve_zone(zone)).date_naive();
    (range.first_day, range.last_day.min(today))
}

/// 時間の長さの文字（「4 時間 12 分」「45 分」）。合計のように長いものは、分を省いて四捨五入する
pub fn duration_text(seconds: i64) -> String {
    let minutes = TimeDelta::seconds(seconds.max(0)).num_minutes();
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} 分"),
        (hours, _) if hours >= 100 => format!("{} 時間", (minutes + 30) / 60),
        (hours, 0) => format!("{hours} 時間"),
        (hours, minutes) => format!("{hours} 時間 {minutes} 分"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ranking::period_range;
    use chrono::TimeZone;

    const TOKYO: &str = "Asia/Tokyo";

    /// 東京の時刻
    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        resolve_zone(TOKYO)
            .with_ymd_and_hms(y, mo, d, h, mi, 0)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn play(history: Option<&str>, content: &str, at: DateTime<Utc>) -> Play {
        Play {
            created_at_utc: at,
            history_id: history.map(str::to_string),
            content_id: Some(content.to_string()),
        }
    }

    /// 始まりから minutes 分の間、5 分ごとに違う曲を掛ける
    fn set(history: &str, start: DateTime<Utc>, minutes: i64) -> Vec<Play> {
        (0..=minutes / 5)
            .map(|i| {
                let at = start + TimeDelta::minutes(i * 5);
                play(Some(history), &format!("{history}-{i}"), at)
            })
            .collect()
    }

    fn year(year: i32, plays: &[Play]) -> Rewind {
        let period = RankPeriod::Year(year);
        let now = at(2026, 12, 28, 12, 0);
        let range = period_range(&period, now, TOKYO).unwrap();
        rewind(plays, &[], &period, range, 0, TOKYO)
    }

    #[test]
    fn combined_blocks_use_adjusted_starts_but_keep_the_latest_record() {
        let period = RankPeriod::Year(2026);
        let t = at(2026, 12, 31, 23, 59);
        let range = period_range(&period, t, TOKYO).unwrap();
        // 開始 23:59:30、記録は年明け。最後の曲は補正のため、開始と記録の順が逆転する。
        let started = t + TimeDelta::seconds(30);
        let first = play(Some("a"), "1", started + TimeDelta::seconds(45));
        let later = play(Some("b"), "2", started + TimeDelta::seconds(1200));
        let earlier = play(Some("c"), "3", started + TimeDelta::seconds(1195));
        let run = |delay| {
            rewind_with_delays(
                [(&later, delay), (&earlier, 0), (&first, 45)].into_iter(),
                &[],
                &period,
                range,
                0,
                TOKYO,
            )
        };
        let combined = run(45);
        assert_eq!((combined.djs, combined.seconds), (1, 1200));
        assert_eq!(combined.days[0].history_id.as_deref(), Some("a"));
        assert_eq!(combined.days[0].songs, 3);
        // 補正後にちょうど 30 分の間が空けば別の回、1 秒でも短ければ同じ回。
        let last = play(Some("d"), "4", started + TimeDelta::seconds(1810));
        let separated = |delay| {
            rewind_with_delays(
                [(&first, 45), (&last, delay)].into_iter(),
                &[],
                &period,
                range,
                0,
                TOKYO,
            )
        };
        assert_eq!(separated(10).djs, 0);
        assert_eq!(separated(11).seconds, 1810);
    }

    #[test]
    fn twenty_minutes_is_one_dj_and_shorter_is_not() {
        let start = at(2026, 5, 1, 21, 0);
        let just = [
            play(Some("a"), "1", start),
            play(Some("a"), "2", start + TimeDelta::seconds(MIN_DJ_SECONDS)),
        ];
        assert_eq!(year(2026, &just).djs, 1);
        let short = [
            play(Some("a"), "1", start),
            play(
                Some("a"),
                "2",
                start + TimeDelta::seconds(MIN_DJ_SECONDS - 1),
            ),
        ];
        let result = year(2026, &short);
        assert_eq!((result.djs, result.seconds, result.dj_days), (0, 0, 0));
        // 数えない日も、カレンダーにはいちばん薄く出す
        assert_eq!(result.days.len(), 1);
        assert_eq!(result.days[0].level(), 1);
        assert_eq!(result.records, Records::default());
    }

    #[test]
    fn a_thirty_minute_break_starts_another_dj() {
        let start = at(2026, 5, 1, 13, 0);
        let mut plays = set("a", start, 60);
        // 最後の記録からちょうど 30 分後に、同じ履歴のまま再開
        plays.extend(set("a", start + TimeDelta::minutes(90), 30));
        let result = year(2026, &plays);
        assert_eq!(result.djs, 2);
        assert_eq!(result.dj_days, 1);
        assert_eq!(result.seconds, 90 * 60);
        // 1 秒でも短ければ続き
        let joined = [
            play(Some("a"), "1", start),
            play(
                Some("a"),
                "2",
                start + TimeDelta::seconds(BREAK_SECONDS - 1),
            ),
        ];
        assert_eq!(year(2026, &joined).djs, 1);
    }

    #[test]
    fn reopening_rekordbox_does_not_split_a_dj() {
        let start = at(2026, 5, 1, 21, 0);
        let mut plays = set("a", start, 40);
        plays.extend(set("b", start + TimeDelta::minutes(50), 40));
        let result = year(2026, &plays);
        assert_eq!(result.djs, 1);
        assert_eq!(result.days[0].history_id.as_deref(), Some("a"));
    }

    #[test]
    fn a_dj_over_midnight_belongs_to_the_day_and_year_it_started() {
        let plays = set("nye", at(2025, 12, 31, 23, 0), 180);
        let before = year(2025, &plays);
        assert_eq!((before.djs, before.seconds), (1, 180 * 60));
        assert_eq!(before.days[0].date, day(2025, 12, 31));
        assert_eq!(before.days.len(), 1);
        let after = year(2026, &plays);
        assert_eq!((after.djs, after.days.len()), (0, 0));
        // 前の年の分として出す
        assert_eq!(after.previous, Some((1, 180 * 60)));
        assert_eq!(before.previous, None);
    }

    #[test]
    fn played_time_moves_the_start_but_not_the_end() {
        let start = at(2026, 1, 1, 0, 0);
        let plays = [
            play(Some("a"), "1", start),
            play(Some("a"), "2", start + TimeDelta::minutes(25)),
        ];
        let period = RankPeriod::Year(2025);
        let range = period_range(&period, at(2026, 12, 28, 0, 0), TOKYO).unwrap();
        let result = rewind(&plays, &[], &period, range, 15, TOKYO);
        assert_eq!((result.djs, result.seconds), (1, 25 * 60 + 15));
        assert_eq!(result.days[0].date, day(2025, 12, 31));
    }

    #[test]
    fn repeated_loads_count_once_in_a_history() {
        let start = at(2026, 5, 1, 21, 0);
        let minute = |m| start + TimeDelta::minutes(m);
        let mut plays = vec![
            play(Some("a"), "1", minute(0)),
            play(Some("a"), "1", minute(5)),
            play(Some("a"), "2", minute(10)),
            play(Some("b"), "1", minute(20)),
        ];
        // どの曲か分からない記録は、1 つずつ数える
        for m in [21, 22] {
            plays.push(Play {
                created_at_utc: minute(m),
                history_id: None,
                content_id: None,
            });
        }
        assert_eq!(year(2026, &plays).days[0].songs, 5);
    }

    #[test]
    fn levels_follow_the_time_of_the_day() {
        let level =
            |minutes: i64| year(2026, &set("a", at(2026, 5, 1, 12, 0), minutes)).days[0].level();
        assert_eq!(level(15), 1);
        assert_eq!(level(20), 2);
        assert_eq!(level(55), 2);
        assert_eq!(level(60), 3);
        assert_eq!(level(115), 3);
        assert_eq!(level(120), 4);
    }

    #[test]
    fn the_day_opens_the_first_dj_rather_than_a_short_try() {
        let mut plays = set("try", at(2026, 5, 1, 12, 0), 5);
        plays.extend(set("dj", at(2026, 5, 1, 21, 0), 60));
        let result = year(2026, &plays);
        assert_eq!(result.days[0].history_id.as_deref(), Some("dj"));
        assert_eq!(result.days[0].songs, 2 + 13);
        assert_eq!(result.djs, 1);
    }

    #[test]
    fn records_pick_the_longest_busiest_and_the_streak() {
        let mut plays = Vec::new();
        // 金曜が 3 回（3 週続けて）、土曜が 1 回。間を空けて 6 月に 1 回
        plays.extend(set("a", at(2026, 5, 1, 21, 0), 60));
        plays.extend(set("b", at(2026, 5, 8, 21, 0), 60));
        plays.extend(set("c", at(2026, 5, 15, 21, 0), 60));
        plays.extend(set("d", at(2026, 5, 16, 21, 0), 200));
        plays.extend(set("e", at(2026, 6, 20, 21, 0), 30));
        let r = year(2026, &plays).records;
        assert_eq!(r.longest, Some((200 * 60, day(2026, 5, 16))));
        assert_eq!(r.most_songs, Some((41, day(2026, 5, 16))));
        assert_eq!(r.month, Some((2026, 5, 4)));
        assert_eq!(r.weekday, Some((4, 3)));
        assert_eq!(r.streak, Some((3, day(2026, 5, 1), day(2026, 5, 16))));
    }

    #[test]
    fn a_streak_continues_over_the_new_year() {
        // 2025-12-28 は日曜、2025-12-29（月）から次の週
        let days = [day(2025, 12, 28), day(2025, 12, 29), day(2026, 1, 5)];
        assert_eq!(longest_streak(&days), Some((3, days[0], days[2])));
        let apart = [day(2025, 12, 21), day(2026, 1, 5)];
        assert_eq!(longest_streak(&apart), Some((1, apart[1], apart[1])));
        assert_eq!(longest_streak(&[]), None);
    }

    #[test]
    fn career_covers_every_year_from_the_first_history() {
        let mut plays = set("old", at(2023, 3, 1, 21, 0), 60);
        plays.extend(set("try", at(2025, 1, 1, 21, 0), 10));
        plays.extend(set("new", at(2026, 5, 1, 21, 0), 30));
        let result = year(2026, &plays);
        let career = result.career.unwrap();
        assert_eq!(career.first_day, day(2023, 3, 1));
        assert_eq!((career.djs, career.seconds), (2, 90 * 60));
        let years: Vec<(i32, usize)> = career.years.iter().map(|y| (y.year, y.djs)).collect();
        assert_eq!(years, [(2023, 1), (2024, 0), (2025, 0), (2026, 1)]);
        assert_eq!(year(2026, &[]).career, None);
    }

    #[test]
    fn recent_compares_with_the_twelve_months_before() {
        let now = at(2026, 12, 28, 12, 0);
        let period = RankPeriod::Recent;
        let range = period_range(&period, now, TOKYO).unwrap();
        let mut plays = set("before", at(2025, 12, 27, 21, 0), 30);
        plays.extend(set("in", at(2025, 12, 28, 0, 0), 60));
        // その前の 1 年より古い
        plays.extend(set("older", at(2024, 12, 27, 12, 0), 60));
        let result = rewind(&plays, &[], &period, range, 0, TOKYO);
        assert_eq!((result.djs, result.seconds), (1, 60 * 60));
        assert_eq!(result.previous, Some((1, 30 * 60)));
        assert_eq!(
            calendar_range(&range, now, TOKYO),
            (day(2025, 12, 28), day(2026, 12, 28))
        );
        let this_year = period_range(&RankPeriod::Year(2026), now, TOKYO).unwrap();
        assert_eq!(calendar_range(&this_year, now, TOKYO).1, day(2026, 12, 28));
        let last_year = period_range(&RankPeriod::Year(2025), now, TOKYO).unwrap();
        assert_eq!(calendar_range(&last_year, now, TOKYO).1, day(2025, 12, 31));
    }

    #[test]
    fn artists_count_songs_per_history() {
        let track = |id: &str, history: &str, content: &str, artist: &str, minute: i64| {
            let when = at(2026, 5, 1, 21, 0) + TimeDelta::minutes(minute);
            let mut t = PlayedTrack::minimal(id, when);
            t.history_id = Some(history.to_string());
            t.content_id = Some(content.to_string());
            t.artist = Some(artist.to_string());
            t
        };
        let mut old = track("9", "old", "z", "Old", 0);
        old.created_at_utc = at(2025, 5, 1, 21, 0);
        let tracks = [
            track("1", "a", "p", "B ", 0),
            track("2", "a", "p", "B ", 5),
            track("3", "a", "q", "A", 10),
            track("4", "b", "p", "B", 15),
            track("5", "b", "q", "A", 20),
            track("6", "b", "x", "", 25),
            track("7", "b", "y", "C", 30),
            old,
        ];
        let period = RankPeriod::Year(2026);
        let range = period_range(&period, at(2026, 12, 28, 0, 0), TOKYO).unwrap();
        let result = rewind(&[], &tracks, &period, range, 0, TOKYO);
        assert_eq!(result.songs, 6);
        let artists: Vec<(usize, &str, usize)> = result
            .artists
            .iter()
            .map(|a| (a.rank, a.name.as_str(), a.songs))
            .collect();
        assert_eq!(artists, [(1, "A", 2), (1, "B", 2), (3, "C", 1)]);
    }

    #[test]
    fn duration_text_is_short_for_long_totals() {
        assert_eq!(duration_text(0), "0 分");
        assert_eq!(duration_text(45 * 60 + 59), "45 分");
        assert_eq!(duration_text(3600), "1 時間");
        assert_eq!(duration_text(4 * 3600 + 12 * 60), "4 時間 12 分");
        assert_eq!(duration_text(142 * 3600 + 30 * 60), "143 時間");
    }
}
