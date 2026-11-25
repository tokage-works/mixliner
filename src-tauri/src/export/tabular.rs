//! CSV と JSON（検証用に全項目を残す形式）。
//!
//! CSV は Python の `csv.writer`（既定の excel 方言、行末 CRLF）、JSON は
//! `json.dumps(data, indent=2, ensure_ascii=False)` と同じ文字列を手で作る。

use crate::export::common::{
    build_entries, make_file_name, py_float_repr, py_format_g, py_round3, Entry, ExportError,
    ExportRequest, ExportResult,
};
use crate::jscompat::py_strip;
use crate::timing::{format_local, format_utc, start_time};

pub const CSV_COLUMNS: [&str; 16] = [
    "index",
    "start_local",
    "start_utc",
    "created_at_utc",
    "played_time_sec",
    "offset_sec",
    "title",
    "artist",
    "album",
    "genre",
    "bpm",
    "key",
    "song_history_id",
    "content_id",
    "history_id",
    "spotify_track_id",
];

/// 1 曲分の値（数値は数値、なしは None）。機械向けなので display_title ではなく生の値。
struct Record<'a> {
    index: usize,
    start_local: String,
    start_utc: String,
    created_at_utc: String,
    played_time_sec: i64,
    offset_sec: f64,
    entry: &'a Entry<'a>,
}

fn record<'a>(entry: &'a Entry<'a>, request: &ExportRequest) -> Record<'a> {
    Record {
        index: entry.index,
        start_local: format_local(entry.start_utc, request.zone_name),
        start_utc: format_utc(entry.start_utc),
        created_at_utc: format_utc(entry.track.created_at_utc),
        played_time_sec: request.played_time.seconds,
        offset_sec: py_round3(entry.offset_sec),
        entry,
    }
}

/// CSV のセル（None は空、offset_sec は小数 3 桁、bpm は `g`）
fn csv_cell(name: &str, rec: &Record) -> String {
    let t = rec.entry.track;
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    match name {
        "index" => rec.index.to_string(),
        "start_local" => rec.start_local.clone(),
        "start_utc" => rec.start_utc.clone(),
        "created_at_utc" => rec.created_at_utc.clone(),
        "played_time_sec" => rec.played_time_sec.to_string(),
        "offset_sec" => format!("{:.3}", rec.offset_sec),
        "title" => text(&t.title),
        "artist" => text(&t.artist),
        "album" => text(&t.album),
        "genre" => text(&t.genre),
        "bpm" => t.bpm.map(py_format_g).unwrap_or_default(),
        "key" => text(&t.key),
        "song_history_id" => t.song_history_id.clone(),
        "content_id" => text(&t.content_id),
        "history_id" => text(&t.history_id),
        "spotify_track_id" => text(&t.spotify_track_id),
        _ => String::new(),
    }
}

/// `csv.writer` の引用の規則（QUOTE_MINIMAL）。区切り、引用符、行末の文字を含むときだけ " で囲み、
/// 中の " は二重にする。
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\u{d}', '\u{a}']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn csv_row(cells: &[String]) -> String {
    let fields: Vec<String> = cells.iter().map(|c| csv_field(c)).collect();
    fields.join(",") + "\u{d}\u{a}"
}

pub fn render_csv(request: &ExportRequest) -> Result<ExportResult, ExportError> {
    let entries = build_entries(request)?;
    let mut text = csv_row(&CSV_COLUMNS.map(String::from));
    for e in &entries {
        let rec = record(e, request);
        let cells: Vec<String> = CSV_COLUMNS.iter().map(|c| csv_cell(c, &rec)).collect();
        text += &csv_row(&cells);
    }
    Ok(ExportResult {
        text,
        warnings: Vec::new(),
        file_name: make_file_name(request, "csv", "")?,
        encoding: "utf-8-sig",
    })
}

// ---- JSON ----

/// JSON の値。`json.dumps` が出す書式にそろえるために、必要な型だけを持つ。
enum Json {
    Null,
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

fn opt_str(value: &Option<String>) -> Json {
    value.clone().map_or(Json::Null, Json::Str)
}

/// `json.dumps(..., ensure_ascii=False)` の文字列。制御文字だけをエスケープする。
fn json_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\u{a}' => out.push_str("\\n"),
            '\u{d}' => out.push_str("\\r"),
            '\u{9}' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `json.dumps` の float（`float.__repr__`。NaN と無限大は JS の名前）
fn json_float(x: f64) -> String {
    if x.is_nan() {
        "NaN".to_string()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        py_float_repr(x)
    }
}

/// `indent=2` の書式で書く。空の配列と辞書は `[]` と `{}`。
fn write_json(value: &Json, level: usize, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Int(n) => out.push_str(&n.to_string()),
        Json::Float(x) => out.push_str(&json_float(*x)),
        Json::Str(text) => json_string(text, out),
        Json::List(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('\u{a}');
                out.push_str(&" ".repeat((level + 1) * 2));
                write_json(item, level + 1, out);
            }
            out.push('\u{a}');
            out.push_str(&" ".repeat(level * 2));
            out.push(']');
        }
        Json::Object(fields) => {
            if fields.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (key, item)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('\u{a}');
                out.push_str(&" ".repeat((level + 1) * 2));
                json_string(key, out);
                out.push_str(": ");
                write_json(item, level + 1, out);
            }
            out.push('\u{a}');
            out.push_str(&" ".repeat(level * 2));
            out.push('}');
        }
    }
}

