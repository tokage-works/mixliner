//! 図案「数字とヒートマップ」：曲、アーティスト、BPM の幅を大きく並べ、DJ した時間のヒートマップを置く。
//!
//! ヒートマップの 1 マスは日、週、月のどれか。自動のときは、DJ した日の多さで選ぶ（少ない日が並ぶと寂しく見えるため）。
//! どの単位でもマスは正方形で、幅いっぱいに並べる。

use chrono::{Datelike, Days, Months, NaiveDate};

use super::{number, rough_width, song_rows, spans, ImageInput, Page, Slots};
use crate::export::html::html_escape;
use crate::rewind::{Day, HeatmapUnit};

/// 図の幅
const WIDTH: f64 = 952.0;
/// マスの間隔
const GAP: f64 = 6.0;
/// マスの角の丸み
const RADIUS: f64 = 6.0;
/// 段の上の、月の目盛りの高さ
const LABELS: f64 = 34.0;
/// 段と段の間
const BAND_GAP: f64 = 14.0;
/// 週の数。余りの 1、2 日は最後の週に入れる
const WEEKS: u64 = 52;

/// 決めた 1 マスの単位
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Day,
    Week,
    Month,
    Off,
}

/// ヒートマップに入れる期間
struct Span<'a> {
    first: NaiveDate,
    last: NaiveDate,
    today: NaiveDate,
    days: &'a [Day],
}

/// 週か月の 1 マス。seconds は DJ した時間の合計
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
    start: NaiveDate,
    seconds: i64,
}

fn after(day: NaiveDate, days: u64) -> NaiveDate {
    day.checked_add_days(Days::new(days)).unwrap_or(day)
}

fn between(from: NaiveDate, to: NaiveDate) -> i64 {
    (to - from).num_days()
}

/// 月曜からの日数
fn weekday(day: NaiveDate) -> i64 {
    i64::from(day.weekday().num_days_from_monday())
}

impl Span<'_> {
    /// 期間の最初の日から 7 日ずつの 52 マス
    fn weeks(&self) -> Vec<Cell> {
        (0..WEEKS)
            .map(|index| {
                let start = after(self.first, index * 7);
                let end = if index + 1 == WEEKS {
                    self.last
                } else {
                    after(start, 6)
                };
                Cell {
                    start,
                    seconds: self.seconds(|day| start <= day && day <= end),
                }
            })
            .collect()
    }

    /// 暦の月の 12 マス。期間が月の途中から始まるときは次の月から並べ、初めの半端な日は、
    /// 同じ名前の月（最後のマス）に入れる。月の 1 日に見る直近 1 年は 12 か月と 1 日なので、
    /// 最後の 1 日も最後のマスに入れる
    fn months(&self) -> Vec<Cell> {
        let head = self.first.with_day(1).unwrap_or(self.first);
        let skip = u32::from(self.first.day() > 1);
        let cell_of = |day: NaiveDate| {
            let months =
                (day.year() - head.year()) * 12 + day.month0() as i32 - head.month0() as i32;
            match u32::try_from(months).unwrap_or(0) {
                0 if skip == 1 => 11,
                months => (months - skip).min(11),
            }
        };
        (0..12)
            .map(|index| {
                let start = head
                    .checked_add_months(Months::new(index + skip))
                    .unwrap_or(head);
                Cell {
                    start,
                    seconds: self.seconds(|day| cell_of(day) == index),
                }
            })
            .collect()
    }

    fn seconds(&self, within: impl Fn(NaiveDate) -> bool) -> i64 {
        self.days
            .iter()
            .filter(|day| within(day.date))
            .map(|day| day.seconds)
            .sum()
    }

    /// 自動で選ぶ単位。年の途中は、過ぎた日の割合だけ境目を下げる（1 年分なら 50 日、14 週）
    fn auto_unit(&self) -> Unit {
        let whole = between(self.first, self.last) + 1;
        let passed = between(self.first, self.today.min(self.last)) + 1;
        let rate = passed as f64 / whole as f64;
        let threshold = |full: f64, least: usize| least.max((full * rate).round() as usize);
        let lit = |cells: Vec<Cell>| cells.iter().filter(|cell| cell.seconds > 0).count();
        let dj_days = self.days.iter().filter(|day| day.djs > 0).count();
        if dj_days >= threshold(50.0, 20) {
            Unit::Day
        } else if lit(self.weeks()) >= threshold(14.0, 8) {
            Unit::Week
        } else if lit(self.months()) >= 4 {
            Unit::Month
        } else {
            Unit::Off
        }
    }
}

