//! 時刻の補正、時刻帯の変換、相対時間の書式。
//!
//! created_at は UTC（`2026-11-01 03:27:19.630 +00:00` 形式）。
//! 再生開始時刻 = created_at − playedTime（未検証の仮説。docs/rekordbox-history.md）。

use std::sync::OnceLock;

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Offset, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use regex::Regex;

use crate::jscompat::py_strip;

pub const DEFAULT_TIME_ZONE: &str = "Asia/Tokyo";

/// 日付、時刻、任意の小数秒、任意の時差（+00:00 / +0000 / Z）。
/// Python の `\s` は Unicode の空白（\x1c〜\x1f を含む）なので、その分を足している。
/// 数字は ASCII だけ（Python の `\d` は他の文字体系の数字も通す）。
const CREATED_AT_PATTERN: &str = r"\A([0-9]{4})-([0-9]{2})-([0-9]{2})[ T]([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]{1,6}))?[\s\x{1C}-\x{1F}]*(?:(Z)|([+-])([0-9]{2}):?([0-9]{2}))?\z";

fn created_at_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 固定の正規表現なので、コンパイルは失敗しない
    RE.get_or_init(|| Regex::new(CREATED_AT_PATTERN).expect("固定の正規表現"))
}

/// created_at を UTC の時刻にする。読めなければ None。
///
/// 時差のない値は UTC とみなす（rekordbox は UTC で書いている）。
pub fn parse_created_at(text: &str) -> Option<DateTime<Utc>> {
    let caps = created_at_regex().captures(py_strip(text))?;
    let num = |i: usize| -> Option<u32> { caps.get(i)?.as_str().parse().ok() };
    let year = i32::try_from(num(1)?).ok()?;
    let frac = caps.get(7).map_or("0", |m| m.as_str());
    // 小数秒を 6 桁（マイクロ秒）にそろえる
    let micro: u32 = format!("{frac:0<6}").parse().ok()?;
    let naive = NaiveDate::from_ymd_opt(year, num(2)?, num(3)?)?.and_hms_micro_opt(
        num(4)?,
        num(5)?,
        num(6)?,
        micro,
    )?;
    let mut value = naive.and_utc();
    if caps.get(9).is_some() && caps.get(8).is_none() {
        let offset = TimeDelta::try_hours(i64::from(num(10)?))?
            .checked_add(&TimeDelta::try_minutes(i64::from(num(11)?))?)?;
        value = if &caps[9] == "+" {
            value.checked_sub_signed(offset)?
        } else {
            value.checked_add_signed(offset)?
        };
    }
    // Python の datetime の範囲（1〜9999 年）に収まらない値は読めなかったことにする
    if !(1..=9999).contains(&value.year()) {
        return None;
    }
    Some(value)
}

/// 再生開始時刻（UTC）。範囲を超える値のときは created_at のまま返す。
pub fn start_time(created_at_utc: DateTime<Utc>, played_time_seconds: i64) -> DateTime<Utc> {
    TimeDelta::try_seconds(played_time_seconds)
        .and_then(|delta| created_at_utc.checked_sub_signed(delta))
        .unwrap_or(created_at_utc)
}

/// 時刻帯の名前を調べる。不明な名前は None。
fn lookup_zone(name: &str) -> Option<Tz> {
    name.parse::<Tz>().ok()
}

/// 時刻帯の名前から Tz を作る。不明な名前は既定（Asia/Tokyo）にする。
pub fn resolve_zone(name: &str) -> Tz {
    lookup_zone(name)
        .or_else(|| lookup_zone(DEFAULT_TIME_ZONE))
        .unwrap_or(chrono_tz::Asia::Tokyo)
}

/// この PC の時刻帯の名前。取れない、または知らない名前なら既定（Asia/Tokyo）。
pub fn system_time_zone() -> String {
    match iana_time_zone::get_timezone() {
        Ok(name) if is_known_zone(&name) => name,
        _ => DEFAULT_TIME_ZONE.to_string(),
    }
}

/// 時刻帯の名前として使えるか。
pub fn is_known_zone(name: &str) -> bool {
    lookup_zone(name).is_some()
}

/// Python 版の名前（`is_valid_zone`）。`is_known_zone` と同じ。
pub fn is_valid_zone(name: &str) -> bool {
    is_known_zone(name)
}

