//! 出力形式のスナップショットの照合と、同梱テンプレートの決まりごと。
//!
//! - 期待値は Python 版から `tests/snapshots/generate.py` で作る（`expected/`）。
//!   入力は `tests/snapshots/cases.json`。同じ入力から Rust 版の出力を作り、バイト単位で比べる。
//! - 同梱テンプレートの決まりごとは、ファイルの後半で確かめる。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use mixliner_lib::export::{
    parse_template_meta, render, template_problem, ExportRequest, ExportResult, Layout,
};
use mixliner_lib::model::{PlayedTime, PlayedTimeSource, PlayedTrack};
use mixliner_lib::timing::parse_created_at;
use regex::Regex;
use serde_json::Value;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn snapshots_dir() -> PathBuf {
    manifest_dir().join("tests").join("snapshots")
}

/// テンプレートを読む。Python の `read_text` と同じく改行は LF にそろえる
/// （作業ツリーの改行の設定に左右されないため）。
fn read_template(name: &str) -> String {
    let path = manifest_dir()
        .join("..")
        .join("templates")
        .join("setlist")
        .join(format!("{name}.html"));
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

fn opt_string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn opt_i64(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(Value::as_i64)
}

fn opt_f64(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn build_track(raw: &Value) -> PlayedTrack {
    let created = parse_created_at(raw["created_at"].as_str().expect("created_at"))
        .expect("created_at が読めること");
    let mut t = PlayedTrack::minimal(raw["id"].as_str().expect("id"), created);
    t.rowid = opt_i64(raw, "rowid").unwrap_or(0);
    t.history_id = opt_string(raw, "history_id");
    t.track_no = opt_i64(raw, "track_no");
    t.content_id = opt_string(raw, "content_id");
    t.title = opt_string(raw, "title");
    t.artist = opt_string(raw, "artist");
    t.album = opt_string(raw, "album");
    t.genre = opt_string(raw, "genre");
    t.label = opt_string(raw, "label");
    t.key = opt_string(raw, "key");
    t.bpm = opt_f64(raw, "bpm");
    t.length_seconds = opt_f64(raw, "length_seconds");
    t.spotify_track_id = opt_string(raw, "spotify_track_id");
    t.encrypted_fields = string_list(raw, "encrypted_fields");
    t.image_path = opt_string(raw, "image_path");
    t.rating = opt_i64(raw, "rating");
    t.comment = opt_string(raw, "comment");
    t.release_year = opt_i64(raw, "release_year");
    t.play_count = opt_i64(raw, "play_count");
    t.remixer = opt_string(raw, "remixer");
    t.composer = opt_string(raw, "composer");
    t.original_artist = opt_string(raw, "original_artist");
    t.my_tags = string_list(raw, "my_tags");
    t
}

fn string_list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn source_of(name: &str) -> PlayedTimeSource {
    match name {
        "settings_file" => PlayedTimeSource::SettingsFile,
        "manual" => PlayedTimeSource::Manual,
        "fallback" => PlayedTimeSource::Fallback,
        other => panic!("未知の source: {other}"),
    }
}

/// generate.py の `artwork` と同じ規則
fn artwork(path: Option<&str>) -> Option<String> {
    match path {
        None => None,
        Some(p) if p.starts_with("/none") => None,
        Some(p) => Some(format!("data:image/png;base64,{p}")),
    }
}

fn build_layout(raw: &Value) -> Option<Layout> {
    let object = raw.as_object()?;
    let widths = object["widths"]
        .as_object()?
        .iter()
        .map(|(k, v)| (k.clone(), v.as_i64().expect("幅は整数")))
        .collect();
    Some(Layout {
        widths,
        table_width: object["table_width"].as_i64(),
        body_width: object["body_width"].as_i64(),
    })
}

fn first_difference(actual: &[u8], expected: &[u8]) -> String {
    let at = actual
        .iter()
        .zip(expected)
        .position(|(a, b)| a != b)
        .unwrap_or(actual.len().min(expected.len()));
    let show = |bytes: &[u8]| {
        let end = (at + 40).min(bytes.len());
        String::from_utf8_lossy(&bytes[at.saturating_sub(20).min(end)..end]).into_owned()
    };
    format!(
        "最初の違い: {at} バイト目（実際 {} バイト、期待 {} バイト）\n実際: {:?}\n期待: {:?}",
        actual.len(),
        expected.len(),
        show(actual),
        show(expected)
    )
}

/// 1 件を照合する。比べた .out ファイルがあれば 1 を返す。
fn check_case(case: &Value, cases: &Value, expected_dir: &Path) -> usize {
    let id = case["id"].as_str().expect("id");
    let tracks: Vec<PlayedTrack> = cases["tracksets"][case["trackset"].as_str().expect("trackset")]
        .as_array()
        .expect("tracks")
        .iter()
        .map(build_track)
        .collect();
    let played = &case["played_time"];
    let hidden: Option<BTreeSet<String>> = case["hidden_columns"]
        .as_array()
        .map(|_| string_list(case, "hidden_columns").into_iter().collect());
    let layout = build_layout(&case["layout"]);
    let exported_at = parse_created_at(cases["exported_at_utc"].as_str().expect("exported_at_utc"))
        .expect("exported_at_utc が読めること");
    let tool_version = cases["tool_version"].as_str().expect("tool_version");
    let zone = case["zone"].as_str().expect("zone");

    let mut request = ExportRequest::new(
        &tracks,
        PlayedTime {
            seconds: played["seconds"].as_i64().expect("seconds"),
            source: source_of(played["source"].as_str().expect("source")),
        },
        zone,
        exported_at,
        tool_version,
    );
    request.base_index = case["base_index"].as_u64().expect("base_index") as usize;
    request.title = case["title"].as_str();
    request.dj_name = case["dj_name"].as_str().unwrap_or("");
    request.hidden_columns = hidden.as_ref();
    let loader = artwork;
    if case["artwork"].as_bool() == Some(true) {
        request.artwork = Some(&loader);
    }
    request.key_notation = case["key_notation"].as_str().expect("key_notation");
    request.layout = layout.as_ref();

    let template_text: Option<String> = match case["template"].as_str() {
        Some(name) => Some(read_template(name)),
        None => opt_string(case, "template_text"),
    };
    let result = render(
        case["format"].as_str().expect("format"),
        &request,
        template_text.as_deref(),
    );

    let meta_path = expected_dir.join(format!("{id}.json"));
    let meta: Value = serde_json::from_slice(
        &fs::read(&meta_path).unwrap_or_else(|e| panic!("{}: {e}", meta_path.display())),
    )
    .expect("期待値のメタが JSON であること");
    if let Some(message) = meta.get("error").and_then(Value::as_str) {
        let error = result.expect_err(&format!("{id}: Python 版はエラーになる"));
        assert_eq!(error.0, message, "{id}: エラーの文言");
        assert!(!expected_dir.join(format!("{id}.out")).exists(), "{id}");
        return 0;
    }
    let result: ExportResult = result.unwrap_or_else(|e| panic!("{id}: {}", e.0));
    assert_eq!(
        result.file_name,
        meta["file_name"].as_str().unwrap_or(""),
        "{id}: file_name"
    );
    assert_eq!(
        result.encoding,
        meta["encoding"].as_str().unwrap_or(""),
        "{id}: encoding"
    );
    assert_eq!(
        result.warnings,
        string_list(&meta, "warnings"),
        "{id}: warnings"
    );
    let out_path = expected_dir.join(format!("{id}.out"));
    let expected = fs::read(&out_path).unwrap_or_else(|e| panic!("{}: {e}", out_path.display()));
    let actual = result.encode();
    assert!(
        actual == expected,
        "{id}: 出力が Python 版と一致しない\n{}",
        first_difference(&actual, &expected)
    );
    1
}

#[test]
fn all_outputs_match_python_snapshots() {
    let dir = snapshots_dir();
    let cases: Value = serde_json::from_slice(&fs::read(dir.join("cases.json")).unwrap()).unwrap();
    let expected_dir = dir.join("expected");
    let outputs = cases["outputs"].as_array().expect("outputs");
    assert!(
        outputs.len() >= 150,
        "ケースが少なすぎる: {}",
        outputs.len()
    );

    let mut compared = 0;
    for case in outputs {
        compared += check_case(case, &cases, &expected_dir);
    }

    // 期待値のフォルダに、ケースのないファイルが残っていない
    let mut on_disk_out = 0;
    let mut on_disk_json = 0;
    for entry in fs::read_dir(&expected_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name.ends_with(".out") {
            on_disk_out += 1;
        } else if name.ends_with(".json") {
            on_disk_json += 1;
        }
    }
    assert_eq!(on_disk_json, outputs.len(), "メタのファイルの数");
    assert_eq!(on_disk_out, compared, "比べた .out の数");
    assert!(compared > 100);
}

#[test]
fn snapshots_cover_every_format_and_template() {
    let dir = snapshots_dir();
    let cases: Value = serde_json::from_slice(&fs::read(dir.join("cases.json")).unwrap()).unwrap();
    let outputs = cases["outputs"].as_array().expect("outputs");
    let count = |fmt: &str| {
        outputs
            .iter()
            .filter(|c| c["format"] == fmt && !c["id"].as_str().unwrap_or("").starts_with("err_"))
            .count()
    };
    for fmt in ["youtube", "mixcloud_cue", "csv", "json", "html"] {
        assert!(count(fmt) >= 15, "{fmt}: {}", count(fmt));
    }
    // 期待値があるのは、Python 版にあった 4 種だけ（後から足したものは `template_rules` で確かめる）
    for template in ["default", "rekordbox", "emo-dark", "emo-light"] {
        let n = outputs.iter().filter(|c| c["template"] == template).count();
        assert!(n >= 10, "{template}: {n}");
    }
}

// ---- 同梱テンプレートの決まりごと ----

const TEMPLATE_NAMES: [&str; 59] = [
    "anison-endroll",
    "anison-karaoke",
    "anison-oshinagaki",
    "anison-penlight",
    "anison-voiceroll",
    "citypop-16color",
    "citypop-carstereo",
    "citypop-fmguide",
    "citypop-highway",
    "citypop-obi",
    "citypop-poolside",
    "dnb-camo",
    "dnb-liquid",
    "dnb-pirate",
    "dnb-sampler",
    "dnb-soundsystem",
    "dnb-tapepack",
    "hard-hazard",
    "hard-result",
    "hard-stringart",
    "hard-tracker",
    "hard-tracksuit",
    "hard-y2k",
    "hiphop-bodega",
    "hiphop-cdr",
    "hiphop-nametag",
    "hiphop-rhymebook",
    "hiphop-scoreboard",
    "hiphop-subway",
    "house-crate",
    "house-mirrorball",
    "house-piano",
    "house-soulstripe",
    "house-whitelabel",
    "techno-blueprint",
    "techno-concrete",
    "techno-departures",
    "techno-grid",
    "techno-scope",
    "techno-steps",
    "kawaii-magical",
    "kawaii-sticker",
    "kawaii-profile",
    "swing-deco",
    "swing-marquee",
    "swing-shellac",
    "swing-speakeasy",
    "swing-playbill",
    "swing-dancecard",
    "default",
    "rekordbox",
    "emo-dark",
    "emo-light",
    "playlist",
    "flyer",
    "harmonic",
    "receipt",
    "liner",
    "cassette",
];

/// 表のテンプレート（列の幅を変えられる）
const TABLE_TEMPLATES: [&str; 20] = [
    "anison-karaoke",
    "citypop-highway",
    "dnb-pirate",
    "dnb-soundsystem",
    "hard-result",
    "hard-tracker",
    "hiphop-scoreboard",
    "hiphop-subway",
    "house-mirrorball",
    "house-whitelabel",
    "techno-blueprint",
    "techno-departures",
    "kawaii-magical",
    "default",
    "rekordbox",
    "flyer",
    "harmonic",
    "liner",
    "swing-deco",
    "swing-marquee",
];

#[test]
fn bundled_templates_exist() {
    let dir = manifest_dir().join("..").join("templates").join("setlist");
    let mut stems: BTreeSet<String> = BTreeSet::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "html") {
            stems.insert(path.file_stem().unwrap().to_string_lossy().into_owned());
        }
    }
    for name in TEMPLATE_NAMES {
        assert!(stems.contains(name), "{name}");
    }
    // 足したテンプレートを、決まりごとの検査から漏らさない
    assert_eq!(stems.len(), TEMPLATE_NAMES.len(), "{stems:?}");
}

