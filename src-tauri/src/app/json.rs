//! 画面へ返す JSON を作る関数。

use chrono::{DateTime, Datelike, Utc};
use serde_json::{json, Map, Value};

use super::input::session_key;
use crate::keys::format_key;
use crate::model::{display_title, PlayedTime, PlayedTrack, Session};
use crate::timing::{format_clock, start_time, to_local};

const WEEKDAYS: &str = "月火水木金土日";

/// Python の bridge の sanitize：非有限数は null、整数値の float は整数にする。
pub fn sanitize(value: Value) -> Value {
    match value {
        Value::Number(number) if number.is_f64() => match number.as_f64() {
            Some(float) if float.is_finite() => {
                if float.fract() == 0.0 && float.abs() < 9.0e18 {
                    Value::from(float as i64)
                } else {
                    Value::Number(number)
                }
            }
            _ => Value::Null,
        },
        Value::Array(items) => Value::Array(items.into_iter().map(sanitize).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, sanitize(item)))
                .collect(),
        ),
        other => other,
    }
}

/// `int(value.timestamp() * 1000)`（float の計算まで Python と同じ）
fn epoch_ms(value: DateTime<Utc>) -> i64 {
    (value.timestamp_micros() as f64 / 1e6 * 1000.0) as i64
}

pub(super) fn json_strings(items: &[String]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

pub(super) fn widths_json(widths: &[(String, i64)]) -> Value {
    let mut map = Map::new();
    for (id, width) in widths {
        map.insert(id.clone(), Value::from(*width));
    }
    Value::Object(map)
}

pub(super) fn played_time_json(played: PlayedTime) -> Value {
    json!({"seconds": played.seconds, "source": played.source.as_str()})
}

/// テンプレートの一覧を見出しごとに分けたもの
pub(super) fn template_groups_json(groups: &[(String, Vec<String>)]) -> Value {
    Value::Array(
        groups
            .iter()
            .map(|(label, names)| json!({"label": label, "names": names}))
            .collect(),
    )
}

pub(super) fn rejected_json(rejected: &[(String, String)]) -> Value {
    Value::Array(
        rejected
            .iter()
            .map(|(name, reason)| json!({"name": name, "reason": reason}))
            .collect(),
    )
}

// ---- 画面へ渡す形 ----

pub(super) fn session_json(session: &Session, played: PlayedTime, zone: &str) -> Value {
    let first = to_local(start_time(session.first_utc, played.seconds), zone);
    let last = to_local(session.last_utc, zone);
    let label = if session.history_id.is_none() {
        "（履歴プレイリストなし）".to_string()
    } else {
        match session.name.as_deref() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => "（名前のない履歴）".to_string(),
        }
    };
    let weekday = WEEKDAYS
        .chars()
        .nth(first.weekday().num_days_from_monday() as usize)
        .unwrap_or(' ');
    json!({
        "key": session_key(session.history_id.as_deref()),
        "label": label,
        "date": format!("{}（{weekday}）", first.format("%Y-%m-%d")),
        "timeRange": format!("{}–{}", first.format("%H:%M"), last.format("%H:%M")),
        "count": session.track_count,
        "firstMs": epoch_ms(session.first_utc),
        "lastMs": epoch_ms(session.last_utc),
    })
}

pub(super) fn track_json(
    track: &PlayedTrack,
    previous: Option<&PlayedTrack>,
    played: PlayedTime,
    zone: &str,
    key_notation: &str,
) -> Value {
    let start = start_time(track.created_at_utc, played.seconds);
    let local = to_local(start, zone);
    // timedelta.total_seconds() と同じく、マイクロ秒を 1e6 で割る
    let gap = previous.and_then(|previous| {
        (track.created_at_utc - previous.created_at_utc)
            .num_microseconds()
            .map(|micros| micros as f64 / 1e6)
    });
    json!({
        "id": track.song_history_id,
        "date": local.format("%Y-%m-%d").to_string(),
        "clock": format_clock(start, zone),
        "startMs": epoch_ms(start),
        "gapSec": gap,
        "lengthSec": track.length_seconds.filter(|n| n.is_finite() && *n > 0.0),
        "title": display_title(track),
        "artist": track.artist,
        "album": track.album,
        "genre": track.genre,
        "bpm": track.bpm,
        // 設定の表記にそろえる。読めないキーは元の値のまま。キーが無ければ null
        "key": track.key.as_deref().map(|key| format_key(Some(key), key_notation)),
        "spotify": track.spotify_track_id.is_some(),
        "unknown": track.title.is_none() && track.spotify_track_id.is_none(),
    })
}