/// 週と月の濃さ（0〜4）。DJ したマスの中での合計時間の順位を 4 等分する。同じ時間は同じ濃さ（順位の平均）
fn levels(cells: &[Cell]) -> Vec<u8> {
    let lit: Vec<i64> = cells.iter().map(|c| c.seconds).filter(|s| *s > 0).collect();
    cells
        .iter()
        .map(|cell| {
            if cell.seconds <= 0 {
                return 0;
            }
            let below = lit.iter().filter(|s| **s < cell.seconds).count() as f64;
            let same = lit.iter().filter(|s| **s == cell.seconds).count() as f64;
            (4.0 * (below + (same + 1.0) / 2.0) / lit.len() as f64).ceil() as u8
        })
        .collect()
}

/// ヒートマップの SVG を組み立てる
struct Heatmap {
    today: NaiveDate,
    cells: String,
    labels: String,
}

impl Heatmap {
    /// 1 マス。まだ来ていないものは枠線だけ
    fn cell(&mut self, level: u8, x: f64, y: f64, size: f64, start: NaiveDate) {
        let (class, inset) = if start > self.today {
            ("f".to_string(), 1.0)
        } else {
            (format!("l{level}"), 0.0)
        };
        let side = size - 2.0 * inset;
        self.cells.push_str(&format!(
            r#"<rect class="{class}" x="{:.1}" y="{:.1}" width="{side:.1}" height="{side:.1}" rx="{}"/>"#,
            x + inset,
            y + inset,
            RADIUS - inset
        ));
    }

    fn label(&mut self, x: f64, y: f64, month: u32) {
        self.labels.push_str(&format!(
            r#"<text x="{x:.1}" y="{:.1}">{month}</text>"#,
            y - 11.0
        ));
    }

    /// 段の上の月の目盛り。1 日のあるマス（日なら列）に書く。段の初めの月は、次の月と near 列以内なら書かない。
    /// 段の終わりの列は、次の段の初めと同じ月なので書かない
    fn month_labels(
        &mut self,
        band: (NaiveDate, NaiveDate),
        y: f64,
        (size, columns, near): (f64, i64, i64),
        column: impl Fn(NaiveDate) -> i64,
    ) {
        let marks: Vec<(i64, u32)> = band
            .0
            .iter_days()
            .take_while(|day| *day <= band.1)
            .filter(|day| *day == band.0 || day.day() == 1)
            .map(|day| (column(day), day.month()))
            .collect();
        for (index, (at, month)) in marks.iter().enumerate() {
            let shown = if index == 0 {
                marks.get(1).is_none_or(|next| next.0 - at > near)
            } else {
                *at < columns - 1
            };
            if shown {
                self.label(*at as f64 * (size + GAP), y, *month);
            }
        }
    }
}

fn cell_size(columns: i64) -> f64 {
    (WIDTH - (columns - 1) as f64 * GAP) / columns as f64
}

/// 半年ずつの 2 段。列は週、行は月曜から日曜
fn draw_days(map: &mut Heatmap, span: &Span) -> f64 {
    let half = span
        .first
        .checked_add_months(Months::new(6))
        .unwrap_or(span.last);
    let bands = [
        (span.first, half.pred_opt().unwrap_or(half)),
        (half, span.last),
    ];
    let column = |from: NaiveDate, day: NaiveDate| (between(from, day) + weekday(from)) / 7;
    let columns = bands
        .iter()
        .map(|(from, to)| column(*from, *to) + 1)
        .max()
        .unwrap_or(1);
    let size = cell_size(columns);
    let height = 7.0 * size + 6.0 * GAP;
    let mut y = LABELS;
    for (from, to) in bands {
        for day in from.iter_days().take_while(|day| *day <= to) {
            let level = span
                .days
                .binary_search_by_key(&day, |d| d.date)
                .map_or(0, |index| span.days[index].level());
            map.cell(
                level,
                column(from, day) as f64 * (size + GAP),
                y + weekday(day) as f64 * (size + GAP),
                size,
                day,
            );
        }
        map.month_labels((from, to), y, (size, columns, 2), |day| column(from, day));
        y += height + LABELS + BAND_GAP;
    }
    y - LABELS - BAND_GAP
}

/// 週は 13 マスずつ 4 段、月は 6 マスずつ 2 段
fn draw_cells(map: &mut Heatmap, span: &Span, unit: Unit) -> f64 {
    let (cells, columns) = match unit {
        Unit::Month => (span.months(), 6),
        _ => (span.weeks(), 13),
    };
    let size = cell_size(columns);
    let levels = levels(&cells);
    let rows = cells
        .chunks(columns as usize)
        .zip(levels.chunks(columns as usize));
    let mut y = LABELS;
    for (row, row_levels) in rows {
        for (index, (cell, level)) in row.iter().zip(row_levels).enumerate() {
            let x = index as f64 * (size + GAP);
            map.cell(*level, x, y, size, cell.start);
            if unit == Unit::Month {
                map.label(x, y, cell.start.month());
            }
        }
        if unit == Unit::Week {
            let from = row[0].start;
            let to = after(from, columns as u64 * 7 - 1).min(span.last);
            map.month_labels((from, to), y, (size, columns, 0), |day| {
                (between(from, day) / 7).min(columns - 1)
            });
        }
        y += size + LABELS + BAND_GAP;
    }
    y - LABELS - BAND_GAP
}

