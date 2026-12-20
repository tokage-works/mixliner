//! 画面（と保存ダイアログ）から来る値の解析：セッションの識別子、日時、数値、ファイル名の拡張子。

use chrono::offset::LocalResult;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Offset, TimeDelta, TimeZone, Utc};
use serde_json::Value;

use crate::timing::resolve_zone;

const ORPHAN_KEY: &str = "orphan";

pub fn session_key(history_id: Option<&str>) -> String {
    match history_id {
        None => ORPHAN_KEY.to_string(),
        Some(id) => format!("h:{id}"),
    }
}

/// (正しい形か, HistoryID)。
pub fn parse_session_key(key: &Value) -> (bool, Option<String>) {
    match key.as_str() {
        Some(ORPHAN_KEY) => (true, None),
        Some(text) if text.starts_with("h:") && text.chars().count() > 2 => {
            (true, Some(text[2..].to_string()))
        }
        _ => (false, None),
    }
}

fn digits(text: &str) -> Option<u32> {
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

/// 時刻の部分（HH、HH:MM、HH:MM:SS[.f]、HHMM、HHMMSS[.f]）。(時, 分, 秒, マイクロ秒)
fn parse_time_part(text: &str) -> Option<(u32, u32, u32, u32)> {
    let (main, fraction) = match text.find(['.', ',']) {
        Some(pos) => (&text[..pos], Some(&text[pos + 1..])),
        None => (text, None),
    };
    let parts: Vec<&str> = if main.contains(':') {
        main.split(':').collect()
    } else {
        match main.len() {
            2 => vec![main],
            4 => vec![&main[..2], &main[2..]],
            6 => vec![&main[..2], &main[2..4], &main[4..]],
            _ => return None,
        }
    };
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|part| part.len() != 2) {
        return None;
    }
    // 小数は秒があるときだけ
    if fraction.is_some() && parts.len() != 3 {
        return None;
    }
    let hour = digits(parts[0])?;
    let minute = parts.get(1).map_or(Some(0), |part| digits(part))?;
    let second = parts.get(2).map_or(Some(0), |part| digits(part))?;
    let micro = match fraction {
        None => 0,
        Some(frac) => {
            if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // 7 桁目以降は切り捨てる
            let kept: String = frac.chars().take(6).collect();
            digits(&kept)? * 10u32.pow(6 - kept.len() as u32)
        }
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some((hour, minute, second, micro))
}

/// UTC からのずれ（秒）。Z、+HH、+HH:MM、+HHMM、+HH:MM:SS
fn parse_offset(text: &str) -> Option<i64> {
    if text == "Z" {
        return Some(0);
    }
    let sign = match text.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let body = &text[1..];
    let parts: Vec<&str> = if body.contains(':') {
        body.split(':').collect()
    } else {
        match body.len() {
            2 => vec![body],
            4 => vec![&body[..2], &body[2..]],
            6 => vec![&body[..2], &body[2..4], &body[4..]],
            _ => return None,
        }
    };
    if parts.len() > 3 || parts.iter().any(|part| part.len() != 2) {
        return None;
    }
    let hour = i64::from(digits(parts[0])?);
    let minute = i64::from(parts.get(1).map_or(Some(0), |part| digits(part))?);
    let second = i64::from(parts.get(2).map_or(Some(0), |part| digits(part))?);
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(sign * (hour * 3600 + minute * 60 + second))
}

/// `datetime.fromisoformat` のうち、日付（YYYY-MM-DD、YYYYMMDD）と時刻とずれの形だけを読む。
/// ISO 週の日付（2026-W44-1）は読まない。
fn parse_iso(text: &str) -> Option<(NaiveDateTime, Option<i64>)> {
    if !text.is_ascii() {
        return None;
    }
    let bytes = text.as_bytes();
    let (year, month, day, rest_start) = if text.len() >= 10 && bytes[4] == b'-' && bytes[7] == b'-'
    {
        (
            digits(&text[0..4])?,
            digits(&text[5..7])?,
            digits(&text[8..10])?,
            10,
        )
    } else if text.len() >= 8 {
        (
            digits(&text[0..4])?,
            digits(&text[4..6])?,
            digits(&text[6..8])?,
            8,
        )
    } else {
        return None;
    };
    let date = NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)?;
    let rest = &text[rest_start..];
    if rest.is_empty() {
        return Some((date.and_hms_opt(0, 0, 0)?, None));
    }
    // 日付と時刻の区切りは 1 文字（T や空白など）
    let time_text = &rest[1..];
    if time_text.is_empty() {
        return None;
    }
    let (time_part, offset) = match time_text.find(['+', '-', 'Z']) {
        Some(pos) => (&time_text[..pos], Some(parse_offset(&time_text[pos..])?)),
        None => (time_text, None),
    };
    let (hour, minute, second, micro) = parse_time_part(time_part)?;
    let naive = date.and_hms_micro_opt(hour, minute, second, micro)?;
    Some((naive, offset))
}