#[test]
fn template_rules() {
    let data_col = Regex::new(r#"data-col="([a-z_]+)""#).unwrap();
    let th = Regex::new(r"<th\b[^>]*>").unwrap();
    for name in TEMPLATE_NAMES {
        let text = read_template(name);
        // 曲の繰り返しはちょうど 1 つ
        assert_eq!(template_problem(&text), None, "{name}");
        // 外部の資源とスクリプトを使わない
        assert!(!text.to_lowercase().contains("http"), "{name}");
        assert!(!text.to_lowercase().contains("<script"), "{name}");
        let meta = parse_template_meta(&text);
        assert!(!meta.columns.is_empty(), "{name}");
        // 切り替えられる列は、どれもテンプレートのどこかに data-col がある
        let used: BTreeSet<String> = data_col
            .captures_iter(&text)
            .map(|c| c[1].to_string())
            .collect();
        let column_ids: BTreeSet<String> = meta.columns.iter().map(|(id, _)| id.clone()).collect();
        assert!(column_ids.is_subset(&used), "{name}");
        assert!(meta.hidden.is_subset(&column_ids), "{name}");
        // 曲ごとの時刻は、最初は経過だけを出す（開始は日付の横にあるため。決定 2026-12-27）
        assert!(column_ids.contains("start"), "{name}");
        assert!(meta.hidden.contains("start"), "{name}");
        assert!(column_ids.contains("offset"), "{name}");
        assert!(!meta.hidden.contains("offset"), "{name}");
        // 切り替えの欄の名前は「曲ごとの開始時刻」
        assert!(
            meta.columns
                .contains(&("start".to_string(), "曲ごとの開始時刻".to_string()))
                || !used.contains("start"),
            "{name}"
        );
        // 表のテンプレートは、見出しのセルすべてに data-col がある（列幅を変えるため）
        assert!(
            th.find_iter(&text)
                .all(|m| m.as_str().contains("data-col=")),
            "{name}"
        );
        // キーは数字の部分を揃えるための span を使う
        if text.contains("{{key_num}}") {
            assert!(text.contains(".kn") && text.contains(".kn:empty"), "{name}");
        }
    }
}

#[test]
fn table_templates_have_a_header_row_and_others_do_not() {
    for name in TEMPLATE_NAMES {
        let text = read_template(name);
        assert_eq!(
            text.contains("<th "),
            TABLE_TEMPLATES.contains(&name),
            "{name}"
        );
    }
}

#[test]
fn track_height_stays_within_one_and_a_half_rekordbox_rows() {
    // 決定（2026-11-26）：1 曲の高さは rekordbox の 1 行（24px）の 1.5 倍以内。
    // 行の高さを px で書いているものだけを見る（実際の高さは画像で確かめる）
    let height =
        Regex::new(r"(?m)^(?:td|\.row|\.card) \{[^}]*?\b(?:min-)?height: (\d+)px").unwrap();
    for name in TEMPLATE_NAMES {
        let text = read_template(name);
        for caps in height.captures_iter(&text) {
            let px: u32 = caps[1].parse().unwrap();
            assert!(px <= 36, "{name}: {px}px");
        }
    }
}

#[test]
fn harmonic_colors_every_key_in_both_notations() {
    let text = read_template("harmonic");
    // Alphanumeric の番号
    for number in 1..=12 {
        assert!(
            text.contains(&format!(".key[data-n=\"{number}\"]")),
            "{number}"
        );
    }
    // rekordbox の綴り（keys.rs の CLASSIC_OF）と、異名同音の綴り
    for classic in [
        "Abm", "Ebm", "Bbm", "Fm", "Cm", "Gm", "Dm", "Am", "Em", "Bm", "F#m", "Dbm", "B", "F#",
        "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "G#m", "D#m", "A#m", "C#m", "Gbm",
        "Gb", "C#", "G#", "D#", "A#", "Cb",
    ] {
        assert!(
            text.contains(&format!("[data-l=\"{classic}\"]")),
            "{classic}"
        );
    }
    // 数字の表記の A、B と紛れる長調の A、B は、数字が空のときだけ当てる
    assert!(text.contains(".key[data-n=\"\"][data-l=\"A\"]"));
    assert!(text.contains(".key[data-n=\"\"][data-l=\"B\"]"));
    assert!(text.contains("data-n=\"{{key_num}}\" data-l=\"{{key_letter}}\""));
}

#[test]
fn emo_templates_put_artwork_behind_card() {
    let art = Regex::new(r"\.art\s*\{[^}]*position:\s*absolute;\s*inset:\s*0").unwrap();
    let img = Regex::new(r"\.art img\s*\{[^}]*opacity:\s*\.\d").unwrap();
    let card = Regex::new(r"\.card\s*\{[^}]*overflow:\s*hidden").unwrap();
    for name in ["emo-dark", "emo-light"] {
        let text = read_template(name);
        // アートワークは左の小さな画像ではなく、カードの背景に薄く敷く
        assert!(art.is_match(&text), "{name}");
        assert!(img.is_match(&text), "{name}");
        assert!(text.contains(".art::after"), "{name}");
        assert!(card.is_match(&text), "{name}");
    }
}

#[test]
fn emo_templates_hide_empty_key_pill() {
    for name in ["emo-dark", "emo-light"] {
        let text = read_template(name);
        // キーのない曲で、空の枠が残らない
        assert!(
            text.contains("<span class=\"kl\">{{key_letter}}</span>"),
            "{name}"
        );
        assert!(
            text.contains(".key:has(> .kl:empty) { display: none; }"),
            "{name}"
        );
    }
}

// ---- 同梱のランキングのテンプレート ----

const RANKING_TEMPLATES: [&str; 4] = ["chart", "kawaii", "podium", "swing"];

fn read_ranking_template(name: &str) -> String {
    let path = manifest_dir()
        .join("..")
        .join("templates")
        .join("ranking")
        .join(format!("{name}.html"));
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

/// 架空の履歴から作ったランキング。曲名に HTML の記号を含む
fn fake_ranking() -> mixliner_lib::ranking::Ranking {
    use chrono::{TimeDelta, TimeZone, Utc};
    use mixliner_lib::ranking::{period_range, rank, RankPeriod};
    let base = Utc.with_ymd_and_hms(2025, 3, 1, 12, 0, 0).unwrap();
    let mut tracks = Vec::new();
    // 曲 c0 は 5 セット、c1 は 4 セット…と減らす（12 曲）
    for content in 0..12usize {
        let sets = 12 - content;
        for set in 0..sets {
            let at = base
                + TimeDelta::try_days(set as i64).unwrap()
                + TimeDelta::try_minutes(content as i64).unwrap();
            let mut t = PlayedTrack::minimal(&format!("s{content}-{set}"), at);
            t.history_id = Some(format!("h{set}"));
            t.content_id = Some(format!("c{content}"));
            t.title = Some(format!("曲 {content} <b>&\"x\""));
            t.artist = Some(format!("Artist {content}"));
            t.album = Some("Album".to_string());
            t.bpm = Some(128.4 + content as f64);
            t.key = Some("8A".to_string());
            t.date_added = Some(
                if content == 0 {
                    "2025-02-01"
                } else {
                    "2020-01-01"
                }
                .to_string(),
            );
            tracks.push(t);
        }
    }
    let range = period_range(&RankPeriod::Year(2025), Utc::now(), "Asia/Tokyo").unwrap();
    rank(&tracks, range, 15, "Asia/Tokyo")
}

#[test]
fn bundled_ranking_templates_render_without_leftovers() {
    use mixliner_lib::export::ranking::{
        render_ranking, template_label, template_width, ArtworkFn,
    };
    use mixliner_lib::ranking::RankPeriod;
    let ranking = fake_ranking();
    assert_eq!(ranking.entries.len(), 12);
    let period = RankPeriod::Year(2025);
    let artwork = |_: Option<&str>| Some("data:image/png;base64,AAAA".to_string());
    for name in RANKING_TEMPLATES {
        let text = read_ranking_template(name);
        assert_eq!(template_problem(&text), None, "{name}");
        assert!(
            text.contains("mixliner:width"),
            "{name} に mixliner:width がない"
        );
        assert!(
            text.contains("mixliner:label"),
            "{name} に mixliner:label がない"
        );
        assert!(
            template_label(&text).is_some(),
            "{name} の mixliner:label が読めない"
        );
        assert!((320..=4000).contains(&template_width(&text)), "{name}");
        for count in [3usize, 10, 30] {
            for with_artwork in [false, true] {
                let loader: Option<ArtworkFn> = if with_artwork { Some(&artwork) } else { None };
                let html = render_ranking(
                    &text,
                    &ranking,
                    &period,
                    count,
                    "alphanumeric",
                    "DJ <A>",
                    loader,
                );
                assert!(!html.contains("{{"), "{name}: {{{{ が残っている");
                assert!(
                    !html.contains("<!--tracks-->") && !html.contains("<!--/tracks-->"),
                    "{name}"
                );
                assert!(html.contains("2025 年によく掛けた曲"), "{name}");
                assert!(
                    html.contains("DJ &lt;A&gt;"),
                    "{name}: DJ 名が逃がされていない"
                );
                // 値は HTML として逃がす（曲名の <b> がそのまま入らない）
                assert!(html.contains("曲 0 &lt;b&gt;&amp;&quot;x&quot;"), "{name}");
                assert!(!html.contains("<b>&\"x\""), "{name}");
                // 上位 count 件ぶん。13 位以降や、count を超える曲は出ない
                let shown = count.min(12);
                assert!(
                    html.contains(&format!("曲 {} ", shown - 1)),
                    "{name} {count}"
                );
                if count < 12 {
                    assert!(!html.contains(&format!("曲 {count} ")), "{name} {count}");
                }
            }
        }
    }
}

#[test]
fn bundled_ranking_templates_render_an_empty_ranking() {
    use chrono::Utc;
    use mixliner_lib::export::ranking::render_ranking;
    use mixliner_lib::ranking::{period_range, rank, RankPeriod};
    let period = RankPeriod::Recent;
    let range = period_range(&period, Utc::now(), "Asia/Tokyo").unwrap();
    let ranking = rank(&[], range, 15, "Asia/Tokyo");
    for name in RANKING_TEMPLATES {
        let text = read_ranking_template(name);
        let html = render_ranking(&text, &ranking, &period, 10, "alphanumeric", "", None);
        assert!(!html.contains("{{"), "{name}");
        assert!(html.contains("直近 1 年によく掛けた曲"), "{name}");
    }
}

#[test]
fn ranking_placeholders_fill_in_the_row_values() {
    use mixliner_lib::export::ranking::render_ranking;
    use mixliner_lib::ranking::RankPeriod;
    let ranking = fake_ranking();
    let template = "<!--tracks-->[{{rank}}|{{medal}}|{{share}}|{{sets}}|{{plays}}|{{bpm}}|{{key_num}}|{{key_letter}}|{{date_added}}|{{artwork}}|{{nope}}]<!--/tracks-->{{top}}/{{track_count}}/{{set_count}}";
    let html = render_ranking(
        template,
        &ranking,
        &RankPeriod::Year(2025),
        4,
        "alphanumeric",
        "",
        None,
    );
    // 1 位（12 セット）、2 位、3 位はメダル。4 位は空。share は 1 位を 100 とした四捨五入
    assert_eq!(
        html,
        "[1|r1|100|12|12|128|8|A|2025-02-01||]\
         [2|r2|92|11|11|129|8|A|2020-01-01||]\
         [3|r3|83|10|10|130|8|A|2020-01-01||]\
         [4||75|9|9|131|8|A|2020-01-01||]4/12/12"
    );
    let classic = render_ranking(
        "<!--tracks-->{{key_num}}{{key_letter}}<!--/tracks-->",
        &ranking,
        &RankPeriod::Year(2025),
        1,
        "classic",
        "",
        None,
    );
    assert_eq!(classic, "Am");
}
