//! 出力形式ごとの整形（純粋関数。ファイルや DB には触れない）。

pub mod common;
pub mod entities;
pub mod html;
pub mod mixcloud;
pub mod rewind_image;
pub mod tabular;
pub mod template_ai;
pub mod tracklist;
pub mod youtube;

pub use common::{
    validate, ArtworkLoader, ExportError, ExportRequest, ExportResult, FormatSpec, Layout,
};
pub use html::{
    parse_template_meta, render_html, template_group, template_problem, TemplateMeta,
    MAX_TEMPLATE_BYTES, TEMPLATE_GROUP_MAX,
};
pub use mixcloud::render_mixcloud_cue;
pub use tabular::{render_csv, render_json};
pub use tracklist::render_tracklist;
pub use youtube::render_youtube;

/// 出力形式の一覧
pub const FORMATS: &[FormatSpec] = &[
    FormatSpec {
        id: "youtube",
        label: "YouTube タイムスタンプ",
        extension: "txt",
    },
    FormatSpec {
        id: "mixcloud_cue",
        label: "Mixcloud CUE",
        extension: "cue",
    },
    FormatSpec {
        id: "csv",
        label: "CSV",
        extension: "csv",
    },
    FormatSpec {
        id: "json",
        label: "JSON",
        extension: "json",
    },
    FormatSpec {
        id: "html",
        label: "HTML セトリ",
        extension: "html",
    },
    FormatSpec {
        id: "tracklist",
        label: "曲名・アーティスト・アルバム",
        extension: "txt",
    },
];

pub fn format_spec(id: &str) -> Option<&'static FormatSpec> {
    FORMATS.iter().find(|spec| spec.id == id)
}

