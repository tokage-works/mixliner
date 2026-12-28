//! Rewind（1 年のまとめ）の画像。同梱のテンプレート（templates/rewind）に、数えた結果と図形を差し込む（純粋関数）。
//!
//! セトリのテンプレート（`export/html.rs`）と違い、図案ごとに図形を計算するので、テンプレートと計算が 1 対 1 になる。
//! `{{名前}}` には HTML にした値がそのまま入る。

mod bpmkey;
mod font;
mod numbers;
mod record;
mod titles;

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use regex::Captures;

use super::entities;
use super::html::{html_escape, meta_content, parse_template_meta, placeholder_regex};
use crate::jscompat::py_strip;
use crate::keys::parse_key;
use crate::model::display_title;
use crate::ranking::{RankPeriod, Ranking};
use crate::rewind::{HeatmapUnit, Rewind};

/// 図案の名前。選ぶ欄に出す順。templates/rewind のファイル名と同じ
pub const DESIGNS: [&str; 4] = ["numbers", "record", "bpmkey", "titles"];

/// 選ぶ欄に出す名前の長さの上限（文字数）
const LABEL_MAX: usize = 40;

/// テンプレートの `<meta name="mixliner:label">`。無い、空、長すぎる、制御文字を含むときは None
pub fn template_label(text: &str) -> Option<String> {
    let raw = meta_content(text, "label")?;
    let unescaped = entities::unescape(&raw);
    let label = py_strip(&unescaped);
    let usable = !label.is_empty()
        && label.chars().count() <= LABEL_MAX
        && !label.chars().any(char::is_control);
    usable.then(|| label.to_string())
}

/// テンプレートの幅（`mixliner:width`）
pub fn template_width(text: &str) -> i64 {
    parse_template_meta(text).width
}

/// 画面で選べること
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageOptions {
    /// ヒートマップの 1 マス（図案 numbers だけ）
    pub heatmap: HeatmapUnit,
    /// DJ した回数を入れる
    pub djs: bool,
}

pub struct ImageInput<'a> {
    pub ranking: &'a Ranking,
    pub rewind: &'a Rewind,
    pub period: RankPeriod,
    /// 今日（表示の時刻帯）。これより後の日は、まだ来ていない日として描く
    pub today: NaiveDate,
    pub dj_name: &'a str,
    pub options: ImageOptions,
}

pub struct RewindImage {
    pub html: String,
    /// この期間の曲では図案がうまく出ないときの、画面に出す一言
    pub note: Option<String>,
}

/// 掛けた曲（同じ曲は 1 つ）
struct Song<'a> {
    title: String,
    artist: &'a str,
    /// 0 と読めない値は None
    bpm: Option<f64>,
    /// Alphanumeric の数字（1〜12）
    key: Option<u8>,
}

/// どの図案でも使う内容。曲は 1 曲以上ある
struct Page<'a> {
    /// よく掛けた順
    songs: Vec<Song<'a>>,
    /// 初めて掛けた順に並べた、songs の番号
    by_first: Vec<usize>,
    /// 掛けた曲の多い順。数え方は「まとめ」のよく掛けたアーティストと同じ（履歴ごとに同じ曲は 1 回）
    artists: Vec<&'a str>,
    /// 年の期間なら、その年
    year: Option<i32>,
    /// 期間の最初と最後の日。年の途中でも 12/31 まで
    first: NaiveDate,
    last: NaiveDate,
    today: NaiveDate,
    dj: &'a str,
    /// 出すときだけ。1 回以上
    djs: Option<usize>,
}

