//! 図案「曲名」：掛けた曲の名前を同じ大きさで敷き詰め、年の数字を大きく抜く。
//!
//! どの曲名も途中で折らない。行の幅をそろえるため、描く前に字の幅（font.rs）で行に分ける。

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

use super::font::{digits_ink, text_width, REWIND_INK};
use super::{number, rough_width, ImageInput, Page, Slots};
use crate::export::html::html_escape;

/// 左右の余白と、中の幅
const LEFT: f64 = 48.0;
const WIDTH: f64 = 984.0;
/// 「Rewind」の上端と、大文字の高さ
const HEAD_TOP: f64 = 48.0;
const HEAD_HEIGHT: f64 = 205.0;
/// 曲名の壁の上端と高さ
const WALL_TOP: f64 = HEAD_TOP + HEAD_HEIGHT + 44.0;
const WALL_HEIGHT: f64 = 1326.0;
const WALL_BOTTOM: f64 = WALL_TOP + WALL_HEIGHT;
/// 年の 2 段の間
const YEAR_GAP: f64 = 40.0;
/// 曲名の字の大きさ（px）と、いちばん狭い行間（字の大きさに対して）
const SIZE_MIN: f64 = 24.0;
const SIZE_MAX: f64 = 42.0;
const LINE_HEIGHT: f64 = 1.2;
/// いちばん広い行間（字の大きさに対して）
const SPACING_MAX: f64 = 1.5;
/// いちばん長い行の、平均に対する長さの上限。これを超えると、短い行の字の間が空いて見える
const UNEVEN_MAX: f64 = 1.05;
/// これより長い曲名は「…」で切る（em）
const TITLE_MAX: f64 = 30.0;
const SEPARATOR: &str = " / ";

/// 壁に置く曲名
#[derive(Debug, Clone, PartialEq)]
struct Name {
    text: String,
    width: f64,
    /// よく掛けた順の番号
    rank: usize,
}

/// どの版にも付く、省いてよい書き足し（(Extended Mix) など）
fn trivial_suffix() -> &'static Regex {
    static CACHE: OnceLock<Regex> = OnceLock::new();
    CACHE.get_or_init(|| {
        let pattern = r"(?i)\s*[(\[](original|extended|club|radio|full|album|single)?\s*(club |vocal |length )?(mix|version|edit|original)[)\]]\s*$";
        Regex::new(pattern).unwrap_or_else(|e| panic!("正規表現の誤り: {e}"))
    })
}

fn clip(text: &str) -> String {
    if text_width(text) <= TITLE_MAX {
        return text.to_string();
    }
    let mut kept = String::new();
    let mut width = 0.0;
    for c in text.chars() {
        width += text_width(c.encode_utf8(&mut [0; 4]));
        if width > TITLE_MAX - 1.0 {
            break;
        }
        kept.push(c);
    }
    format!("{}…", kept.trim_end())
}