fn heatmap(span: &Span, unit: Unit) -> String {
    let name = match unit {
        Unit::Off => return String::new(),
        Unit::Day => "day",
        Unit::Week => "week",
        Unit::Month => "month",
    };
    let mut map = Heatmap {
        today: span.today,
        cells: String::new(),
        labels: String::new(),
    };
    let height = match unit {
        Unit::Day => draw_days(&mut map, span),
        _ => draw_cells(&mut map, span, unit),
    };
    let steps: String = (0..5)
        .map(|level| format!(r#"<u class="k{level}"></u>"#))
        .collect();
    format!(
        r#"<section class="heat"><div class="cap"><h2>DJ time by {name}</h2><p class="key">less{steps}more</p></div><svg viewBox="0 0 {WIDTH} {height:.1}" width="{WIDTH}" height="{height:.1}">{}{}</svg></section>"#,
        map.labels, map.cells
    )
}

/// 大きな数字の行（数、単位）
fn stats(page: &Page) -> Vec<(String, &'static str)> {
    let count = |value: usize, one: &'static str, many: &'static str| {
        (number(value), if value == 1 { one } else { many })
    };
    let mut rows = vec![
        count(page.songs.len(), "track", "tracks"),
        count(page.artists.len(), "artist", "artists"),
    ];
    if let Some((low, high)) = page.bpm_range() {
        let text = if low == high {
            low.to_string()
        } else {
            format!("{low}–{high}")
        };
        rows.push((text, "BPM"));
    }
    if let Some(djs) = page.djs {
        rows.push(count(djs, "set", "sets"));
    }
    rows
}

pub(super) fn draw(page: &Page, input: &ImageInput, slots: &mut Slots) -> Option<String> {
    let span = Span {
        first: page.first,
        last: page.last,
        today: page.today,
        days: &input.rewind.days,
    };
    let unit = match input.options.heatmap {
        HeatmapUnit::Auto => span.auto_unit(),
        HeatmapUnit::Day => Unit::Day,
        HeatmapUnit::Week => Unit::Week,
        HeatmapUnit::Month => Unit::Month,
        HeatmapUnit::Off => Unit::Off,
    };
    let rows = stats(page);
    // 図が低い分は、曲とアーティストの行を増やして埋める。数字が 4 行なら、曲を 1 行減らす
    let (songs, artists) = match unit {
        Unit::Month => (9, 4),
        Unit::Week => (8, 3),
        Unit::Day | Unit::Off => (7, 2),
    };
    let songs = if rows.len() > 3 { songs - 1 } else { songs };

    let classes = [
        (unit == Unit::Off).then_some("off"),
        (rows.len() > 3).then_some("four"),
    ];
    let classes: Vec<&str> = classes.into_iter().flatten().collect();
    slots.html("class", classes.join(" "));
    if page.year.is_none() {
        slots.html("dates", format!("<i>{}</i>", page.dates()));
    } else {
        slots.html("dates", page.period_text());
    }
    // 名前の長さに合わせて字を小さくする。それでも入らなければ「…」
    let room = if page.year.is_some() { 670.0 } else { 400.0 };
    let size = (room / rough_width(page.dj).max(1.0)).clamp(26.0, 40.0);
    slots.html("dj_size", format!("{size:.0}"));
    slots.html(
        "stats",
        rows.iter()
            .map(|(value, unit)| format!("<span>{}<i>{unit}</i></span>", html_escape(value)))
            .collect(),
    );
    slots.html("heatmap", heatmap(&span, unit));
    slots.html("songs", song_rows(page, songs));
    slots.html("artist_lines", artists.to_string());
    slots.html("artists", spans(page.artists.iter().take(30)));
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn day(date: NaiveDate, seconds: i64) -> Day {
        Day {
            date,
            djs: usize::from(seconds > 0),
            seconds,
            songs: 10,
            history_id: None,
        }
    }

    fn year(days: &[Day], today: NaiveDate) -> Span<'_> {
        Span {
            first: date(2026, 1, 1),
            last: date(2026, 12, 31),
            today,
            days,
        }
    }

    /// 1/1 から step 日おきに count 日
    fn every(step: u64, count: u64) -> Vec<Day> {
        (0..count)
            .map(|i| day(after(date(2026, 1, 1), i * step), 3600))
            .collect()
    }

    #[test]
    fn the_unit_follows_how_often_they_played() {
        let end = date(2026, 12, 31);
        let unit = |days: &[Day]| year(days, end).auto_unit();
        assert_eq!(unit(&every(7, 50)), Unit::Day);
        assert_eq!(unit(&every(7, 49)), Unit::Week);
        assert_eq!(unit(&every(7, 14)), Unit::Week);
        assert_eq!(unit(&every(7, 13)), Unit::Off, "3 か月に固まっている");
        assert_eq!(unit(&every(28, 13)), Unit::Month);
        assert_eq!(unit(&every(31, 3)), Unit::Off);
        assert_eq!(unit(&[]), Unit::Off);
    }

    #[test]
    fn the_thresholds_shrink_during_the_year() {
        // 6/30 まで（181/365 日）なら、50 日の代わりに 25 日
        let half = date(2026, 6, 30);
        assert_eq!(year(&every(7, 25), half).auto_unit(), Unit::Day);
        assert_eq!(year(&every(7, 24), half).auto_unit(), Unit::Week);
        // 年の初めでも 20 日は要る
        assert_eq!(
            year(&every(1, 19), date(2026, 1, 20)).auto_unit(),
            Unit::Off
        );
        assert_eq!(
            year(&every(1, 20), date(2026, 1, 20)).auto_unit(),
            Unit::Day
        );
    }

    #[test]
    fn every_day_falls_in_one_week_and_one_month() {
        // 2025-12-28〜2026-12-28（366 日）。12 月の初めの 4 日は、最後の 12 月に入る
        let first = date(2025, 12, 28);
        let days: Vec<Day> = (0..366).map(|i| day(after(first, i), 1)).collect();
        let span = Span {
            first,
            last: date(2026, 12, 28),
            today: date(2026, 12, 28),
            days: &days,
        };
        let total = |cells: &[Cell]| cells.iter().map(|c| c.seconds).sum::<i64>();
        let weeks = span.weeks();
        assert_eq!((weeks.len(), total(&weeks)), (52, 366));
        assert_eq!(weeks[51].seconds, 9);
        let months = span.months();
        assert_eq!((months.len(), total(&months)), (12, 366));
        assert_eq!(months[0].start, date(2026, 1, 1));
        assert_eq!(months[11].start, date(2026, 12, 1));
        assert_eq!(months[11].seconds, 32);
    }

    #[test]
    fn a_year_seen_on_the_first_day_of_a_month_keeps_today_last() {
        let (first, last) = (date(2025, 12, 1), date(2026, 12, 1));
        let days = [day(first, 1), day(date(2026, 11, 30), 10), day(last, 100)];
        let span = Span {
            first,
            last,
            today: last,
            days: &days,
        };
        let months = span.months();
        assert_eq!(months[0].start, first);
        assert_eq!((months[0].seconds, months[11].seconds), (1, 110));
    }

    #[test]
    fn levels_split_the_lit_cells_in_four() {
        let cells = |list: &[i64]| -> Vec<Cell> {
            list.iter()
                .map(|seconds| Cell {
                    start: date(2026, 1, 1),
                    seconds: *seconds,
                })
                .collect()
        };
        assert_eq!(levels(&cells(&[0, 10, 20, 30, 40])), [0, 1, 2, 3, 4]);
        // どれも同じなら、真ん中の濃さでそろう
        assert_eq!(levels(&cells(&[5, 5, 5, 0])), [3, 3, 3, 0]);
        assert_eq!(levels(&cells(&[7])), [4]);
        assert!(levels(&[]).is_empty());
    }

    #[test]
    fn each_unit_draws_every_cell_once() {
        let days = every(5, 40);
        let today = date(2026, 10, 1);
        let span = year(&days, today);
        let count = |unit, class: &str| {
            heatmap(&span, unit)
                .matches(&format!("<rect class=\"{class}"))
                .count()
        };
        assert_eq!(count(Unit::Day, ""), 365);
        assert_eq!(count(Unit::Day, "f"), 91, "10/2〜12/31 はまだ来ていない");
        assert_eq!(count(Unit::Week, ""), 52);
        assert_eq!(count(Unit::Month, ""), 12);
        assert_eq!(count(Unit::Month, "f"), 2);
        assert_eq!(heatmap(&span, Unit::Off), "");
    }

    #[test]
    fn a_leap_year_and_a_month_end_start_do_not_lose_a_day() {
        let days = Vec::new();
        for (first, last, expected) in [
            (date(2028, 1, 1), date(2028, 12, 31), 366),
            // 8/31 の 6 か月後は 2/28
            (date(2025, 8, 31), date(2026, 8, 31), 366),
        ] {
            let span = Span {
                first,
                last,
                today: last,
                days: &days,
            };
            let svg = heatmap(&span, Unit::Day);
            assert_eq!(svg.matches("<rect").count(), expected);
        }
    }
}