impl<'a> Page<'a> {
    fn new(input: &ImageInput<'a>) -> Self {
        let entries = &input.ranking.entries;
        let songs: Vec<Song> = entries
            .iter()
            .map(|entry| Song {
                title: display_title(&entry.track),
                artist: entry.track.artist.as_deref().map_or("", py_strip),
                bpm: entry.track.bpm.filter(|bpm| bpm.is_finite() && *bpm > 0.0),
                key: parse_key(entry.track.key.as_deref()).map(|key| key.number),
            })
            .collect();
        let mut by_first: Vec<usize> = (0..songs.len()).collect();
        by_first.sort_by_key(|index| entries[*index].first_start);

        let mut counts: HashMap<&str, usize> = HashMap::new();
        for (song, entry) in songs.iter().zip(entries) {
            if !song.artist.is_empty() {
                *counts.entry(song.artist).or_default() += entry.sets;
            }
        }
        let mut artists: Vec<(&str, usize)> = counts.into_iter().collect();
        artists.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));

        let range = &input.ranking.range;
        Page {
            songs,
            by_first,
            artists: artists.into_iter().map(|(name, _)| name).collect(),
            year: match input.period {
                RankPeriod::Year(year) => Some(year),
                RankPeriod::Recent => None,
            },
            first: range.first_day,
            last: range.last_day,
            today: input.today,
            dj: py_strip(input.dj_name),
            djs: Some(input.rewind.djs).filter(|djs| input.options.djs && *djs > 0),
        }
    }

    /// 掛けた曲の BPM の、いちばん遅い値と速い値
    fn bpm_range(&self) -> Option<(i64, i64)> {
        let known = || self.songs.iter().filter_map(|song| song.bpm);
        let low = known().reduce(f64::min)?;
        let high = known().reduce(f64::max)?;
        Some((low.round() as i64, high.round() as i64))
    }

    /// 見出しの「Rewind」に続ける期間。年なら「2026」、直近 1 年なら日付
    fn period_text(&self) -> String {
        match self.year {
            Some(year) => year.to_string(),
            None => self.dates(),
        }
    }

    fn dates(&self) -> String {
        format!(
            "{}–{}",
            self.first.format("%Y/%m/%d"),
            self.last.format("%Y/%m/%d")
        )
    }

    /// 1 つの数字で表すときの年。直近 1 年は最後の日の年
    fn main_year(&self) -> i32 {
        self.year.unwrap_or_else(|| self.last.year())
    }
}

/// テンプレートに差し込む値
#[derive(Default)]
struct Slots(HashMap<&'static str, String>);

impl Slots {
    /// 文字。HTML として逃がす
    fn text(&mut self, name: &'static str, value: &str) {
        self.0.insert(name, html_escape(value));
    }

    /// HTML か CSS の値。中に入れる曲名などは、作る側で逃がしておく
    fn html(&mut self, name: &'static str, value: String) {
        self.0.insert(name, value);
    }
}

/// `{{名前}}` を 1 回だけ置き換える（差し込んだ曲名の中の `{{…}}` は触らない）。知らない名前は空
fn fill(template: &str, slots: &Slots) -> String {
    placeholder_regex()
        .replace_all(template, |caps: &Captures| {
            slots.0.get(&caps[1]).cloned().unwrap_or_default()
        })
        .into_owned()
}

/// 3 桁ごとに区切る
fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// 文字の幅のめやす（em）。欧文は 0.56、ほかは 1
fn rough_width(text: &str) -> f64 {
    text.chars()
        .map(|c| if (c as u32) < 0x250 { 0.56 } else { 1.0 })
        .sum()
}

/// 要素の並び。値は逃がす
fn spans<'a>(names: impl Iterator<Item = &'a &'a str>) -> String {
    names
        .map(|name| format!("<span>{}</span>", html_escape(name)))
        .collect()
}

/// 曲の一覧の行（曲名とアーティスト）
fn song_rows(page: &Page, count: usize) -> String {
    page.songs
        .iter()
        .take(count)
        .map(|song| {
            format!(
                "<li><b>{}</b><small>{}</small></li>",
                html_escape(&song.title),
                html_escape(song.artist)
            )
        })
        .collect()
}