/// 曲名の一覧。songs は (曲名, よく掛けた順の番号)。同じ名前は 1 回だけ。(Extended Mix) などは、省くと別の版と同じ名前になるときだけ残す
fn names<'a>(songs: impl Iterator<Item = (&'a str, usize)>) -> Vec<Name> {
    let mut raw: Vec<(String, usize)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (title, rank) in songs {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        match seen.get(&title) {
            Some(index) => raw[*index].1 = raw[*index].1.min(rank),
            None => {
                seen.insert(title.clone(), raw.len());
                raw.push((title, rank));
            }
        }
    }
    let short: Vec<String> = raw
        .iter()
        .map(
            |(title, _)| match trivial_suffix().replace(title, "").trim() {
                "" => title.clone(),
                cut => cut.to_string(),
            },
        )
        .collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for title in &short {
        *counts.entry(title).or_default() += 1;
    }
    raw.iter()
        .zip(&short)
        .map(|((full, rank), short)| {
            let text = clip(if counts[short.as_str()] > 1 {
                full
            } else {
                short
            });
            Name {
                width: text_width(&text),
                text,
                rank: *rank,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Row {
    /// 区切りも入れた幅（em）
    width: f64,
    /// 曲名の番号と幅
    names: Vec<(usize, f64)>,
    /// 「ほか N 曲」を最後に置く行
    tail: bool,
}

/// 曲名を行に分けた結果
#[derive(Debug, Clone, Default, PartialEq)]
struct Rows {
    rows: Vec<Row>,
    /// いちばん長い行の幅（em）
    longest: f64,
}

impl Rows {
    /// 幅いっぱいになる字の大きさ
    fn size(&self) -> f64 {
        WIDTH / self.longest
    }

    /// 行間（字の大きさに対して）
    fn spacing(&self) -> f64 {
        WALL_HEIGHT / self.rows.len() as f64 / self.size()
    }

    /// いちばん長い行の、平均に対する長さ
    fn uneven(&self) -> f64 {
        let filled: f64 = self.rows.iter().map(|row| row.width).sum();
        self.longest * self.rows.len() as f64 / filled
    }

    /// 字の大きさ、行間、行のそろい方が、決めた範囲から外れている割合の合計。0 なら収まっている
    fn misfit(&self) -> f64 {
        let over = |value: f64, limit: f64| (value / limit - 1.0).max(0.0);
        over(self.size(), SIZE_MAX)
            + over(SIZE_MIN, self.size())
            + over(self.spacing(), SPACING_MAX)
            + over(self.uneven(), UNEVEN_MAX)
    }
}

/// 曲名を途中で折らずに、count 行へ分ける。長い曲名から順に、いちばん空いている行へ入れると、どの行もほぼ
/// 同じ幅になる。そのあと、いちばん長い行とほかの行の曲を入れ替えて、さらにそろえる。
/// widths は count 個以上。並びの番号（widths の添字）は、初めて掛けた順
fn share(widths: &[(usize, f64)], count: usize, tail: Option<f64>) -> Rows {
    let separator = text_width(SEPARATOR);
    let mut rows = vec![Row::default(); count];
    if let Some(width) = tail {
        rows[0].tail = true;
        rows[0].width = width + separator;
    }
    let mut sorted = widths.to_vec();
    sorted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    for (index, width) in sorted {
        if let Some(row) = rows.iter_mut().min_by(|a, b| a.width.total_cmp(&b.width)) {
            row.width += width + separator;
            row.names.push((index, width));
        }
    }
    let longest = |rows: &[Row]| {
        (0..rows.len())
            .rev()
            .max_by(|a, b| rows[*a].width.total_cmp(&rows[*b].width))
            .unwrap_or(0)
    };
    for _ in 0..400 {
        let x = longest(&rows);
        // (入れ替えた後の長いほう、行、x の中の位置、行の中の位置、差)
        let mut best: Option<(f64, usize, usize, usize, f64)> = None;
        for (y, row) in rows.iter().enumerate().filter(|(y, _)| *y != x) {
            for (p, from) in rows[x].names.iter().enumerate() {
                for (q, to) in row.names.iter().enumerate() {
                    let moved = from.1 - to.1;
                    if moved <= 0.0 {
                        continue;
                    }
                    let longer = (rows[x].width - moved).max(row.width + moved);
                    if longer < rows[x].width - 0.005 && best.is_none_or(|b| longer < b.0) {
                        best = Some((longer, y, p, q, moved));
                    }
                }
            }
        }
        let Some((_, y, p, q, moved)) = best else {
            break;
        };
        let (from, to) = (rows[x].names[p], rows[y].names[q]);
        rows[x].names[p] = to;
        rows[y].names[q] = from;
        rows[x].width -= moved;
        rows[y].width += moved;
    }
    // 行の中も、行の並びも、初めて掛けた順
    for row in &mut rows {
        row.names.sort_by_key(|name| name.0);
        row.width -= separator;
    }
    rows.sort_by_key(|row| (row.tail, row.names.first().map(|name| name.0)));
    let longest = rows.iter().map(|row| row.width).fold(0.0, f64::max);
    Rows { rows, longest }
}

struct Wall {
    rows: Rows,
    /// 載せきれなかった曲の数
    rest: usize,
    /// 同じ並びをくり返した回数
    repeat: usize,
}

/// 曲名の一覧を、壁に合う行に分ける
fn layout(names: &[Name]) -> Wall {
    let separator = text_width(SEPARATOR);
    let widths: Vec<(usize, f64)> = names.iter().map(|name| name.width).enumerate().collect();
    // いちばん小さい字のときの行数と、1 行の幅
    let most_rows = (WALL_HEIGHT / (SIZE_MIN * LINE_HEIGHT)).floor() as usize;
    let widest = WIDTH / SIZE_MIN;
    let room = (widest + separator) * most_rows as f64;
    let total: f64 = widths.iter().map(|(_, width)| width + separator).sum();
    let over = widths.len() > most_rows
        && (total > room || share(&widths, most_rows, None).longest > widest);
    if over {
        let mut popular = widths;
        popular.sort_by_key(|(index, _)| names[*index].rank);
        // 長い曲名ばかりだと、1 行に 1 曲で字が大きくなり、行が重なる。重ならなくなるまで行を減らす
        let mut count = most_rows;
        loop {
            let wall = layout_popular(&popular, count, (widest + separator) * count as f64);
            if wall.rows.spacing() >= LINE_HEIGHT || count == 1 {
                return wall;
            }
            count -= 1;
        }
    }
    // 曲がとても少ない人は、字が大きすぎず行間も空きすぎなくなるまで、同じ並びをくり返す。
    // どの回数でもぴったり合わなければ、いちばん近いもの
    let area = WIDTH * WALL_HEIGHT;
    let least = (area / (SPACING_MAX * SIZE_MAX * SIZE_MAX) / total).floor();
    let most = (area / (LINE_HEIGHT * SIZE_MIN * SIZE_MIN) / total).floor();
    let least = least.max(1.0) as usize;
    let mut best = (f64::INFINITY, 1, Rows::default());
    for repeat in least..=(most as usize).max(least) {
        let repeated: Vec<(usize, f64)> = (0..repeat)
            .flat_map(|turn| {
                let shift = turn * widths.len();
                widths
                    .iter()
                    .map(move |(index, width)| (index + shift, *width))
            })
            .collect();
        let rows = fit(&repeated);
        let misfit = rows.misfit();
        if misfit < best.0 {
            best = (misfit, repeat, rows);
        }
        if misfit <= 0.0 {
            break;
        }
    }
    Wall {
        rows: best.2,
        rest: 0,
        repeat: best.1,
    }
}

/// 行を増やすと字は大きく、行の間は狭くなる。行間が狭くなりすぎる手前までで、行の幅がそろう最後の行数にする
fn fit(widths: &[(usize, f64)]) -> Rows {
    let separator = text_width(SEPARATOR);
    let total: f64 = widths.iter().map(|(_, width)| width + separator).sum();
    let guess = (WALL_HEIGHT * total / (WIDTH * LINE_HEIGHT)).sqrt();
    let first = ((guess * 0.6).floor() as usize).clamp(1, widths.len());
    let mut best = share(widths, first, None);
    for count in first + 1..=widths.len() {
        let next = share(widths, count, None);
        if next.spacing() < LINE_HEIGHT {
            break;
        }
        // そろわない行数（曲名の長さが近いと、割り切れないときに起きる）は飛ばす
        if next.uneven() <= UNEVEN_MAX || next.uneven() < best.uneven() {
            best = next;
        }
    }
    best
}

/// 入りきらない人：よく掛けた曲から入るだけ載せる。壁の中の並びは、初めて掛けた順のまま。
/// popular はよく掛けた順
fn layout_popular(popular: &[(usize, f64)], count: usize, room: f64) -> Wall {
    let separator = text_width(SEPARATOR);
    let attempt = |shown: usize| {
        let tail = text_width(&rest_text(popular.len() - shown));
        share(&popular[..shown], count, Some(tail))
    };
    // 字の幅の合計が壁を超える数は、試すまでもなく入らない
    let mut used = 0.0;
    let possible = popular
        .iter()
        .take_while(|(_, width)| {
            used += width + separator;
            used <= room
        })
        .count();
    let mut fits = count.min(popular.len());
    let mut fails = (possible + 1).max(fits + 1);
    while fails - fits > 1 {
        let middle = (fits + fails) / 2;
        if attempt(middle).size() >= SIZE_MIN {
            fits = middle;
        } else {
            fails = middle;
        }
    }
    Wall {
        rows: attempt(fits),
        rest: popular.len() - fits,
        repeat: 1,
    }
}

fn rest_text(rest: usize) -> String {
    format!("ほか {} 曲", number(rest))
}

fn wall_svg(names: &[Name], wall: &Wall) -> String {
    let size = wall.rows.size();
    let step = WALL_HEIGHT / wall.rows.rows.len() as f64;
    let separator = format!(r#"<tspan class="s">{SEPARATOR}</tspan>"#);
    wall.rows
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let mut parts: Vec<String> = row
                .names
                .iter()
                .map(|(name, _)| html_escape(&names[name % names.len()].text))
                .collect();
            if row.tail {
                parts.push(rest_text(wall.rest));
            }
            format!(
                "<text x=\"{LEFT}\" y=\"{:.1}\" textLength=\"{WIDTH}\">{}</text>\n",
                WALL_TOP + index as f64 * step + size * 0.86,
                parts.join(&separator)
            )
        })
        .collect()
}

/// 幅いっぱいの大きな字。top は上端、height は大文字の高さ。1 の多い年は 1.35 倍までしか伸ばさない
fn big_text(text: &str, ink: (i32, i32), top: f64, height: f64) -> String {
    let size = height / 0.712;
    let (left, right) = (f64::from(ink.0) / 1000.0, f64::from(ink.1) / 1000.0);
    let stretch = (WIDTH / ((right - left) * size)).min(1.35);
    format!(
        r#"<text transform="translate({:.1} {:.1}) scale({stretch:.4} 1)" font-size="{size:.1}">{text}</text>"#,
        LEFT - left * size * stretch,
        top + height
    )
}

pub(super) fn draw(page: &Page, _: &ImageInput, slots: &mut Slots) -> Option<String> {
    let names = names(
        page.by_first
            .iter()
            .map(|index| (page.songs[*index].title.as_str(), *index)),
    );
    let wall = layout(&names);
    slots.html("wall_size", format!("{:.2}", wall.rows.size()));
    slots.html("wall", wall_svg(&names, &wall));

    slots.html(
        "rewind",
        big_text("Rewind", REWIND_INK, HEAD_TOP, HEAD_HEIGHT),
    );
    let year = usize::try_from(page.main_year()).unwrap_or(0);
    let height = (WALL_HEIGHT - 4.0 - YEAR_GAP) / 2.0;
    let digits =
        |two: usize, top: f64| big_text(&format!("{two:02}"), digits_ink(two), top, height);
    slots.html(
        "year",
        digits(year / 100 % 100, WALL_TOP) + &digits(year % 100, WALL_TOP + height + YEAR_GAP),
    );

    // 下の文字。1 段目に数、2 段目に DJ 名（左）と説明（右）。
    // DJ 名が長くて 36px でも説明の横に入らないときだけ、説明を 3 段目に下ろす
    let period = match page.year {
        Some(_) => "この 1 年".to_string(),
        None => format!(
            "{}–{} ",
            page.first.format("%Y/%m"),
            page.last.format("%Y/%m")
        ),
    };
    let note = format!("小さな文字は、{period}に掛けた曲");
    let beside_width = WIDTH - 40.0 - rough_width(&note) * 32.0;
    let fitting = |room: f64| {
        (room / (text_width(page.dj) * 1.15).max(1.0))
            .floor()
            .min(48.0)
    };
    let beside = page.dj.is_empty() || fitting(beside_width) >= 36.0;
    let dj_size = if beside {
        fitting(beside_width)
    } else {
        fitting(WIDTH).max(28.0)
    };
    let note_html = html_escape(&note);
    let (inline, below) = if beside {
        (format!("<i>{note_html}</i>"), String::new())
    } else {
        (
            String::new(),
            format!(r#"<p class="row k">{note_html}</p>"#),
        )
    };
    slots.html("note", inline);
    slots.html("note_below", below);
    slots.html("dj_size", dj_size.to_string());
    let height = WALL_BOTTOM + if beside { 240.0 } else { 296.0 };
    slots.html("height", height.to_string());
    slots.html("stats_top", (WALL_BOTTOM + 40.0).to_string());
    slots.html("dj_top", (WALL_BOTTOM + 148.0).to_string());
    slots.html("note_top", (WALL_BOTTOM + 210.0).to_string());

    let count = |value: usize, unit: &str| format!("<span><b>{}</b>{unit}</span>", number(value));
    let songs = count(page.songs.len(), "曲");
    slots.html(
        "stats",
        match page.djs {
            // 3 つ並べるので、組の説明は省く。曲や組と並べると何の回数か分からないので、DJ を付ける
            Some(djs) => format!(
                "{songs}{}<span>DJ<b>{}</b>回</span>",
                count(page.artists.len(), "組"),
                number(djs)
            ),
            None => songs + &count(page.artists.len(), "組のアーティスト"),
        },
    );
    (wall.repeat > 1).then(|| "曲が少ないので、同じ曲名をくり返しています。".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(titles: &[&str]) -> Vec<String> {
        let songs = titles
            .iter()
            .enumerate()
            .map(|(rank, title)| (*title, rank));
        names(songs).into_iter().map(|name| name.text).collect()
    }

    /// 長さのばらついた、別々の曲名
    fn many(count: usize) -> Vec<Name> {
        let titles: Vec<String> = (0..count)
            .map(|i| format!("{i} {}", "a".repeat(i * 7 % 23)))
            .collect();
        // よく掛けた順は、初めて掛けた順の逆にする
        names(
            titles
                .iter()
                .enumerate()
                .map(|(i, t)| (t.as_str(), count - i)),
        )
    }

    #[test]
    fn mix_names_are_kept_only_when_they_matter() {
        assert_eq!(list(&["Sun (Extended Mix)", "Moon"]), ["Sun", "Moon"]);
        assert_eq!(
            list(&["Sun (Extended Mix)", "Sun (Radio Edit)", "Moon [Club Mix]"]),
            ["Sun (Extended Mix)", "Sun (Radio Edit)", "Moon"]
        );
        assert_eq!(list(&["Sun (Taro Remix)"]), ["Sun (Taro Remix)"]);
        assert_eq!(list(&["Sun", "Sun ", "Sun"]), ["Sun"]);
        assert_eq!(list(&["(Original Mix)"]), ["(Original Mix)"]);
    }

    #[test]
    fn the_same_name_keeps_its_best_rank() {
        let got = names([("Sun", 5), ("Moon", 1), ("Sun", 0)].into_iter());
        assert_eq!((got[0].text.as_str(), got[0].rank), ("Sun", 0));
    }

    #[test]
    fn long_names_are_cut() {
        let cut = clip(&"長".repeat(50));
        assert!(cut.ends_with('…') && text_width(&cut) <= TITLE_MAX);
        assert_eq!(clip("short"), "short");
    }

    #[test]
    fn every_name_is_placed_once_when_they_fit() {
        for count in [120, 160, 200] {
            let names = many(count);
            let wall = layout(&names);
            assert_eq!((wall.rest, wall.repeat), (0, 1), "{count}");
            let mut placed: Vec<usize> = wall
                .rows
                .rows
                .iter()
                .flat_map(|row| row.names.iter().map(|name| name.0))
                .collect();
            placed.sort_unstable();
            assert_eq!(placed, (0..count).collect::<Vec<_>>());
            assert!(wall.rows.size() >= SIZE_MIN, "{count}");
            // 行の幅がそろっている（字を引き延ばしても目立たない）
            let shortest = wall
                .rows
                .rows
                .iter()
                .map(|row| row.width)
                .fold(f64::MAX, f64::min);
            assert!(wall.rows.longest / shortest < 1.1, "{count}");
        }
    }

    #[test]
    fn too_many_names_keep_the_popular_ones() {
        let names = many(5000);
        let wall = layout(&names);
        assert!(wall.rows.size() >= SIZE_MIN);
        let mut placed: Vec<usize> = wall
            .rows
            .rows
            .iter()
            .flat_map(|row| row.names.iter().map(|name| name.0))
            .collect();
        placed.sort_unstable();
        assert_eq!(placed.len() + wall.rest, 5000);
        // よく掛けた順は番号の逆なので、大きい番号だけが残る
        assert_eq!(placed, (wall.rest..5000).collect::<Vec<_>>());
        assert!(wall_svg(&names, &wall).contains(&rest_text(wall.rest)));
    }

    #[test]
    fn a_few_names_are_repeated() {
        let names = many(2);
        let wall = layout(&names);
        assert!(wall.repeat > 1);
        assert!(wall.rows.size() <= SIZE_MAX);
        let svg = wall_svg(&names, &wall);
        assert_eq!(svg.matches("<text").count(), wall.rows.rows.len());
    }

    /// 曲名の数と長さがどうでも、字は小さくなりすぎず、行の間も空きすぎない
    #[test]
    fn any_few_names_fill_the_wall() {
        let mut cases: Vec<(String, Vec<Name>)> = Vec::new();
        for title in ["X", "Strobe", "Around the World"] {
            cases.push((title.to_string(), names([(title, 0)].into_iter())));
        }
        // 長さの近い曲名、長さの違う 2 曲
        for length in (1..=60).step_by(3) {
            for count in [1, 2, 5, 13, 60] {
                let titles: Vec<String> = (0..count)
                    .map(|i| format!("{i:02}{}", "a".repeat(length)))
                    .collect();
                let list = names(titles.iter().map(|t| (t.as_str(), 0)));
                cases.push((format!("{count} 曲、{length} 字"), list));
            }
            let long = "a".repeat(length);
            let two = names([("Go", 0), (long.as_str(), 1)].into_iter());
            cases.push((format!("Go と {length} 字"), two));
        }
        for (label, names) in cases {
            let rows = layout(&names).rows;
            let (size, spacing) = (rows.size(), rows.spacing());
            // 長さがどれも同じ 60 曲は、割り切れる行数が少ないので、少しだけ範囲から外れる
            assert!((20.0..=50.0).contains(&size), "{label}: {size}");
            assert!((1.15..=2.1).contains(&spacing), "{label}: {spacing}");
            assert!(rows.uneven() < 1.25, "{label}: {}", rows.uneven());
        }
    }
}
