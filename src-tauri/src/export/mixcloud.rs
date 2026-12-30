//! Mixcloud 向けの出力（CUE シート）。

use chrono::Timelike;

use crate::export::common::{
    build_entries, load_time_warning, make_file_name, split_negative, ExportError, ExportRequest,
    ExportResult,
};
use crate::model::display_title;
use crate::timing::{format_offset, start_time, to_local};

/// CUE の TRACK 番号の上限
const CUE_MAX_TRACKS: usize = 99;

/// Python の `str.splitlines()` が行の区切りとする文字（`\r\n` は 1 つの区切り）
fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | '\u{1c}'
            ..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// Python の `str.splitlines()`（区切りは残さない。末尾の区切りの後に空の行は作らない）。
fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !is_line_break(c) {
            continue;
        }
        lines.push(&text[start..i]);
        start = i + c.len_utf8();
        if c == '\u{d}' {
            if let Some(&(j, '\u{a}')) = chars.peek() {
                chars.next();
                start = j + 1;
            }
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// CUE の引用符の中に入れる値。CUE にエスケープはないので " は ' にし、改行は空白にする。
fn value(text: &str) -> String {
    splitlines(&text.replace('"', "'")).join(" ")
}

/// ファイル名に使えない文字を `_` にする（Python の `[\/:*?"<>|]`。バックスラッシュは含まない）
fn sanitize_file_name(text: &str) -> String {
    text.chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

pub fn render_mixcloud_cue(request: &ExportRequest) -> Result<ExportResult, ExportError> {
    let all_entries = build_entries(request)?;
    let (entries, mut warnings) = split_negative(all_entries.clone());
    warnings.extend(load_time_warning(request));

    let base_start = start_time(
        request.tracks[request.base_index].created_at_utc,
        request.played_time.seconds,
    );
    let base_local = to_local(base_start, request.zone_name);
    // AM/PM はロケールに依存しないよう自前で付ける
    let meridiem = if base_local.hour() < 12 { "AM" } else { "PM" };
    let hour12 = match base_local.hour() % 12 {
        0 => 12,
        h => h,
    };
    let rem_date = format!(
        "{} {hour12:02}:{} {meridiem}",
        base_local.format("%Y-%m-%d"),
        base_local.format("%M")
    );

    let first_local = to_local(all_entries[0].start_utc, request.zone_name);
    let title = match request.title {
        Some(title) => title.to_string(),
        None => format!("Setlist {}", first_local.format("%Y-%m-%d")),
    };
    let wav_name = sanitize_file_name(&title) + ".wav";

    let mut lines = vec![
        format!("REM DATE {rem_date}"),
        "REM RECORDED_BY \"mixliner\"".to_string(),
        format!("TITLE \"{}\"", value(&title)),
        format!("PERFORMER \"{}\"", value(request.dj_name)),
        format!("FILE \"{}\" WAVE", value(&wav_name)),
    ];
    if entries.len() > CUE_MAX_TRACKS {
        warnings.push(format!(
            "CUE の上限の {CUE_MAX_TRACKS} 曲を超えています（{} 曲）。",
            entries.len()
        ));
    }
    for (i, e) in entries.iter().enumerate() {
        let number = i + 1;
        // 0:00 以降の曲だけなので 0 以上
        let total = e.offset_sec.floor() as i64;
        let (minutes, seconds) = (total.div_euclid(60), total.rem_euclid(60));
        lines.push(format!("\tTRACK {number:02} AUDIO"));
        lines.push(format!("\t\tTITLE \"{}\"", value(&display_title(e.track))));
        lines.push(format!(
            "\t\tPERFORMER \"{}\"",
            value(e.track.artist.as_deref().unwrap_or(""))
        ));
        // CUE は、ファイルの最初の INDEX を 00:00:00 にする決まり。最初の曲が後から始まるなら、
        // 曲の前の間（INDEX 00）を 0:00 に置く
        if i == 0 && total > 0 {
            lines.push("\t\tINDEX 00 00:00:00".to_string());
            warnings.push(format!(
                "最初の曲が {} からなので、曲の前の間として「INDEX 00 00:00:00」を足しました（CUE は 0:00 から始める決まりのため）。",
                format_offset(e.offset_sec, false)
            ));
        }
        lines.push(format!("\t\tINDEX 01 {minutes:02}:{seconds:02}:00"));
    }
    Ok(ExportResult {
        text: lines.join("\u{a}") + "\u{a}",
        warnings,
        file_name: make_file_name(request, "cue", "-mixcloud")?,
        encoding: "utf-8",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_matches_python() {
        // 期待値は Python の str.splitlines()
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("a"), ["a"]);
        assert_eq!(splitlines("a\n"), ["a"]);
        assert_eq!(splitlines("\n"), [""]);
        assert_eq!(splitlines("a\r\nb\rc\nd"), ["a", "b", "c", "d"]);
        assert_eq!(splitlines("a\n\nb"), ["a", "", "b"]);
        assert_eq!(
            splitlines("a\u{b}b\u{c}c\u{1c}d\u{85}e\u{2028}f\u{2029}g"),
            ["a", "b", "c", "d", "e", "f", "g"]
        );
        assert_eq!(splitlines("\r\r\n"), ["", ""]);
    }

    #[test]
    fn value_replaces_quotes_and_newlines() {
        assert_eq!(value("A \"q\"\nB"), "A 'q' B");
        assert_eq!(value("a\n"), "a");
        assert_eq!(value(""), "");
    }

    #[test]
    fn file_name_keeps_backslash() {
        assert_eq!(sanitize_file_name("a/b:c\"d\\e"), "a_b_c_d\\e");
    }
}