/// 曲が 1 つも無い期間の画像
const EMPTY: &str = r#"<!DOCTYPE html>
<html lang="ja">
<head>
<meta charset="utf-8">
<title>Rewind</title>
<style>
body { width: 1080px; margin: 0; padding: 64px; box-sizing: border-box; background: #101113; color: #f5f5f6; font-family: Bahnschrift, "Yu Gothic UI", Meiryo, sans-serif; }
h1 { margin: 0; font-size: 64px; font-weight: 600; }
p { margin: 24px 0 0; font-size: 32px; color: #a3a6ad; }
</style>
</head>
<body>
<h1>Rewind {{period}}</h1>
<p>この期間に掛けた曲はありません。</p>
</body>
</html>
"#;

/// 画像の HTML を作る。知らない図案の名前なら None
pub fn render_rewind_image(
    design: &str,
    template: &str,
    input: &ImageInput<'_>,
) -> Option<RewindImage> {
    let draw = match design {
        "numbers" => numbers::draw,
        "record" => record::draw,
        "bpmkey" => bpmkey::draw,
        "titles" => titles::draw,
        _ => return None,
    };
    let page = Page::new(input);
    let mut slots = Slots::default();
    slots.text("period", &page.period_text());
    slots.text("dj", page.dj);
    if page.songs.is_empty() {
        return Some(RewindImage {
            html: fill(EMPTY, &slots),
            note: None,
        });
    }
    let note = draw(&page, input, &mut slots);
    Some(RewindImage {
        html: fill(template, &slots),
        note,
    })
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::model::PlayedTrack;
    use crate::ranking::{period_range, rank};
    use crate::rewind::{rewind, Play};
    use crate::templates::bundled_rewind;

    const TOKYO: &str = "Asia/Tokyo";

    fn at(month: u32, day: u32, minute: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, month, day, 3, 0, 0).unwrap() + TimeDelta::minutes(minute)
    }

    fn track(content: &str, title: &str, at: DateTime<Utc>) -> PlayedTrack {
        let mut track = PlayedTrack::minimal(&format!("{content}-{at}"), at);
        track.history_id = Some(at.format("%m%d").to_string());
        track.content_id = Some(content.to_string());
        track.title = Some(title.to_string());
        track.artist = Some(format!("Artist {content}"));
        track.bpm = Some(128.0);
        track.key = Some("8A".to_string());
        track
    }

    /// 月に 1 回、songs 曲ずつ掛ける（1 時間以上続くので、12 回と数える）
    fn monthly(songs: usize) -> Vec<PlayedTrack> {
        let mut tracks = Vec::new();
        for month in 1..=12u32 {
            for i in 0..songs {
                let name = format!("{month}-{i}");
                let mut one = track(&name, &format!("Song {name}"), at(month, 10, i as i64 * 5));
                one.bpm = Some(90.0 + (i * 7 % 90) as f64);
                one.key = Some(format!("{}A", i % 12 + 1));
                tracks.push(one);
            }
        }
        tracks
    }

    struct Setup<'a> {
        period: RankPeriod,
        dj: &'a str,
        options: ImageOptions,
    }

    const PLAIN: Setup = Setup {
        period: RankPeriod::Year(2026),
        dj: "DJ 灯台",
        options: ImageOptions {
            heatmap: HeatmapUnit::Auto,
            djs: false,
        },
    };

    fn draw(design: &str, tracks: &[PlayedTrack], setup: &Setup) -> RewindImage {
        let now = Utc.with_ymd_and_hms(2026, 12, 28, 3, 0, 0).unwrap();
        let range = period_range(&setup.period, now, TOKYO).unwrap();
        let ranking = rank(tracks, range, 0, TOKYO);
        let plays: Vec<Play> = tracks.iter().map(Play::from).collect();
        let rewind = rewind(&plays, tracks, &setup.period, range, 0, TOKYO);
        let templates = bundled_rewind();
        let (_, template) = templates.iter().find(|(name, _)| *name == design).unwrap();
        let input = ImageInput {
            ranking: &ranking,
            rewind: &rewind,
            period: setup.period,
            today: NaiveDate::from_ymd_opt(2026, 12, 28).unwrap(),
            dj_name: setup.dj,
            options: setup.options,
        };
        render_rewind_image(design, template, &input).unwrap()
    }

    #[test]
    fn every_design_has_its_template() {
        let mut designs = DESIGNS.to_vec();
        designs.sort_unstable();
        let names: Vec<&str> = bundled_rewind().iter().map(|(name, _)| *name).collect();
        assert_eq!(names, designs);
        for (name, text) in bundled_rewind() {
            assert!(!text.contains('\r'), "{name}");
            assert!(template_label(&text).is_some(), "{name}");
            assert_eq!(template_width(&text), 1080, "{name}");
        }
    }

    /// テンプレートの差し込みの名前は、必ずどれかの計算が埋める（綴り違いで空にならない）
    #[test]
    fn every_placeholder_is_filled() {
        let tracks = monthly(20);
        let now = Utc.with_ymd_and_hms(2026, 12, 28, 3, 0, 0).unwrap();
        let range = period_range(&PLAIN.period, now, TOKYO).unwrap();
        let ranking = rank(&tracks, range, 0, TOKYO);
        let rewind = rewind(&[], &tracks, &PLAIN.period, range, 0, TOKYO);
        let input = ImageInput {
            ranking: &ranking,
            rewind: &rewind,
            period: PLAIN.period,
            today: range.last_day,
            dj_name: "",
            options: PLAIN.options,
        };
        let page = Page::new(&input);
        for (name, text) in bundled_rewind() {
            let mut slots = Slots::default();
            slots.text("period", "");
            slots.text("dj", "");
            match name {
                "numbers" => numbers::draw(&page, &input, &mut slots),
                "record" => record::draw(&page, &input, &mut slots),
                "bpmkey" => bpmkey::draw(&page, &input, &mut slots),
                _ => titles::draw(&page, &input, &mut slots),
            };
            for caps in placeholder_regex().captures_iter(&text) {
                assert!(slots.0.contains_key(&caps[1]), "{name}: {}", &caps[1]);
            }
            for slot in slots.0.keys() {
                let used = text.contains(&format!("{{{{{slot}}}}}"));
                assert!(used || *slot == "dj", "{name}: {slot} を使っていない");
            }
        }
    }

    #[test]
    fn texts_are_escaped_and_left_as_they_are() {
        let mut tracks = monthly(6);
        // {{dj}} は差し込みの書き方だが、曲名の中では文字のまま出す
        tracks.push(track("x", "<b>&{{dj}}", at(3, 3, 0)));
        for design in DESIGNS {
            let setup = Setup {
                dj: "DJ <A>",
                ..PLAIN
            };
            let html = draw(design, &tracks, &setup).html;
            assert!(!html.contains("<b>&"), "{design}");
            assert!(!html.contains("<A>"), "{design}");
            assert!(html.contains("DJ &lt;A&gt;"), "{design}");
        }
        let html = draw("titles", &tracks, &PLAIN).html;
        assert!(html.contains("&lt;b&gt;&amp;{{dj}}"), "{html}");
    }

    #[test]
    fn the_number_of_djs_is_shown_only_when_asked() {
        let tracks = monthly(20);
        let marks = [
            ("numbers", "12<i>sets</i>"),
            ("record", "DJ した回数"),
            ("bpmkey", "<b class=\"dj-count\">12</b>回"),
            ("titles", "DJ<b>12</b>回"),
        ];
        for (design, mark) in marks {
            let mut setup = PLAIN;
            assert!(
                !draw(design, &tracks, &setup).html.contains(mark),
                "{design}"
            );
            setup.options.djs = true;
            assert!(
                draw(design, &tracks, &setup).html.contains(mark),
                "{design}"
            );
            // 1 回も無ければ、頼んでも出さない
            let short = &tracks[..2];
            let html = draw(design, short, &setup).html;
            assert!(
                !html.contains("<i>sets</i>") && !html.contains("回<"),
                "{design}"
            );
        }
    }

    #[test]
    fn the_heatmap_unit_can_be_chosen() {
        let tracks = monthly(20);
        let caption = |heatmap| {
            let mut setup = PLAIN;
            setup.options.heatmap = heatmap;
            let html = draw("numbers", &tracks, &setup).html;
            let start = html.find("DJ time by ")? + "DJ time by ".len();
            html[start..].split('<').next().map(str::to_string)
        };
        // 月に 1 回なので、自動では月になる
        assert_eq!(caption(HeatmapUnit::Auto).as_deref(), Some("month"));
        assert_eq!(caption(HeatmapUnit::Day).as_deref(), Some("day"));
        assert_eq!(caption(HeatmapUnit::Week).as_deref(), Some("week"));
        assert_eq!(caption(HeatmapUnit::Month).as_deref(), Some("month"));
        assert_eq!(caption(HeatmapUnit::Off), None);
    }

    #[test]
    fn sparse_and_broken_data_still_draw() {
        let mut nothing_known = monthly(3);
        for track in &mut nothing_known {
            track.bpm = Some(0.0);
            track.key = None;
            track.artist = None;
        }
        let mut nan = monthly(1);
        nan[0].bpm = Some(f64::NAN);
        nan[1].bpm = Some(-5.0);
        let long = [track("l", &"長い名前".repeat(80), at(5, 5, 0))];
        for (label, tracks) in [
            ("空", &[][..]),
            ("1 曲", &monthly(1)[..1]),
            ("BPM もキーもアーティストも無い", &nothing_known),
            ("読めない BPM", &nan),
            ("長い名前", &long),
        ] {
            for design in DESIGNS {
                for period in [RankPeriod::Year(2026), RankPeriod::Recent] {
                    let setup = Setup {
                        period,
                        dj: "",
                        ..PLAIN
                    };
                    let html = draw(design, tracks, &setup).html;
                    assert!(
                        !html.contains("NaN") && !html.contains("inf"),
                        "{design} {label}"
                    );
                    assert_eq!(html.contains("掛けた曲はありません"), tracks.is_empty());
                }
            }
        }
    }

    #[test]
    fn designs_that_do_not_suit_the_songs_say_so() {
        let few = &monthly(1)[..3];
        assert!(draw("bpmkey", few, &PLAIN).note.is_some());
        assert!(draw("titles", few, &PLAIN).note.is_some());
        let many = monthly(20);
        for design in DESIGNS {
            assert_eq!(draw(design, &many, &PLAIN).note, None, "{design}");
        }
        // 半分より多くの曲で、キーが分からない
        let mut half = many;
        for track in half.iter_mut().take(130) {
            track.key = Some("?".to_string());
        }
        assert!(draw("bpmkey", &half, &PLAIN).note.is_some());
    }

    #[test]
    fn artists_are_counted_like_the_summary() {
        // A は同じ履歴で同じ曲を 3 回（1 と数える）、B は 2 つの履歴で 1 回ずつ（2 と数える）
        let mut tracks = vec![
            track("a", "A", at(1, 1, 0)),
            track("a", "A", at(1, 1, 5)),
            track("a", "A", at(1, 1, 10)),
            track("b", "B", at(1, 1, 15)),
            track("b", "B", at(2, 1, 0)),
        ];
        tracks[1].artist = Some(" Artist a ".to_string());
        let html = draw("numbers", &tracks, &PLAIN).html;
        assert!(
            html.contains("<span>Artist b</span><span>Artist a</span>"),
            "{html}"
        );
    }

    #[test]
    fn numbers_are_grouped_by_three_digits() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1000), "1,000");
        assert_eq!(number(1234567), "1,234,567");
    }
}
