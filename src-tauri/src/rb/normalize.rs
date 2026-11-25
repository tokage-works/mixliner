//! DB の生の値を曲の項目に整える。
//!
//! SQLite の値は動的型。Python 版は `isinstance` で型を見て分けているので、
//! ここでは `SqlValue`（Null / Integer / Real / Text / Blob）で同じ分岐をする。

use std::sync::OnceLock;

use regex::Regex;
use rusqlite::types::ValueRef;

use crate::jscompat::js_number_to_string;

/// SQLite の値。文字列は Python 版の `errors="replace"` と同じく、不正な UTF-8 を置換文字にする。
#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    /// 中身は使わない。長さだけ持つ
    Blob(usize),
}

impl SqlValue {
    pub fn from_ref(value: ValueRef<'_>) -> SqlValue {
        match value {
            ValueRef::Null => SqlValue::Null,
            ValueRef::Integer(i) => SqlValue::Integer(i),
            ValueRef::Real(r) => SqlValue::Real(r),
            ValueRef::Text(bytes) => SqlValue::Text(String::from_utf8_lossy(bytes).into_owned()),
            ValueRef::Blob(bytes) => SqlValue::Blob(bytes.len()),
        }
    }

    /// 文字列のときだけ中身を返す
    pub fn as_text(&self) -> Option<&str> {
        match self {
            SqlValue::Text(text) => Some(text),
            _ => None,
        }
    }

    /// 整数のときだけ返す（Python の `isinstance(v, int)`。実数は含めない）
    pub fn as_integer(&self) -> Option<i64> {
        match self {
            SqlValue::Integer(i) => Some(*i),
            _ => None,
        }
    }

    /// 数値（整数か実数）なら f64 にして返す（JS の `typeof v === 'number'` に相当）
    pub fn as_number(&self) -> Option<f64> {
        match self {
            SqlValue::Integer(i) => Some(*i as f64),
            SqlValue::Real(r) => Some(*r),
            _ => None,
        }
    }
}

/// `$A7:v1:` のような暗号化された値の先頭
fn encrypted_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 固定の正規表現なので、コンパイルは失敗しない
    RE.get_or_init(|| Regex::new(r"^[$]A[0-9]+:v[0-9]+:").expect("固定の正規表現"))
}

fn spotify_track_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 固定の正規表現なので、コンパイルは失敗しない
    RE.get_or_init(|| Regex::new(r"^spotify:track:([A-Za-z0-9]{22})$").expect("固定の正規表現"))
}

/// 空文字は None、数値は文字列にする。それ以外（NULL、BLOB）は None。
pub fn text_or_null(value: &SqlValue) -> Option<String> {
    let text = match value {
        SqlValue::Text(text) => text.clone(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(r) => js_number_to_string(*r),
        SqlValue::Null | SqlValue::Blob(_) => return None,
    };
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// `$A7:` 形式の値は読めないものとして None にする。
fn plain_text(value: &SqlValue) -> Option<String> {
    text_or_null(value).filter(|text| !encrypted_regex().is_match(text))
}

/// BPM は 100 倍で入っている。0 以下と数値でない値は None。
pub fn normalize_bpm(value: &SqlValue) -> Option<f64> {
    value
        .as_number()
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|n| n / 100.0)
}

/// 長さ（秒）。有限の数値だけ。
pub fn normalize_length(value: &SqlValue) -> Option<f64> {
    value.as_number().filter(|n| n.is_finite())
}

/// djmdContent から読んだ値
#[derive(Debug, Clone, PartialEq)]
pub struct ContentValues {
    pub title: SqlValue,
    pub bpm: SqlValue,
    pub length: SqlValue,
    pub folder_path: SqlValue,
    pub release_date: SqlValue,
}

/// 1 行ぶんの生の値
#[derive(Debug, Clone, PartialEq)]
pub struct TrackSource {
    pub rowid: i64,
    pub entry_id: String,
    pub content_id: Option<String>,
    /// djmdContent の行が見つからなければ None
    pub content: Option<ContentValues>,
    pub created_at: SqlValue,
    pub artist: SqlValue,
    pub album: SqlValue,
    pub key: SqlValue,
    pub genre: SqlValue,
    pub label: SqlValue,
}

/// 整えた曲の項目
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub rowid: i64,
    pub entry_id: String,
    pub content_id: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub key: Option<String>,
    pub bpm: Option<f64>,
    pub length_seconds: Option<f64>,
    /// DB の長さが整数だったか（model::PlayedTrack の同名の項目を参照）
    pub length_is_integer: bool,
    pub genre: Option<String>,
    pub label: Option<String>,
    pub played_at: Option<String>,
    /// 読めなかった項目（title / artist / album）
    pub encrypted_fields: Vec<String>,
    pub spotify_track_id: Option<String>,
    pub release_date: Option<String>,
}