/// 時刻帯の書かれていない日時を UTC に変換する。画面の日時と Traktor で共通。
pub(crate) fn local_to_utc(naive: chrono::NaiveDateTime, zone_name: &str) -> Option<DateTime<Utc>> {
    use chrono::{LocalResult, TimeZone};
    let zone = resolve_zone(zone_name);
    match zone.from_local_datetime(&naive) {
        LocalResult::Single(local) => Some(local.with_timezone(&Utc)),
        // 時計が戻る時間帯は、早い方（fold=0）
        LocalResult::Ambiguous(earliest, _) => Some(earliest.with_timezone(&Utc)),
        // 時計が進んで存在しない時刻は、進む前のずれで読む（zoneinfo と同じ）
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

pub fn to_local(value: DateTime<Utc>, zone_name: &str) -> DateTime<Tz> {
    value.with_timezone(&resolve_zone(zone_name))
}

/// 機械可読の出力に使う UTC の ISO 8601（ミリ秒まで、末尾 Z）。
pub fn format_utc(value: DateTime<Utc>) -> String {
    format!(
        "{}.{:03}Z",
        value.format("%Y-%m-%dT%H:%M:%S"),
        value.timestamp_subsec_millis().min(999)
    )
}

/// 時差を `+HH:MM`（秒があれば `+HH:MM:SS`）にする。Python の isoformat と同じ。
fn format_utc_offset(offset: FixedOffset) -> String {
    let total = offset.local_minus_utc();
    let sign = if total < 0 { '-' } else { '+' };
    let abs = total.abs();
    let (hours, minutes, secs) = (abs / 3600, abs % 3600 / 60, abs % 60);
    if secs == 0 {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{secs:02}")
    }
}

/// 機械可読の出力に使う現地時刻の ISO 8601（ミリ秒と時差つき）。
/// Python の `isoformat(timespec="milliseconds")` と同じ形。
pub fn format_local(value: DateTime<Utc>, zone_name: &str) -> String {
    let local = to_local(value, zone_name);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second(),
        value.timestamp_subsec_millis().min(999),
        format_utc_offset(local.offset().fix())
    )
}

/// 画面に出す現地時刻（HH:MM:SS）。
pub fn format_clock(value: DateTime<Utc>, zone_name: &str) -> String {
    let local = to_local(value, zone_name);
    format!(
        "{:02}:{:02}:{:02}",
        local.hour(),
        local.minute(),
        local.second()
    )
}

/// 経過時間を M:SS か H:MM:SS にする。小数は切り捨て、負の値は先頭に - を付ける。
///
/// with_hours が true なら 1 時間未満でも H:MM:SS にする（並びの桁をそろえるため）。
pub fn format_offset(seconds: f64, with_hours: bool) -> String {
    let sign = if seconds < 0.0 { "-" } else { "" };
    // NaN は 0 として扱う（Python 版は例外になる入力）
    let magnitude = if seconds.is_nan() { 0.0 } else { seconds.abs() };
    let total = magnitude.floor() as u64;
    let (hours, rest) = (total / 3600, total % 3600);
    let (minutes, secs) = (rest / 60, rest % 60);
    if hours > 0 || with_hours {
        format!("{sign}{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{sign}{minutes}:{secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_time_zone_is_known() {
        assert!(is_known_zone(&system_time_zone()));
    }

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, micro: u32) -> DateTime<Utc> {
        NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_micro_opt(h, mi, s, micro)
            .unwrap()
            .and_utc()
    }

    #[test]
    fn parse_created_at_matches_python() {
        // 期待値は Python 版 parse_created_at の出力
        let ok: &[(&str, DateTime<Utc>)] = &[
            (
                "2026-11-01 03:27:19.630 +00:00",
                utc(2026, 11, 1, 3, 27, 19, 630_000),
            ),
            ("2026-11-01T03:27:19Z", utc(2026, 11, 1, 3, 27, 19, 0)),
            (
                "2026-11-01 03:27:19.6",
                utc(2026, 11, 1, 3, 27, 19, 600_000),
            ),
            (
                "2026-11-01 03:27:19 +0900",
                utc(2026, 10, 31, 18, 27, 19, 0),
            ),
            (
                "2026-11-01 03:27:19 +09:00 ",
                utc(2026, 10, 31, 18, 27, 19, 0),
            ),
            ("2026-11-01 03:27:19\n", utc(2026, 11, 1, 3, 27, 19, 0)),
            (
                "2026-11-01 03:27:19 +99:99",
                utc(2026, 10, 27, 22, 48, 19, 0),
            ),
            ("2026-11-01 03:27:19+23:59", utc(2026, 10, 31, 3, 28, 19, 0)),
            ("2026-11-01 03:27:19  Z", utc(2026, 11, 1, 3, 27, 19, 0)),
            (
                "2026-11-01 03:27:19.123456 -0130",
                utc(2026, 11, 1, 4, 57, 19, 123_456),
            ),
            (
                "2026-11-01 03:27:19\u{3000}+09:00",
                utc(2026, 10, 31, 18, 27, 19, 0),
            ),
            (
                "2026-11-01 03:27:19\u{1C}+09:00",
                utc(2026, 10, 31, 18, 27, 19, 0),
            ),
            (
                "2026-11-01 03:27:19.123 Z",
                utc(2026, 11, 1, 3, 27, 19, 123_000),
            ),
        ];
        for (text, expected) in ok {
            assert_eq!(parse_created_at(text), Some(*expected), "{text:?}");
        }
        let bad = [
            "",
            "2026-11-01 03:27:19.1234567",
            "2026-13-01 03:27:19",
            "2026-11-01 03:27:19 +09",
            "2026-11-01 24:00:00",
            "2026-11-01 03:27:19.123456789",
            "2026-11-01 03:27:19 Z+09:00",
            "2026-11-01\u{A0}03:27:19",
            "2026-11-01 03:27:60",
            "2026-11-01  03:27:19",
            "2026-11-01 03:27:19.",
            // 範囲外になる値は、Python 版は例外、こちらは None
            "9999-12-31 23:59:59 -01:00",
            "0001-01-01 00:00:00 +05:00",
            "0000-01-01 00:00:00",
        ];
        for text in bad {
            assert_eq!(parse_created_at(text), None, "{text:?}");
        }
    }

    #[test]
    fn start_time_subtracts_played_time() {
        let created = utc(2026, 11, 1, 3, 27, 19, 630_000);
        assert_eq!(start_time(created, 15), utc(2026, 11, 1, 3, 27, 4, 630_000));
        assert_eq!(start_time(created, 0), created);
        assert_eq!(
            start_time(created, -15),
            utc(2026, 11, 1, 3, 27, 34, 630_000)
        );
    }

    #[test]
    fn zone_names_match_python_zoneinfo() {
        for name in [
            "Asia/Tokyo",
            "UTC",
            "Europe/London",
            "Europe/Berlin",
            "America/New_York",
            "America/Los_Angeles",
            "Asia/Kolkata",
            "Etc/GMT+9",
            "GMT",
            "US/Pacific",
        ] {
            assert!(is_known_zone(name), "{name}");
            assert!(is_valid_zone(name), "{name}");
        }
        // Python 版も拒否する名前
        for name in [
            "",
            "asia/tokyo",
            "JST",
            "../x",
            "Asia/Tokyo\u{0}",
            "localtime",
            "Z",
        ] {
            assert!(!is_known_zone(name), "{name:?}");
        }
        assert_eq!(resolve_zone("bad"), chrono_tz::Asia::Tokyo);
        assert_eq!(resolve_zone(""), chrono_tz::Asia::Tokyo);
        assert_eq!(resolve_zone("Europe/London"), chrono_tz::Europe::London);
    }

    #[test]
    fn formats_match_python() {
        let d = utc(2026, 11, 1, 3, 27, 19, 630_000);
        assert_eq!(format_utc(d), "2026-11-01T03:27:19.630Z");
        assert_eq!(
            format_utc(utc(2026, 11, 1, 3, 27, 19, 999_999)),
            "2026-11-01T03:27:19.999Z"
        );
        assert_eq!(
            format_utc(utc(2026, 11, 1, 3, 27, 19, 5_000)),
            "2026-11-01T03:27:19.005Z"
        );
        assert_eq!(
            format_local(d, "Asia/Tokyo"),
            "2026-11-01T12:27:19.630+09:00"
        );
        assert_eq!(format_local(d, "bad"), "2026-11-01T12:27:19.630+09:00");
        assert_eq!(
            format_local(d, "Asia/Kolkata"),
            "2026-11-01T08:57:19.630+05:30"
        );
        assert_eq!(format_local(d, "UTC"), "2026-11-01T03:27:19.630+00:00");
        assert_eq!(
            format_local(d, "America/New_York"),
            "2026-10-31T23:27:19.630-04:00"
        );
        assert_eq!(
            format_local(utc(2026, 11, 1, 3, 27, 19, 0), "UTC"),
            "2026-11-01T03:27:19.000+00:00"
        );
        assert_eq!(format_clock(d, "Asia/Tokyo"), "12:27:19");
        assert_eq!(to_local(d, "Asia/Tokyo").hour(), 12);
    }

    #[test]
    fn format_offset_matches_python() {
        let cases: &[(f64, bool, &str)] = &[
            (0.0, false, "0:00"),
            (59.9, false, "0:59"),
            (60.0, false, "1:00"),
            (3599.0, false, "59:59"),
            (3600.0, false, "1:00:00"),
            (-5.5, false, "-0:05"),
            (5.0, true, "0:00:05"),
            (-3700.2, true, "-1:01:40"),
            (1e9, false, "277777:46:40"),
            (-0.5, false, "-0:00"),
        ];
        for (seconds, with_hours, expected) in cases {
            assert_eq!(format_offset(*seconds, *with_hours), *expected, "{seconds}");
        }
    }
}