/// 曲の終わり（end_utc）。履歴上の次の曲の開始時刻で、start_utc と同じく
/// `created_at - played_time` で求め、同じ書式にする。次の曲が無ければ None。
///
/// `next_created_at` が無いとき（書き出す曲しか知らないとき）は、書き出す曲の並びの中の次の曲を使う。
fn end_utc(entries: &[Entry], position: usize, request: &ExportRequest) -> Option<String> {
    match request.next_created_at {
        Some(next) => next
            .get(position)
            .copied()
            .flatten()
            .map(|created_at| format_utc(start_time(created_at, request.played_time.seconds))),
        None => entries
            .get(position + 1)
            .map(|next| format_utc(next.start_utc)),
    }
}

fn json_record(entry: &Entry, request: &ExportRequest, end_utc: Option<String>) -> Json {
    let rec = record(entry, request);
    let t = entry.track;
    Json::Object(vec![
        ("index", Json::Int(rec.index as i64)),
        ("start_local", Json::Str(rec.start_local.clone())),
        ("start_utc", Json::Str(rec.start_utc.clone())),
        ("end_utc", end_utc.map_or(Json::Null, Json::Str)),
        ("created_at_utc", Json::Str(rec.created_at_utc.clone())),
        ("played_time_sec", Json::Int(rec.played_time_sec)),
        ("offset_sec", Json::Float(rec.offset_sec)),
        ("title", opt_str(&t.title)),
        ("artist", opt_str(&t.artist)),
        ("album", opt_str(&t.album)),
        ("genre", opt_str(&t.genre)),
        ("bpm", t.bpm.map_or(Json::Null, Json::Float)),
        ("key", opt_str(&t.key)),
        ("song_history_id", Json::Str(t.song_history_id.clone())),
        ("content_id", opt_str(&t.content_id)),
        ("history_id", opt_str(&t.history_id)),
        ("spotify_track_id", opt_str(&t.spotify_track_id)),
        (
            "encrypted_fields",
            Json::List(t.encrypted_fields.iter().cloned().map(Json::Str).collect()),
        ),
        ("track_no", t.track_no.map_or(Json::Null, Json::Int)),
        (
            "length_seconds",
            // Python 版は DB の値をそのまま出す（整数なら 415、実数なら 415.0）
            match t.length_seconds {
                None => Json::Null,
                Some(v) if t.length_is_integer => Json::Int(v as i64),
                Some(v) => Json::Float(v),
            },
        ),
    ])
}

pub fn render_json(request: &ExportRequest) -> Result<ExportResult, ExportError> {
    let entries = build_entries(request)?;
    let base = &request.tracks[request.base_index];
    let tracks: Vec<Json> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| json_record(e, request, end_utc(&entries, i, request)))
        .collect();
    // 前後の空白を除いて空なら null
    let dj_name = py_strip(request.dj_name);
    let dj_name = if dj_name.is_empty() {
        Json::Null
    } else {
        Json::Str(dj_name.to_string())
    };
    let data = Json::Object(vec![
        (
            "meta",
            Json::Object(vec![
                ("tool", Json::Str("rekordbox-setlist-recorder".to_string())),
                ("tool_version", Json::Str(request.tool_version.to_string())),
                (
                    "exported_at_utc",
                    Json::Str(format_utc(request.exported_at_utc)),
                ),
                ("time_zone", Json::Str(request.zone_name.to_string())),
                ("played_time_sec", Json::Int(request.played_time.seconds)),
                (
                    "played_time_source",
                    Json::Str(request.played_time.source.as_str().to_string()),
                ),
                (
                    "base_song_history_id",
                    Json::Str(base.song_history_id.clone()),
                ),
                (
                    "start_formula",
                    Json::Str("created_at - played_time".to_string()),
                ),
                ("dj_name", dj_name),
            ]),
        ),
        ("tracks", Json::List(tracks)),
    ]);
    let mut text = String::new();
    write_json(&data, 0, &mut text);
    text.push('\u{a}');
    Ok(ExportResult {
        text,
        warnings: Vec::new(),
        file_name: make_file_name(request, "json", "")?,
        encoding: "utf-8",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_field_quoting_matches_python() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field(""), "");
        assert_eq!(csv_field(" a "), " a ");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_field("a\nb"), "\"a\nb\"");
        assert_eq!(csv_field("a\rb"), "\"a\rb\"");
        // タブなどの制御文字は引用しない
        assert_eq!(csv_field("a\tb"), "a\tb");
    }

    #[test]
    fn json_string_escapes_like_python() {
        let mut out = String::new();
        json_string("a\"b\\c\n\r\t\u{8}\u{c}\u{1}\u{1f}\u{7f}あ", &mut out);
        assert_eq!(out, "\"a\\\"b\\\\c\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}あ\"");
    }

    #[test]
    fn json_layout_matches_python_indent() {
        let value = Json::Object(vec![
            ("a", Json::List(vec![])),
            ("b", Json::Object(vec![])),
            ("c", Json::List(vec![Json::Int(1), Json::Float(2.0)])),
            ("d", Json::Null),
        ]);
        let mut out = String::new();
        write_json(&value, 0, &mut out);
        assert_eq!(
            out,
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    2.0\n  ],\n  \"d\": null\n}"
        );
    }
}