pub fn build_track(src: &TrackSource) -> Track {
    let mut encrypted_fields: Vec<String> = Vec::new();
    let mut guarded = |field: &str, value: &SqlValue| -> Option<String> {
        let text = text_or_null(value)?;
        if encrypted_regex().is_match(&text) {
            encrypted_fields.push(field.to_string());
            return None;
        }
        Some(text)
    };
    let content = src.content.as_ref();
    let title = content.and_then(|c| guarded("title", &c.title));
    let artist = guarded("artist", &src.artist);
    let album = guarded("album", &src.album);
    let spotify_track_id = content
        .and_then(|c| text_or_null(&c.folder_path))
        .and_then(|folder| {
            spotify_track_regex()
                .captures(&folder)
                .map(|caps| caps[1].to_string())
        });
    Track {
        rowid: src.rowid,
        entry_id: src.entry_id.clone(),
        content_id: src.content_id.clone(),
        title,
        artist,
        album,
        key: text_or_null(&src.key),
        bpm: content.and_then(|c| normalize_bpm(&c.bpm)),
        length_seconds: content.and_then(|c| normalize_length(&c.length)),
        length_is_integer: content.is_some_and(|c| matches!(c.length, SqlValue::Integer(_))),
        genre: text_or_null(&src.genre),
        label: text_or_null(&src.label),
        played_at: text_or_null(&src.created_at),
        encrypted_fields,
        spotify_track_id,
        release_date: content.and_then(|c| plain_text(&c.release_date)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> SqlValue {
        SqlValue::Text(s.to_string())
    }

    #[test]
    fn text_or_null_matches_python() {
        assert_eq!(text_or_null(&SqlValue::Null), None);
        assert_eq!(text_or_null(&text("")), None);
        assert_eq!(text_or_null(&text("x")), Some("x".to_string()));
        assert_eq!(text_or_null(&SqlValue::Integer(0)), Some("0".to_string()));
        assert_eq!(
            text_or_null(&SqlValue::Integer(-12)),
            Some("-12".to_string())
        );
        assert_eq!(text_or_null(&SqlValue::Real(1.0)), Some("1".to_string()));
        assert_eq!(text_or_null(&SqlValue::Real(1.5)), Some("1.5".to_string()));
        assert_eq!(
            text_or_null(&SqlValue::Real(1e16)),
            Some("10000000000000000".to_string())
        );
        assert_eq!(
            text_or_null(&SqlValue::Real(1e21)),
            Some("1e+21".to_string())
        );
        assert_eq!(text_or_null(&SqlValue::Blob(3)), None);
    }

    #[test]
    fn bpm_and_length() {
        assert_eq!(normalize_bpm(&SqlValue::Integer(12450)), Some(124.5));
        assert_eq!(normalize_bpm(&SqlValue::Integer(0)), None);
        assert_eq!(normalize_bpm(&SqlValue::Integer(-5)), None);
        assert_eq!(normalize_bpm(&SqlValue::Real(13200.0)), Some(132.0));
        assert_eq!(normalize_bpm(&SqlValue::Real(f64::INFINITY)), None);
        assert_eq!(normalize_bpm(&text("12450")), None);
        assert_eq!(normalize_bpm(&SqlValue::Null), None);
        assert_eq!(normalize_length(&SqlValue::Integer(415)), Some(415.0));
        assert_eq!(normalize_length(&SqlValue::Integer(0)), Some(0.0));
        assert_eq!(normalize_length(&SqlValue::Real(f64::INFINITY)), None);
        assert_eq!(normalize_length(&text("1")), None);
    }

    #[test]
    fn plain_text_drops_encrypted() {
        assert_eq!(plain_text(&text("$A7:v1:AAAA:BB")), None);
        assert_eq!(plain_text(&text("$A7:v1")), Some("$A7:v1".to_string()));
        assert_eq!(plain_text(&text("x$A7:v1:")), Some("x$A7:v1:".to_string()));
        assert_eq!(
            plain_text(&text("2020-01-02")),
            Some("2020-01-02".to_string())
        );
    }

    fn source() -> TrackSource {
        TrackSource {
            rowid: 7,
            entry_id: "e".to_string(),
            content_id: Some("c".to_string()),
            content: Some(ContentValues {
                title: text("$A7:v1:AAAA:BB"),
                bpm: SqlValue::Integer(12000),
                length: SqlValue::Integer(236),
                folder_path: text("spotify:track:7gDB5zDY7IxNmRfrJ9KR8J"),
                release_date: text("$A1:v2:x"),
            }),
            created_at: text("2026-11-01 00:00:00.000 +00:00"),
            artist: text("$A7:v1:AAAA:BB"),
            album: SqlValue::Integer(5),
            key: SqlValue::Null,
            genre: text(""),
            label: text("L"),
        }
    }

    #[test]
    fn build_track_collects_encrypted_fields() {
        let track = build_track(&source());
        assert_eq!(track.title, None);
        assert_eq!(track.artist, None);
        assert_eq!(track.album, Some("5".to_string()));
        assert_eq!(
            track.encrypted_fields,
            vec!["title".to_string(), "artist".to_string()]
        );
        assert_eq!(
            track.spotify_track_id.as_deref(),
            Some("7gDB5zDY7IxNmRfrJ9KR8J")
        );
        assert_eq!(track.release_date, None);
        assert_eq!(track.bpm, Some(120.0));
        assert_eq!(track.length_seconds, Some(236.0));
        assert_eq!(track.genre, None);
        assert_eq!(track.label.as_deref(), Some("L"));
        assert_eq!(
            track.played_at.as_deref(),
            Some("2026-11-01 00:00:00.000 +00:00")
        );
    }

    #[test]
    fn spotify_id_needs_exact_22_chars() {
        let folders = [
            "spotify:track:short",
            "spotify:track:7gDB5zDY7IxNmRfrJ9KR8JX",
            "x spotify:track:7gDB5zDY7IxNmRfrJ9KR8J",
        ];
        for folder in folders {
            let mut src = source();
            if let Some(content) = src.content.as_mut() {
                content.folder_path = text(folder);
            }
            assert_eq!(build_track(&src).spotify_track_id, None, "{folder}");
        }
    }

    #[test]
    fn build_track_without_content() {
        let mut src = source();
        src.content = None;
        let track = build_track(&src);
        assert_eq!(track.title, None);
        assert_eq!(track.bpm, None);
        assert_eq!(track.spotify_track_id, None);
        assert_eq!(track.encrypted_fields, vec!["artist".to_string()]);
    }

    #[test]
    fn invalid_utf8_is_replaced_like_python() {
        // Python の bytes.decode("utf-8", errors="replace") の結果（実行して確かめた値）
        let cases: &[(&[u8], &str)] = &[
            (&[0x41, 0xe3, 0xff, 0x42], "A\u{fffd}\u{fffd}B"),
            (&[0xe3, 0x81], "\u{fffd}"),
            (&[0xf0, 0x9f, 0x98], "\u{fffd}"),
            (&[0xc0, 0xaf], "\u{fffd}\u{fffd}"),
            (&[0xed, 0xa0, 0x80], "\u{fffd}\u{fffd}\u{fffd}"),
            (&[0xff, 0xfe], "\u{fffd}\u{fffd}"),
            (b"ok", "ok"),
        ];
        for (raw, expected) in cases {
            let value = SqlValue::from_ref(ValueRef::Text(raw));
            assert_eq!(value, SqlValue::Text((*expected).to_string()), "{raw:?}");
        }
    }
}
