//! よく掛けた曲のランキングの HTML。同梱のテンプレート（templates/ranking）に差し込む。
//!
//! 書き方はセトリのテンプレートと同じ：`<!--tracks-->…<!--/tracks-->` を上位の曲ぶん繰り返し、
//! `{{名前}}` を HTML エスケープした値に置き換える（知らない名前は空）。純粋関数で、ファイルには触れない。

use std::collections::HashMap;

use regex::Captures;

use super::html::{block_regex, meta_content, parse_template_meta, substitute, MARKER};
use crate::export::entities;
use crate::jscompat::py_strip;
use crate::keys::key_parts;
use crate::model::display_title;
use crate::ranking::{heading, period_label, RankEntry, RankPeriod, Ranking};

/// アートワークの読み先。画像の相対パスから data URI を作る
pub type ArtworkFn<'a> = &'a dyn Fn(Option<&str>) -> Option<String>;

/// 選ぶ欄に出す名前の長さの上限（文字数）
const LABEL_MAX: usize = 40;

/// テンプレートの `<meta name="rsr:label">`。無い、空、長すぎる、制御文字を含むときは None
pub fn template_label(text: &str) -> Option<String> {
    let raw = meta_content(text, "label")?;
    let unescaped = entities::unescape(&raw);
    let label = py_strip(&unescaped);
    let usable = !label.is_empty()
        && label.chars().count() <= LABEL_MAX
        && !label.chars().any(char::is_control);
    usable.then(|| label.to_string())
}

/// テンプレートの幅（`rsr:width`）
pub fn template_width(text: &str) -> i64 {
    parse_template_meta(text).width
}

/// 1 位のセット数を 100 とした長さ（四捨五入した整数）
fn share(sets: usize, top: usize) -> usize {
    if top == 0 {
        return 0;
    }
    (sets * 100 + top / 2) / top
}

fn medal(rank: usize) -> &'static str {
    match rank {
        1 => "r1",
        2 => "r2",
        3 => "r3",
        _ => "",
    }
}

fn row_values<'a>(
    entry: &'a RankEntry,
    top_sets: usize,
    key_notation: &str,
    artwork: Option<ArtworkFn<'_>>,
    with_artwork: bool,
) -> HashMap<&'a str, String> {
    let track = &entry.track;
    let (key_num, key_letter) = key_parts(track.key.as_deref(), key_notation);
    let mut values: HashMap<&str, String> = HashMap::new();
    values.insert("rank", entry.rank.to_string());
    values.insert("title", display_title(track));
    values.insert("artist", track.artist.clone().unwrap_or_default());
    values.insert("album", track.album.clone().unwrap_or_default());
    values.insert("sets", entry.sets.to_string());
    values.insert("plays", entry.plays.to_string());
    values.insert("date_added", track.date_added.clone().unwrap_or_default());
    values.insert("new", if entry.is_new { "new" } else { "" }.to_string());
    values.insert("medal", medal(entry.rank).to_string());
    values.insert("share", share(entry.sets, top_sets).to_string());
    values.insert(
        "bpm",
        track
            .bpm
            .filter(|bpm| bpm.is_finite())
            .map_or_else(String::new, |bpm| format!("{}", bpm.round() as i64)),
    );
    values.insert("key_num", key_num);
    values.insert("key_letter", key_letter);
    if with_artwork {
        let uri = artwork.and_then(|load| load(track.image_path.as_deref()));
        values.insert("artwork", uri.unwrap_or_default());
    }
    values
}

/// ランキングを HTML にする。上位 `count` 件（足りなければあるだけ）を出す。
pub fn render_ranking(
    template: &str,
    ranking: &Ranking,
    period: &RankPeriod,
    count: usize,
    key_notation: &str,
    dj_name: &str,
    artwork: Option<ArtworkFn<'_>>,
) -> String {
    let row_block = block_regex()
        .captures(template)
        .and_then(|caps| caps.get(1))
        .map_or("", |m| m.as_str());
    // アートワークは、行に {{artwork}} があるときだけ読む（画像を読むのは重い）
    let with_artwork = artwork.is_some()
        && super::html::placeholder_regex()
            .captures_iter(row_block)
            .any(|caps| &caps[1] == "artwork");
    let shown = count.min(ranking.entries.len());
    let top_sets = ranking.entries.first().map_or(0, |entry| entry.sets);
    let rows: Vec<String> = ranking
        .entries
        .iter()
        .take(shown)
        .map(|entry| {
            let values = row_values(entry, top_sets, key_notation, artwork, with_artwork);
            substitute(row_block, &values)
        })
        .collect();
    let mut common: HashMap<&str, String> = HashMap::new();
    common.insert("heading", heading(&ranking.range, period));
    common.insert("period", period_label(&ranking.range));
    common.insert("dj", dj_name.to_string());
    common.insert("set_count", ranking.set_count.to_string());
    common.insert("track_count", ranking.entries.len().to_string());
    common.insert("top", shown.to_string());
    let outer = block_regex().replace_all(template, |_: &Captures| MARKER);
    substitute(&outer, &common).replace(MARKER, &rows.concat())
}
