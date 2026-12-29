//! Rewind「夜明けまで」の 3 枚に必要な数値。描画は ui/rewind-art.js。
//! 日別の濃さと、よく掛けた順の曲名は「データ」「よく掛けた曲」と同じ一覧を使う。

mod bpmkey;

use std::collections::HashSet;

use chrono::NaiveDate;
use serde_json::{json, Value};

use crate::jscompat::py_strip;
use crate::keys::parse_key;
use crate::ranking::Ranking;
use crate::rewind::Rewind;

/// 選んだ期間の初日から 7 日ずつで 52 マス。余りは最後の週に含める。
fn week_seconds(first: NaiveDate, days: impl Iterator<Item = (NaiveDate, i64)>) -> [i64; 52] {
    let mut weeks = [0; 52];
    for (day, seconds) in days {
        if let Ok(offset) = usize::try_from((day - first).num_days()) {
            weeks[(offset / 7).min(51)] += seconds;
        }
    }
    weeks
}

/// DJ した週の合計時間の順位を 4 等分する。同じ時間の週には順位の平均を使う。
fn levels(seconds: &[i64]) -> Vec<u8> {
    let lit: Vec<i64> = seconds.iter().copied().filter(|s| *s > 0).collect();
    seconds
        .iter()
        .map(|&time| {
            if time <= 0 {
                return 0;
            }
            let below = lit.iter().filter(|s| **s < time).count();
            let same = lit.iter().filter(|s| **s == time).count();
            (4 * below + 2 * (same + 1)).div_ceil(lit.len()) as u8
        })
        .collect()
}

pub fn image_data(ranking: &Ranking, rewind: &Rewind, dj_name: &str) -> Value {
    let range = &ranking.range;
    let weeks = week_seconds(
        range.first_day,
        rewind.days.iter().map(|d| (d.date, d.seconds)),
    );
    let mut artists = HashSet::new();
    let mut points = Vec::new();
    for entry in &ranking.entries {
        let track = &entry.track;
        if let Some(artist) = track
            .artist
            .as_deref()
            .map(py_strip)
            .filter(|s| !s.is_empty())
        {
            artists.insert(artist);
        }
        // 表示設定（8A / Am）によらず A と B は同じ番号にまとめる。
        if let (Some(bpm), Some(key)) = (
            track.bpm.filter(|bpm| bpm.is_finite() && *bpm > 0.0),
            parse_key(track.key.as_deref()),
        ) {
            points.push((bpm, key.number));
        }
    }
    let chart = bpmkey::chart(&points);
    json!({
        "dj": py_strip(dj_name),
        "end": range.last_day.format("%Y-%m-%d").to_string(),
        "artists": artists.len(),
        "mins": rewind.seconds / 60,
        "weeks": levels(&weeks),
        "known": points.len(),
        "axes": chart.axes,
        "matrix": chart.matrix,
        "cuts": chart.cuts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Days;

    #[test]
    fn weeks_include_leap_day_and_the_end_of_a_rolling_year() {
        for (year, month, length) in [(2026, 1, 365), (2024, 1, 366), (2023, 4, 367)] {
            let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
            let days = (0..length).map(|n| (first + Days::new(n), 60));
            let weeks = week_seconds(first, days);
            assert!(weeks[..51].iter().all(|&s| s == 7 * 60));
            assert_eq!(weeks[51], (length as i64 - 51 * 7) * 60);
            assert_eq!(weeks.iter().sum::<i64>(), length as i64 * 60);
        }
    }

    #[test]
    fn weeks_use_the_first_day_of_the_period() {
        let first = NaiveDate::from_ymd_opt(2025, 12, 29).unwrap();
        let days = [
            (first, 15),
            (first + Days::new(6), 45),
            (first + Days::new(7), 60),
        ];
        let weeks = week_seconds(first, days.into_iter());
        assert_eq!(weeks[..3], [60, 60, 0]);
    }

    #[test]
    fn levels_split_the_lit_cells_in_four() {
        assert_eq!(levels(&[0, 10, 20, 30, 40]), [0, 1, 2, 3, 4]);
        assert_eq!(levels(&[5, 5, 5, 0]), [3, 3, 3, 0]);
        assert_eq!(levels(&[7]), [4]);
        assert_eq!(levels(&[0; 52]), [0; 52]);
    }
}