/// 日時の文字列（YYYY-MM-DDTHH:MM など）を、表示の時刻帯の時刻として UTC にする。
/// `list_tracks` の `kind:"range"` と、年月（parse_month）の境目に使う。
pub fn parse_local_input(text: &Value, zone_name: &str) -> Option<DateTime<Utc>> {
    let (naive, offset) = parse_iso(text.as_str()?)?;
    if let Some(seconds) = offset {
        let utc = naive.checked_sub_signed(TimeDelta::try_seconds(seconds)?)?;
        return Some(DateTime::from_naive_utc_and_offset(utc, Utc));
    }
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

/// 画面の年月（YYYY-MM）を、表示の時刻帯でその月の初めと翌月の初めの UTC にする。
pub fn parse_month(text: &Value, zone_name: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let text = text.as_str()?;
    let bytes = text.as_bytes();
    if text.len() != 7 || !text.is_ascii() || bytes[4] != b'-' {
        return None;
    }
    let year = i32::try_from(digits(&text[0..4])?).ok()?;
    let month = digits(&text[5..7])?;
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)?
    };
    let to_utc = |date: NaiveDate| {
        parse_local_input(
            &Value::String(date.format("%Y-%m-%dT00:00").to_string()),
            zone_name,
        )
    };
    Some((to_utc(first)?, to_utc(next)?))
}

/// 曲の経過（M:SS、MM:SS、H:MM:SS）を秒にする。前後の空白は許す。分と秒は 0〜59（先頭の分は 0 以上）。
pub fn parse_elapsed(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    let number = |part: &str| -> Option<i64> {
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let (hours, minutes, seconds) = match parts.as_slice() {
        [m, s] => (0, number(m)?, number(s)?),
        [h, m, s] if m.len() == 2 => {
            let minutes = number(m)?;
            if minutes > 59 {
                return None;
            }
            (number(h)?, minutes, number(s)?)
        }
        _ => return None,
    };
    if seconds > 59 || parts.last().is_some_and(|s| s.len() != 2) {
        return None;
    }
    Some(hours * 3600 + minutes * 60 + seconds)
}

/// 経過をずらす量（+0:30、-15、＋1:00 など）を秒にする。先頭に + か - が要る（全角も受ける）。
/// 符号の後ろは M:SS、H:MM:SS か、秒だけの数字（4 桁まで）。0 は受けない。
pub fn parse_shift(text: &str) -> Option<i64> {
    let text = text.trim();
    let mut chars = text.chars();
    let sign = match chars.next()? {
        '+' | '＋' => 1,
        '-' | '－' | '−' => -1,
        _ => return None,
    };
    let rest = chars.as_str().trim();
    let seconds = if !rest.is_empty() && rest.len() <= 4 && rest.bytes().all(|b| b.is_ascii_digit())
    {
        rest.parse().ok()?
    } else {
        parse_elapsed(rest)?
    };
    (seconds > 0).then_some(sign * seconds)
}

/// `os.path.splitext(path)[1]` が空でないか
pub(super) fn has_extension(path: &str) -> bool {
    let separator = path.rfind(['\u{5c}', '/']);
    let Some(dot) = path.rfind('.') else {
        return false;
    };
    let start = separator.map_or(0, |pos| pos + 1);
    if dot < start {
        return false;
    }
    // ファイル名の先頭のピリオドだけの名前（.bashrc など）は拡張子ではない
    path[start..dot].chars().any(|c| c != '.')
}

/// `int | float` の値（bool は除く）
pub(super) fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

/// `_int_or_none`：整数と、有限の float（丸める。Python の round は偶数丸め）
pub(super) fn int_or_none(value: Option<&Value>) -> Option<i64> {
    let Value::Number(number) = value? else {
        return None;
    };
    if let Some(int) = number.as_i64() {
        return Some(int);
    }
    let float = number.as_f64().filter(|f| f.is_finite())?;
    let rounded = float.round_ties_even();
    if rounded.abs() < 9.0e18 {
        Some(rounded as i64)
    } else {
        None
    }
}