pub fn render(
    format_id: &str,
    request: &ExportRequest,
    template_text: Option<&str>,
) -> Result<ExportResult, ExportError> {
    if format_spec(format_id).is_none() {
        return Err(ExportError(format!("未対応の形式です: {format_id}")));
    }
    validate(request)?;
    let mut result = match format_id {
        "youtube" => render_youtube(request),
        "mixcloud_cue" => render_mixcloud_cue(request),
        "csv" => render_csv(request),
        "json" => render_json(request),
        "html" => render_html(request, template_text),
        "tracklist" => render_tracklist(request),
        _ => Err(ExportError(format!("未対応の形式です: {format_id}"))),
    }?;
    result.warnings.extend(request.played_time.warning());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use chrono::{DateTime, TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::model::{PlayedTime, PlayedTimeSource, PlayedTrack};

    /// 先頭曲の開始（created_at は +15 秒）
    fn base() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 1, 3, 0, 0).unwrap()
    }

    fn make_track(n: usize, offset_sec: f64) -> PlayedTrack {
        let created = base() + TimeDelta::milliseconds((offset_sec * 1000.0).round() as i64);
        let mut t = PlayedTrack::minimal(&format!("sh{n}"), created);
        t.rowid = n as i64;
        t.history_id = Some("h1".to_string());
        t.track_no = Some(n as i64);
        t.content_id = Some(format!("c{n}"));
        t.title = Some(format!("曲{n}"));
        t.artist = Some(format!("Artist{n}"));
        t
    }

    fn make_request(tracks: &[PlayedTrack]) -> ExportRequest<'_> {
        ExportRequest::new(
            tracks,
            PlayedTime {
                seconds: 15,
                source: PlayedTimeSource::SettingsFile,
            },
            "Asia/Tokyo",
            Utc.with_ymd_and_hms(2026, 11, 7, 0, 0, 0).unwrap(),
            "0.1.0",
        )
    }

    /// created_at は 15 秒後、以降 step 秒おき（開始時刻は 0, step, ...）
    fn spaced(n: usize, step: f64) -> Vec<PlayedTrack> {
        (0..n)
            .map(|i| make_track(i + 1, 15.0 + i as f64 * step))
            .collect()
    }

    fn lines(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    fn ok(format_id: &str, req: &ExportRequest, template: Option<&str>) -> ExportResult {
        render(format_id, req, template).unwrap()
    }

    fn err(format_id: &str, req: &ExportRequest, template: Option<&str>) -> String {
        render(format_id, req, template).unwrap_err().0
    }

    /// csv.reader と同じ読み方（引用符の中の改行と "" に対応）
    fn parse_csv(text: &str) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        let mut row: Vec<String> = Vec::new();
        let mut cell = String::new();
        let mut quoted = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (quoted, c) {
                (true, '"') => {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        cell.push('"');
                    } else {
                        quoted = false;
                    }
                }
                (true, c) => cell.push(c),
                (false, '"') => quoted = true,
                (false, ',') => row.push(std::mem::take(&mut cell)),
                (false, '\r') => {}
                (false, '\n') => {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                (false, c) => cell.push(c),
            }
        }
        rows
    }

    #[test]
    fn youtube_offsets_subtract_played_time() {
        let tracks = spaced(3, 120.0);
        let res = ok("youtube", &make_request(&tracks), None);
        assert_eq!(
            lines(&res.text),
            [
                "0:00 Artist1 - 曲1",
                "2:00 Artist2 - 曲2",
                "4:00 Artist3 - 曲3"
            ]
        );
        assert!(res.warnings.is_empty());
        assert_eq!(res.encoding, "utf-8");
    }

    #[test]
    fn youtube_switches_to_hours_at_one_hour() {
        let tracks = vec![
            make_track(1, 15.0),
            make_track(2, 15.0 + 1800.0),
            make_track(3, 15.0 + 3600.0),
        ];
        let res = ok("youtube", &make_request(&tracks), None);
        let rows = lines(&res.text);
        assert!(rows[0].starts_with("0:00:00 "));
        assert!(rows[1].starts_with("0:30:00 "));
        assert!(rows[2].starts_with("1:00:00 "));
        let short = vec![make_track(1, 15.0), make_track(2, 15.0 + 3599.0)];
        let res = ok("youtube", &make_request(&short), None);
        assert!(lines(&res.text)[1].starts_with("59:59 "));
    }

    #[test]
    fn youtube_chapter_warnings_too_few() {
        let tracks = spaced(2, 120.0);
        let res = ok("youtube", &make_request(&tracks), None);
        assert!(res.warnings.iter().any(|w| w.contains("3 つ未満")));
    }

    #[test]
    fn youtube_chapter_warning_short_gap() {
        let tracks = vec![
            make_track(1, 15.0),
            make_track(2, 15.0 + 5.0),
            make_track(3, 15.0 + 100.0),
        ];
        let res = ok("youtube", &make_request(&tracks), None);
        assert_eq!(res.warnings.len(), 1);
        assert!(res.warnings[0].contains("1 行目"));
        assert!(res.warnings[0].contains("曲1"));
        assert_eq!(
            res.warnings[0],
            "1 行目「曲1」は 10 秒未満（5.0 秒）のため、チャプターとして認識されません。"
        );
    }

    #[test]
    fn formats_that_need_zero_get_it_when_first_track_starts_later() {
        let tracks = spaced(2, 120.0);
        let mut req = make_request(&tracks);
        // 0:00 から始まるなら、何も足さない
        assert!(!ok("youtube", &req, None).text.contains("Intro"));
        assert!(!ok("mixcloud_cue", &req, None).text.contains("INDEX 00"));

        req.lead = chrono::TimeDelta::seconds(10);
        let res = ok("youtube", &req, None);
        assert_eq!(
            lines(&res.text),
            ["0:00 Intro", "0:10 Artist1 - 曲1", "2:10 Artist2 - 曲2"]
        );
        // 足した行もチャプターに数えるので、出るのは説明の 1 件だけ
        assert_eq!(res.warnings.len(), 1);
        assert!(res.warnings[0].contains("「0:00 Intro」の行を足しました"));

        let cue = ok("mixcloud_cue", &req, None);
        let index: Vec<&str> = cue.text.lines().filter(|l| l.contains("INDEX")).collect();
        assert_eq!(
            index,
            [
                "\t\tINDEX 00 00:00:00",
                "\t\tINDEX 01 00:10:00",
                "\t\tINDEX 01 02:10:00"
            ]
        );
        assert_eq!(cue.warnings.len(), 1);
        assert!(cue.warnings[0].contains("INDEX 00 00:00:00"));

        // ほかの形式は 0:00 が要らないので、何も知らせない
        assert!(ok("csv", &req, None).warnings.is_empty());
        assert!(ok("json", &req, None).warnings.is_empty());

        // 1 時間以上なら、足す行も桁をそろえる
        req.lead = chrono::TimeDelta::seconds(3600);
        assert_eq!(lines(&ok("youtube", &req, None).text)[0], "0:00:00 Intro");

        // 頭の間が 10 秒未満なら、足してもチャプターにならないことを知らせる
        req.lead = chrono::TimeDelta::seconds(5);
        let res = ok("youtube", &req, None);
        assert!(res.warnings[1].starts_with("1 行目「Intro」は 10 秒未満"));
    }

    #[test]
    fn negative_offsets_excluded_with_base_index() {
        let tracks = spaced(4, 120.0);
        let mut req = make_request(&tracks);
        req.base_index = 2;
        let res = ok("youtube", &req, None);
        assert_eq!(
            lines(&res.text),
            ["0:00 Artist3 - 曲3", "2:00 Artist4 - 曲4"]
        );
        assert!(res.warnings.iter().any(|w| w.contains("2 曲を除外")));
        let cue = ok("mixcloud_cue", &req, None);
        let index: Vec<&str> = cue.text.lines().filter(|l| l.contains("INDEX")).collect();
        assert_eq!(index, ["\t\tINDEX 01 00:00:00", "\t\tINDEX 01 02:00:00"]);
        assert!(cue.text.contains("\tTRACK 01 AUDIO") && !cue.text.contains("TRACK 03"));
        assert!(cue.warnings.iter().any(|w| w.contains("2 曲を除外")));
        assert!(!cue.warnings.is_empty() && !cue.warnings.iter().any(|w| w.contains("チャプター")));
    }

    #[test]
    fn mixcloud_cue_exact_shape() {
        let mut tracks = vec![
            make_track(1, 15.0),
            make_track(2, 15.0 + 90.9),
            make_track(3, 15.0 + 200.0),
        ];
        tracks[1].artist = None;
        tracks[2].title = None;
        tracks[2].spotify_track_id = Some("x".repeat(22));
        let mut req = make_request(&tracks);
        req.title = Some("My Mix");
        req.dj_name = "DJ Foo";
        let res = ok("mixcloud_cue", &req, None);
        let spotify_title = format!("\t\tTITLE \"(Spotify) {}\"", "x".repeat(22));
        let expected = [
            "REM DATE 2026-11-01 12:00 PM",
            "REM RECORDED_BY \"mixliner\"",
            "TITLE \"My Mix\"",
            "PERFORMER \"DJ Foo\"",
            "FILE \"My Mix.wav\" WAVE",
            "\tTRACK 01 AUDIO",
            "\t\tTITLE \"曲1\"",
            "\t\tPERFORMER \"Artist1\"",
            "\t\tINDEX 01 00:00:00",
            "\tTRACK 02 AUDIO",
            "\t\tTITLE \"曲2\"",
            "\t\tPERFORMER \"\"",
            "\t\tINDEX 01 01:30:00",
            "\tTRACK 03 AUDIO",
            spotify_title.as_str(),
            "\t\tPERFORMER \"Artist3\"",
            "\t\tINDEX 01 03:20:00",
            "",
        ];
        assert_eq!(res.text.split('\n').collect::<Vec<_>>(), expected);
        assert!(!res.text.contains('\r') && !res.text.starts_with('\u{feff}'));
        assert_eq!(res.file_name, "setlist-20261101-1200-mixcloud.cue");
        assert_eq!(res.encoding, "utf-8");
    }

    #[test]
    fn mixcloud_cue_defaults_and_sanitizing() {
        let mut tracks = vec![make_track(1, 15.0)];
        tracks[0].title = Some("A \"q\"\nB".to_string());
        tracks[0].artist = Some("X\"Y".to_string());
        let mut req = make_request(&tracks);
        req.title = Some("a/b:c\"d");
        let res = ok("mixcloud_cue", &req, None);
        let rows = lines(&res.text);
        assert_eq!(rows[2], "TITLE \"a/b:c'd\"");
        assert_eq!(rows[3], "PERFORMER \"\"");
        assert_eq!(rows[4], "FILE \"a_b_c_d.wav\" WAVE");
        assert_eq!(rows[6], "\t\tTITLE \"A 'q' B\"");
        assert_eq!(rows[7], "\t\tPERFORMER \"X'Y\"");
        let default = ok("mixcloud_cue", &make_request(&tracks), None);
        assert_eq!(lines(&default.text)[2], "TITLE \"Setlist 2026-11-01\"");
    }

    #[test]
    fn mixcloud_cue_minutes_over_60_and_floor() {
        let tracks = vec![
            make_track(1, 15.0),
            make_track(2, 15.0 + 89.0 * 60.0 + 9.9),
            make_track(3, 15.0 + 100.0 * 60.0),
        ];
        let res = ok("mixcloud_cue", &make_request(&tracks), None);
        let index: Vec<&str> = res.text.lines().filter(|l| l.contains("INDEX")).collect();
        assert_eq!(
            index,
            [
                "\t\tINDEX 01 00:00:00",
                "\t\tINDEX 01 89:09:00",
                "\t\tINDEX 01 100:00:00"
            ]
        );
    }

    #[test]
    fn mixcloud_cue_rem_date_am_pm() {
        let first_line = |offset: f64| {
            let tracks = vec![make_track(1, offset)];
            let mut req = make_request(&tracks);
            req.zone_name = "UTC";
            ok("mixcloud_cue", &req, None)
                .text
                .lines()
                .next()
                .unwrap()
                .to_string()
        };
        assert_eq!(first_line(15.0), "REM DATE 2026-11-01 03:00 AM");
        assert_eq!(
            first_line(15.0 - 3.0 * 3600.0),
            "REM DATE 2026-11-01 12:00 AM"
        );
        assert_eq!(
            first_line(15.0 + 11.0 * 3600.0),
            "REM DATE 2026-11-01 02:00 PM"
        );
    }

    #[test]
    fn mixcloud_cue_over_99_tracks_warns() {
        let tracks = spaced(100, 10.0);
        let res = ok("mixcloud_cue", &make_request(&tracks), None);
        assert!(res
            .warnings
            .contains(&"CUE の上限の 99 曲を超えています（100 曲）。".to_string()));
        assert!(res.text.contains("\tTRACK 100 AUDIO"));
        let tracks = spaced(99, 10.0);
        let res = ok("mixcloud_cue", &make_request(&tracks), None);
        assert!(!res.warnings.iter().any(|w| w.contains("上限")));
    }

    #[test]
    fn csv_bom_header_crlf_japanese() {
        let mut tracks = vec![make_track(1, 15.0), make_track(2, 15.0 + 61.5)];
        tracks[0].bpm = Some(128.0);
        tracks[0].genre = Some("ハウス".to_string());
        tracks[1].title = None;
        tracks[1].spotify_track_id = Some("s".repeat(22));
        let res = ok("csv", &make_request(&tracks), None);
        assert_eq!(res.encoding, "utf-8-sig");
        assert!(res.text.ends_with("\r\n"));
        assert!(res.text.contains("\r\n") && !res.text.replace("\r\n", "").contains('\n'));
        assert_eq!(&res.encode()[..3], &[0xEF, 0xBB, 0xBF]);
        let rows = parse_csv(&res.text);
        let head = rows[0].clone();
        assert_eq!(
            head,
            [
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
            ]
        );
        let cell = |row: usize, name: &str| -> String {
            let col = head.iter().position(|h| h == name).unwrap();
            rows[row][col].clone()
        };
        assert_eq!(cell(1, "index"), "1");
        assert_eq!(cell(1, "start_local"), "2026-11-01T12:00:00.000+09:00");
        assert_eq!(cell(1, "start_utc"), "2026-11-01T03:00:00.000Z");
        assert_eq!(cell(1, "created_at_utc"), "2026-11-01T03:00:15.000Z");
        assert_eq!(cell(1, "offset_sec"), "0.000");
        assert_eq!(cell(1, "bpm"), "128");
        assert_eq!(cell(1, "genre"), "ハウス");
        assert_eq!(cell(1, "album"), "");
        assert_eq!(cell(2, "title"), "");
        assert_eq!(cell(2, "spotify_track_id"), "s".repeat(22));
        assert_eq!(cell(2, "offset_sec"), "61.500");
        assert_eq!(cell(2, "bpm"), "");
    }

    #[test]
    fn csv_quotes_commas_quotes_and_newlines() {
        let mut tracks = vec![make_track(1, 15.0)];
        tracks[0].title = Some("a,b \"c\"\nd".to_string());
        let res = ok("csv", &make_request(&tracks), None);
        assert!(res.text.contains(",\"a,b \"\"c\"\"\nd\","));
        let rows = parse_csv(&res.text);
        assert_eq!(rows[1][6], "a,b \"c\"\nd");
    }

    #[test]
    fn csv_keeps_negative_offsets() {
        let tracks = spaced(3, 120.0);
        let mut req = make_request(&tracks);
        req.base_index = 2;
        let res = ok("csv", &req, None);
        let rows = parse_csv(&res.text);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1][5], "-240.000");
    }

    #[test]
    fn json_meta_and_tracks() {
        let mut tracks = vec![make_track(1, 15.0)];
        tracks[0].bpm = Some(120.5);
        tracks[0].length_seconds = Some(300.0);
        tracks[0].encrypted_fields = vec!["title".to_string()];
        let res = ok("json", &make_request(&tracks), None);
        let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        let meta = &data["meta"];
        assert_eq!(meta["tool"], "mixliner");
        assert_eq!(meta["tool_version"], "0.1.0");
        assert_eq!(meta["exported_at_utc"], "2026-11-07T00:00:00.000Z");
        assert_eq!(meta["time_zone"], "Asia/Tokyo");
        assert_eq!(meta["played_time_sec"], 15);
        assert_eq!(meta["played_time_source"], "settings_file");
        assert_eq!(meta["base_song_history_id"], "sh1");
        assert_eq!(meta["start_formula"], "created_at - played_time");
        let t = &data["tracks"][0];
        assert_eq!(t["bpm"], 120.5);
        assert_eq!(t["offset_sec"], 0.0);
        assert!(t["album"].is_null());
        assert_eq!(t["encrypted_fields"], serde_json::json!(["title"]));
        assert_eq!(t["track_no"], 1);
        assert_eq!(t["length_seconds"], 300.0);
        assert_eq!(t["played_time_sec"], 15);
        // json.dumps(indent=2) の書式と float の表記
        assert!(res.text.starts_with("{\n  \"meta\": {\n    \"tool\": "));
        assert!(res.text.contains("\"offset_sec\": 0.0,"));
        assert!(res.text.contains("\"length_seconds\": 300.0\n"));
        assert!(res.text.ends_with("  ]\n}\n"));
    }

    #[test]
    fn json_end_utc_is_next_track_start() {
        // 開始は 0, 120, 240 秒（created_at はその 15 秒後）
        let tracks = spaced(3, 120.0);
        let res = ok("json", &make_request(&tracks), None);
        let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        let t = &data["tracks"];
        assert_eq!(t[0]["end_utc"], t[1]["start_utc"]);
        assert_eq!(t[1]["end_utc"], t[2]["start_utc"]);
        assert_eq!(t[0]["end_utc"], "2026-11-01T03:02:00.000Z");
        assert!(t[2]["end_utc"].is_null());
        // 1 曲だけなら null
        let single = vec![make_track(1, 15.0)];
        let res = ok("json", &make_request(&single), None);
        let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        assert!(data["tracks"][0]["end_utc"].is_null());
    }

    #[test]
    fn json_end_utc_uses_next_created_at() {
        let tracks = spaced(2, 120.0);
        // 履歴上の次の曲（書き出す曲には無い）の created_at。開始はその 15 秒前
        let next = [Some(base() + TimeDelta::milliseconds(75_500)), None];
        let mut req = make_request(&tracks);
        req.next_created_at = Some(&next);
        let res = ok("json", &req, None);
        let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        assert_eq!(data["tracks"][0]["end_utc"], "2026-11-01T03:01:00.500Z");
        assert!(data["tracks"][1]["end_utc"].is_null());
        // played_time に合わせて引く
        let mut req = make_request(&tracks);
        req.played_time.seconds = 0;
        req.next_created_at = Some(&next);
        let res = ok("json", &req, None);
        let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        assert_eq!(data["tracks"][0]["end_utc"], "2026-11-01T03:01:15.500Z");
    }

    #[test]
    fn json_dj_name() {
        let tracks = vec![make_track(1, 15.0)];
        let dj_name_of = |name: &str| {
            let mut req = make_request(&tracks);
            req.dj_name = name;
            let res = ok("json", &req, None);
            let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
            (data["meta"]["dj_name"].clone(), res.text)
        };
        assert!(dj_name_of("").0.is_null());
        assert!(dj_name_of(" \u{3000}\t").0.is_null());
        let (value, text) = dj_name_of("DJ \"Q\" & <日本>");
        assert_eq!(value, "DJ \"Q\" & <日本>");
        assert!(text.contains("    \"dj_name\": \"DJ \\\"Q\\\" & <日本>\"\n  },"));
    }

    #[test]
    fn json_key_order_keeps_existing_keys() {
        let tracks = spaced(2, 120.0);
        let mut req = make_request(&tracks);
        req.dj_name = "DJ";
        let res = ok("json", &req, None);
        let data: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        // 書いた文字列の中の位置で順番を見る
        let meta_keys = [
            "tool",
            "tool_version",
            "exported_at_utc",
            "time_zone",
            "played_time_sec",
            "played_time_source",
            "base_song_history_id",
            "start_formula",
            "dj_name",
        ];
        let meta_text = &res.text[..res.text.find("\"tracks\"").unwrap()];
        let positions: Vec<usize> = meta_keys
            .iter()
            .map(|key| meta_text.find(&format!("\n    \"{key}\": ")).unwrap())
            .collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(data["meta"].as_object().unwrap().len(), meta_keys.len());
        let track_keys = [
            "index",
            "start_local",
            "start_utc",
            "end_utc",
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
            "encrypted_fields",
            "track_no",
            "length_seconds",
        ];
        let first = &res.text[res.text.find("\"tracks\"").unwrap()..];
        let first = &first[..first.find("\n    }").unwrap()];
        let positions: Vec<usize> = track_keys
            .iter()
            .map(|key| first.find(&format!("\n      \"{key}\": ")).unwrap())
            .collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            data["tracks"][0].as_object().unwrap().len(),
            track_keys.len()
        );
    }

    fn default_template() -> String {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../templates/setlist/default.html"
        );
        let raw = std::fs::read_to_string(path).unwrap();
        // Python の read_text と同じく、改行は LF にそろえる（作業ツリーの改行に左右されない）
        raw.replace("\r\n", "\n").replace('\r', "\n")
    }

    #[test]
    fn html_default_template() {
        let template = default_template();
        assert!(!template.contains("http://") && !template.contains("https://"));
        assert!(!template.contains("<script"));
        let tracks = spaced(3, 120.0);
        let res = ok("html", &make_request(&tracks), Some(&template));
        assert!(res
            .text
            .contains("<meta name=\"mixliner:played-time\" content=\"15\">"));
        assert!(res.text.contains("<meta charset=\"utf-8\">"));
        assert!(res.text.contains("Setlist 2026-11-01"));
        assert!((1..=3).all(|n| res.text.contains(&format!("曲{n}"))));
        assert!(!res.text.contains("{{"));
        assert_eq!(res.encoding, "utf-8");
    }

    #[test]
    fn html_escapes_and_single_pass() {
        let mut tracks = vec![make_track(1, 15.0)];
        tracks[0].title = Some("<script>alert(1)</script> {{artist}}".to_string());
        tracks[0].artist = Some("A\"&B".to_string());
        let tpl = "<h1>{{ title }}</h1><!--tracks-->[{{line}}|{{title}}|{{unknown}}]<!--/tracks-->";
        let mut req = make_request(&tracks);
        req.title = Some("{{date}} <b>");
        let res = ok("html", &req, Some(tpl));
        assert!(res.text.starts_with("<h1>{{date}} &lt;b&gt;</h1>"));
        assert!(!res.text.contains("<script>"));
        assert!(res
            .text
            .contains("&lt;script&gt;alert(1)&lt;/script&gt; {{artist}}"));
        assert!(res.text.contains("A&quot;&amp;B"));
        assert!(res.text.contains("|]")); // 未知の名前は空
    }

    #[test]
    fn html_block_errors() {
        let tracks = spaced(1, 120.0);
        let req = make_request(&tracks);
        assert!(!err("html", &req, Some("<p>{{title}}</p>")).is_empty());
        let twice = "<!--tracks-->a<!--/tracks--><!--tracks-->b<!--/tracks-->";
        assert_eq!(
            err("html", &req, Some(twice)),
            "テンプレートには <!--tracks-->...<!--/tracks--> が 1 つだけ必要です"
        );
        assert_eq!(err("html", &req, None), "HTML のテンプレートがありません");
        assert_eq!(
            err("html", &req, Some("")),
            "HTML のテンプレートがありません"
        );
        assert_eq!(
            err(
                "html",
                &req,
                Some("\u{0}tracks\u{0}<!--tracks--><!--/tracks-->")
            ),
            "テンプレートに使えない文字が含まれています"
        );
    }

    #[test]
    fn html_negative_offset_shown() {
        let tpl = "<!--tracks-->{{offset}};<!--/tracks-->";
        let tracks = spaced(2, 120.0);
        let mut req = make_request(&tracks);
        req.base_index = 1;
        assert_eq!(ok("html", &req, Some(tpl)).text, "-2:00;0:00;");
    }

    #[test]
    fn errors() {
        let tracks = spaced(1, 120.0);
        let req = make_request(&tracks);
        assert_eq!(err("nope", &req, None), "未対応の形式です: nope");
        let none: Vec<PlayedTrack> = Vec::new();
        assert_eq!(
            err("csv", &make_request(&none), None),
            "出力する曲がありません"
        );
        let mut bad = make_request(&tracks);
        bad.base_index = 1;
        assert_eq!(err("csv", &bad, None), "基準の曲の位置が範囲外です");
    }

    #[test]
    fn spotify_track_display() {
        let mut t = make_track(1, 15.0);
        t.title = None;
        t.artist = None;
        t.spotify_track_id = Some("a".repeat(22));
        let tracks = vec![t];
        let res = ok("youtube", &make_request(&tracks), None);
        assert_eq!(res.text, format!("0:00 (Spotify) {}\n", "a".repeat(22)));
    }

    #[test]
    fn file_names() {
        let tracks = spaced(3, 120.0);
        let mut req = make_request(&tracks);
        req.base_index = 1; // 開始 03:02:00 UTC = 12:02 JST
        let name = |id: &str| ok(id, &req, Some("<!--tracks--><!--/tracks-->")).file_name;
        assert_eq!(name("youtube"), "setlist-20261101-1202-youtube.txt");
        assert_eq!(name("mixcloud_cue"), "setlist-20261101-1202-mixcloud.cue");
        assert_eq!(name("csv"), "setlist-20261101-1202.csv");
        assert_eq!(name("json"), "setlist-20261101-1202.json");
        assert_eq!(name("html"), "setlist-20261101-1202.html");
        assert_eq!(name("tracklist"), "setlist-20261101-1202-tracks.txt");
        let ids: Vec<&str> = FORMATS.iter().map(|f| f.id).collect();
        assert_eq!(
            ids,
            [
                "youtube",
                "mixcloud_cue",
                "csv",
                "json",
                "html",
                "tracklist"
            ]
        );
        let labels: Vec<&str> = FORMATS.iter().map(|f| f.label).collect();
        assert_eq!(
            labels,
            [
                "YouTube タイムスタンプ",
                "Mixcloud CUE",
                "CSV",
                "JSON",
                "HTML セトリ",
                "曲名・アーティスト・アルバム"
            ]
        );
        assert_eq!(format_spec("csv").map(|f| f.extension), Some("csv"));
        assert!(format_spec("nope").is_none());
    }

    #[test]
    fn html_new_placeholders() {
        let mut tracks = vec![
            make_track(1, 15.0),
            make_track(2, 15.0 + 120.0),
            make_track(3, 15.0 + 240.0),
        ];
        tracks[0].length_seconds = Some(372.9);
        tracks[0].rating = Some(3);
        tracks[0].label = Some("Lbl".to_string());
        tracks[1].length_seconds = Some(3725.0);
        tracks[2].length_seconds = Some(0.0);
        tracks[2].rating = Some(5);
        let tpl = "<p>{{dj}}</p><!--tracks-->[{{start}}|{{length}}|{{rating}}|{{label}}|{{ artwork }}]<!--/tracks-->";
        let mut req = make_request(&tracks);
        req.dj_name = "D<J";
        assert_eq!(
            ok("html", &req, Some(tpl)).text,
            "<p>D&lt;J</p>[12:00|6:12|★★★☆☆|Lbl|][12:02|1:02:05|||][12:04||★★★★★||]"
        );
    }

    #[test]
    fn html_artwork_only_called_when_used() {
        let calls: RefCell<Vec<Option<String>>> = RefCell::new(Vec::new());
        let loader = |path: Option<&str>| -> Option<String> {
            calls.borrow_mut().push(path.map(str::to_string));
            (path == Some("/a.png")).then(|| "data:image/png;base64,AAA".to_string())
        };
        let mut tracks = vec![make_track(1, 15.0), make_track(2, 135.0)];
        tracks[0].image_path = Some("/a.png".to_string());
        tracks[1].image_path = Some("/b.png".to_string());
        let used = "<!--tracks-->[{{artwork}}]<!--/tracks-->";
        let mut req = make_request(&tracks);
        req.artwork = Some(&loader);
        assert_eq!(
            ok("html", &req, Some(used)).text,
            "[data:image/png;base64,AAA][]"
        );
        assert_eq!(
            *calls.borrow(),
            [Some("/a.png".to_string()), Some("/b.png".to_string())]
        );
        calls.borrow_mut().clear();
        ok("html", &req, Some("<!--tracks-->x<!--/tracks-->"));
        assert!(calls.borrow().is_empty());
        let plain = make_request(&tracks);
        assert_eq!(ok("html", &plain, Some(used)).text, "[][]");
    }

    const META_TPL: &str = "<html><head><meta name=\"mixliner:columns\" content=\"artwork=アート;start=開始 &amp; 時刻;Bad=x;a-b=y\"><META NAME=\"mixliner:hidden\" CONTENT=\"length rating start bad\"><meta name=\"mixliner:width\" content=\"99999\"></head><body><!--tracks-->{{title}}<!--/tracks--></body></html>";

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_template_meta_reads_columns_hidden_width() {
        let meta = parse_template_meta(META_TPL);
        assert_eq!(meta.width, 4000);
        assert_eq!(
            meta.columns,
            [
                ("artwork".to_string(), "アート".to_string()),
                ("start".to_string(), "開始 & 時刻".to_string())
            ]
        );
        assert_eq!(meta.hidden, set(&["start"]));
        let empty = parse_template_meta("<p>x</p>");
        assert_eq!(
            (empty.width, empty.columns.len(), empty.hidden.len()),
            (1080, 0, 0)
        );
        assert_eq!(
            parse_template_meta("<meta name=\"mixliner:width\" content=\"10\">").width,
            320
        );
        assert_eq!(
            parse_template_meta("<meta name=\"mixliner:width\" content=\"1280\">").width,
            1280
        );
        assert_eq!(
            parse_template_meta("<meta name=\"mixliner:width\" content=\" 1280\u{3000}\">").width,
            1280
        );
        assert_eq!(
            parse_template_meta("<meta name=\"mixliner:width\" content=\"1234567\">").width,
            1080
        );
    }

    #[test]
    fn template_group_reads_the_meta() {
        let tpl = |content: &str| format!("<meta name=\"mixliner:group\" content=\"{content}\">");
        assert_eq!(
            template_group(&tpl("Electro Swing")),
            Some("Electro Swing".to_string())
        );
        // 前後の空白は除き、文字参照は戻す
        assert_eq!(
            template_group(&tpl(" 紙 &amp; 印刷\u{3000}")),
            Some("紙 & 印刷".to_string())
        );
        assert_eq!(
            template_group("<META NAME='mixliner:group' CONTENT='基本'>"),
            Some("基本".to_string())
        );
        // 前の名前のときに作ったテンプレートも読む
        assert_eq!(
            template_group("<meta name=\"rsr:group\" content=\"基本\">"),
            Some("基本".to_string())
        );
        assert_eq!(
            parse_template_meta("<meta name=\"rsr:width\" content=\"1280\">").width,
            1280
        );
        // 無い、空、長すぎるものは None
        assert_eq!(template_group("<p>x</p>"), None);
        assert_eq!(template_group(&tpl("  ")), None);
        assert_eq!(
            template_group(&tpl(&"あ".repeat(TEMPLATE_GROUP_MAX))).map(|g| g.chars().count()),
            Some(TEMPLATE_GROUP_MAX)
        );
        assert_eq!(
            template_group(&tpl(&"あ".repeat(TEMPLATE_GROUP_MAX + 1))),
            None
        );
        // ほかの meta は読まない
        assert_eq!(template_group(META_TPL), None);
    }

    #[test]
    fn html_set_start_is_the_first_track_start() {
        // 1 曲目の開始は 03:00 UTC（日本時間 12:00）。2 曲目は 10 分後
        let tracks = spaced(2, 600.0);
        let tpl =
            "<p>{{date}} {{set_start}}</p><!--tracks-->[{{set_start}}|{{start}}]<!--/tracks-->";
        let mut req = make_request(&tracks);
        assert!(ok("html", &req, Some(tpl))
            .text
            .contains("<p>2026-11-01 12:00</p>[12:00|12:00][12:00|12:10]"));
        // 0:00 の曲を変えても、日付と同じく最初の曲の開始のまま
        req.base_index = 1;
        assert!(ok("html", &req, Some(tpl))
            .text
            .contains("<p>2026-11-01 12:00</p>"));
        // 表示の時刻帯に従う
        req.zone_name = "Asia/Kolkata";
        assert!(ok("html", &req, Some(tpl))
            .text
            .contains("<p>2026-11-01 08:30</p>"));
    }

    #[test]
    fn html_hidden_columns_style() {
        let tracks = spaced(1, 120.0);
        let req = make_request(&tracks);
        let res = ok("html", &req, Some(META_TPL)); // 既定の mixliner:hidden
        let style =
            "<style data-mixliner-hidden>[data-col=\"start\"]{display:none!important}</style>";
        assert_eq!(res.text.matches(style).count(), 1);
        assert!(res.text.find(style).unwrap() < res.text.find("</head>").unwrap());
        let hidden = set(&["artwork", "start", "x y", "Bad"]);
        let mut both = make_request(&tracks);
        both.hidden_columns = Some(&hidden);
        assert!(ok("html", &both, Some(META_TPL)).text.contains(
            "<style data-mixliner-hidden>[data-col=\"artwork\"],[data-col=\"start\"]{display:none!important}</style>"
        ));
        let nothing = BTreeSet::new();
        let mut none = make_request(&tracks);
        none.hidden_columns = Some(&nothing);
        assert!(!ok("html", &none, Some(META_TPL))
            .text
            .contains("data-mixliner-hidden"));
        let only_start = set(&["start"]);
        let mut no_head = make_request(&tracks);
        no_head.hidden_columns = Some(&only_start);
        let res = ok(
            "html",
            &no_head,
            Some(
                "<meta name=\"mixliner:columns\" content=\"start=x\"><!--tracks-->a<!--/tracks-->",
            ),
        );
        assert!(res.text.starts_with("<style data-mixliner-hidden>"));
    }

    const LOOP_TPL: &str = "<html><head></head><body><!--tracks-->[{{bpm}}|{{bpm_exact}}|{{key}}|{{key_num}}|{{key_letter}}]<!--/tracks--></body></html>";

    fn body_of(text: &str) -> &str {
        text.split("<body>")
            .nth(1)
            .and_then(|rest| rest.split("</body>").next())
            .unwrap_or("")
    }

    #[test]
    fn html_bpm_rounding_and_exact() {
        let cases: &[(Option<f64>, &str, &str)] = &[
            (Some(121.5), "122", "121.5"),
            (Some(121.49), "121", "121.49"),
            (Some(128.0), "128", "128"),
            (Some(120.5), "121", "120.5"),
            (None, "", ""),
        ];
        for (bpm, rounded, exact) in cases {
            let mut t = make_track(1, 15.0);
            t.bpm = *bpm;
            let tracks = vec![t];
            let res = ok("html", &make_request(&tracks), Some(LOOP_TPL));
            assert_eq!(body_of(&res.text), format!("[{rounded}|{exact}|||]"));
        }
    }

    #[test]
    fn html_key_notation() {
        let cases: &[(&str, Option<&str>, &str)] = &[
            ("alphanumeric", Some("Am"), "[8A|8|A]"),
            ("alphanumeric", Some("12a"), "[12A|12|A]"),
            ("alphanumeric", Some("weird"), "[weird||weird]"),
            ("classic", Some("8A"), "[Am||Am]"),
            ("classic", Some("F#m"), "[F#m||F#m]"),
            ("raw", Some("8A"), "[8A||8A]"),
            ("raw", None, "[||]"),
        ];
        let tpl = "<!--tracks-->[{{key}}|{{key_num}}|{{key_letter}}]<!--/tracks-->";
        for (notation, key, expected) in cases {
            let mut t = make_track(1, 15.0);
            t.key = key.map(str::to_string);
            let tracks = vec![t];
            let mut req = make_request(&tracks);
            req.key_notation = notation;
            assert_eq!(
                ok("html", &req, Some(tpl)).text,
                *expected,
                "{notation} {key:?}"
            );
        }
    }

    #[test]
    fn html_extra_placeholders() {
        let tpl = "<!--tracks-->[{{remixer}}|{{composer}}|{{original_artist}}|{{comment}}|{{year}}|{{play_count}}|{{my_tag}}]<!--/tracks-->";
        let mut full = make_track(1, 15.0);
        full.remixer = Some("R".to_string());
        full.composer = Some("C".to_string());
        full.original_artist = Some("O".to_string());
        full.comment = Some("a\nb\r\nc <x>".to_string());
        full.release_year = Some(2020);
        full.play_count = Some(0);
        full.my_tags = vec!["t1".to_string(), "t2".to_string()];
        let tracks = vec![full, make_track(2, 135.0)];
        assert_eq!(
            ok("html", &make_request(&tracks), Some(tpl)).text,
            "[R|C|O|a b c &lt;x&gt;|2020|0|t1 / t2][||||||]"
        );
    }

    fn layout_style_of(layout: Option<&Layout>) -> Option<String> {
        let tracks = spaced(1, 120.0);
        let mut req = make_request(&tracks);
        req.layout = layout;
        let res = ok(
            "html",
            &req,
            Some("<html><head></head><body><!--tracks-->x<!--/tracks--></body></html>"),
        );
        let start = res.text.find("<style data-mixliner-layout>")?;
        let end = start + res.text[start..].find("</style>")? + "</style>".len();
        assert!(start < res.text.find("</head>").unwrap());
        Some(res.text[start..end].to_string())
    }

    fn layout(widths: &[(&str, i64)], table: Option<i64>, body: Option<i64>) -> Layout {
        Layout {
            widths: widths.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            table_width: table,
            body_width: body,
        }
    }

    #[test]
    fn html_layout_style() {
        let style = layout_style_of(Some(&layout(
            &[("title", 300), ("artist_name", 16)],
            Some(900),
            Some(1000),
        )));
        assert_eq!(
            style.as_deref(),
            Some(concat!(
                "<style data-mixliner-layout>",
                "th[data-col=\"title\"]{width:300px!important;min-width:300px!important;",
                "max-width:300px!important}",
                "th[data-col=\"artist_name\"]{width:16px!important;min-width:16px!important;",
                "max-width:16px!important}",
                "table{width:900px!important}body{width:1000px!important}</style>"
            ))
        );
    }

    #[test]
    fn html_layout_drops_invalid() {
        let style = layout_style_of(Some(&layout(
            &[
                ("Bad", 100),
                ("a-b", 100),
                ("x y", 100),
                ("low", 15),
                ("high", 8001),
                ("ok", 8000),
            ],
            Some(0),
            Some(15),
        )))
        .unwrap();
        assert_eq!(style.matches("th[data-col=").count(), 1);
        assert!(style.contains("th[data-col=\"ok\"]{width:8000px"));
        assert!(!style.contains("table{") && !style.contains("body{"));
        assert_eq!(layout_style_of(Some(&layout(&[], None, None))), None);
        assert_eq!(
            layout_style_of(Some(&layout(&[("Bad", 100), ("low", 1)], Some(8001), None))),
            None
        );
        assert_eq!(layout_style_of(None), None);
    }

    #[test]
    fn html_layout_and_hidden_share_position() {
        let tracks = spaced(1, 120.0);
        let mut req = make_request(&tracks);
        let fixed = layout(&[], Some(800), None);
        req.layout = Some(&fixed);
        let res = ok("html", &req, Some(META_TPL));
        let head_end = res.text.find("</head>").unwrap();
        let hidden = res.text.find("<style data-mixliner-hidden>").unwrap();
        let layout_at = res.text.find("<style data-mixliner-layout>").unwrap();
        assert!(hidden < layout_at && layout_at < head_end);
    }
}
