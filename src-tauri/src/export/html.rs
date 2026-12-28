//! HTML のセトリ。自作の小さなテンプレートで差し込む。
//!
//! Python の `re`（str のパターン）と `regex` クレートの違いは次のようにそろえている。
//! - `\s` は Unicode の空白に加えて `\x1c`〜`\x1f` を含む（Python の `str.isspace` と同じ）ので
//!   `WS` を使う。
//! - バックリファレンス（`\1`）は使えないので、引用符ごとの選択肢に書き分ける。
//! - IGNORECASE の `i` は `ı`（U+0131）と `İ`（U+0130）にも一致する（Python のみの特例）ので足す。

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use regex::{Captures, Regex};

use crate::export::common::{
    build_entries, make_file_name, py_format_g, shortest_digits, ExportError, ExportRequest,
    ExportResult, Layout,
};
use crate::export::entities;
use crate::jscompat::{is_py_whitespace, py_strip};
use crate::keys::{format_key, key_parts};
use crate::model::{display_line, display_title};
use crate::timing::{format_clock, format_local, format_offset, to_local};

/// Python の `\s`（str）と同じ集合の文字クラス
const WS: &str = r"[\s\x{1C}-\x{1F}]";
const LAYOUT_MIN: i64 = 16;
const LAYOUT_MAX: i64 = 8000;
const WIDTH_MIN: i64 = 320;
const WIDTH_MAX: i64 = 4000;
const WIDTH_DEFAULT: i64 = 1080;
/// ブロックの位置に差し込む目印（テンプレートに現れない文字を使う）
pub(crate) const MARKER: &str = "\u{0}tracks\u{0}";
/// テンプレートのファイルの上限。これを超えるものは一覧に出さない
pub const MAX_TEMPLATE_BYTES: u64 = 1024 * 1024;

/// テンプレートのどこでも使える名前と、その意味。AI への依頼文（template_ai.rs）に載せる。
/// `render_html` が差し込む名前と同じにする（下の試験が確かめる）
#[rustfmt::skip]
pub const COMMON_FIELDS: &[(&str, &str)] = &[
    ("title", "セットのタイトル"),
    ("date", "日付（例：2026-11-21）"),
    ("set_start", "セットの開始時刻（例：22:00）。日付の横に、data-col=\"set_start\" を付けて出す"),
    ("dj", "DJ 名（空のことがある）"),
    ("track_count", "曲数"),
    ("time_zone", "時刻帯（例：Asia/Tokyo）"),
    ("played_time_sec", "開始時刻を求めるときに使った秒数（記録用）"),
    ("played_time_source", "その秒数の出どころ（記録用）"),
    ("exported_at", "書き出した日時（記録用）"),
    ("tool_version", "アプリの版（記録用）"),
];

/// 曲の繰り返し（`<!--tracks-->` の中）だけで使える名前と、その意味。扱いは COMMON_FIELDS と同じ
#[rustfmt::skip]
pub const ROW_FIELDS: &[(&str, &str)] = &[
    ("index", "曲の番号（1 から）"),
    ("title", "曲名"),
    ("artist", "アーティスト"),
    ("line", "「アーティスト - 曲名」の 1 行"),
    ("offset", "セットの始まりからの経過（例：4:22、1 時間を超えると 1:02:33）"),
    ("start", "曲の開始時刻（例：22:04）"),
    ("clock", "秒まで入った開始時刻（例：22:04:22）"),
    ("album", "アルバム"),
    ("genre", "ジャンル"),
    ("label", "レーベル"),
    ("bpm", "BPM（整数）"),
    ("bpm_exact", "BPM（小数まで）"),
    ("key", "キー（例：8A）"),
    ("key_num", "キーの数字の部分（例：8）"),
    ("key_letter", "キーの文字の部分（例：A）"),
    ("length", "曲の長さ（例：5:07）"),
    ("rating", "評価（例：★★★☆☆）"),
    ("artwork", "アートワークの画像。<img src=\"{{artwork}}\" alt=\"\"> の形で使う（無ければ空）"),
    ("remixer", "リミキサー"),
    ("composer", "作曲者"),
    ("original_artist", "オリジナルアーティスト"),
    ("year", "リリース年"),
    ("play_count", "再生回数"),
    ("my_tag", "マイタグ（「 / 」区切り）"),
    ("comment", "コメント"),
];

fn compile(pattern: &str) -> Regex {
    // 固定の部品から作る正規表現なので、コンパイルは失敗しない
    Regex::new(pattern).expect("固定の正規表現")
}

pub(crate) fn block_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        compile(
            &[
                "(?s)<!--",
                WS,
                "*tracks",
                WS,
                "*-->(.*?)<!--",
                WS,
                "*/tracks",
                WS,
                "*-->",
            ]
            .concat(),
        )
    })
}

pub(crate) fn placeholder_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| compile(&[r"\{\{", WS, r"*([A-Za-z0-9_]+)", WS, r"*\}\}"].concat()))
}

fn artwork_placeholder_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| compile(&[r"\{\{", WS, r"*artwork", WS, r"*\}\}"].concat()))
}

fn head_close_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| compile(&["(?i)</head", WS, "*>"].concat()))
}

fn newlines_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| compile(r"[ \t]*(?:\r\n|\r|\n)[ \t]*"))
}

/// Python の `\w`（str）に近い判定。英数字と `_`。
/// （結合文字などの一部は Python と一致しない。文字参照の名前の判定だけに使う）
fn is_word_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn is_column_id(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b == b'_' || b.is_ascii_lowercase())
}

/// Python の `html.escape(text, quote=True)`
pub fn html_escape(text: &str) -> String {
    // 置き換える文字が無ければ、そのまま写す（アートワークの data URI は 1 つで数百 KB ある）
    if !text
        .bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// テンプレートとして使えない理由。使えるときは None。
pub fn template_problem(text: &str) -> Option<String> {
    if text.contains(MARKER) {
        return Some("テンプレートに使えない文字が含まれています".to_string());
    }
    if block_regex().captures_iter(text).count() != 1 {
        return Some(
            "テンプレートには <!--tracks-->...<!--/tracks--> が 1 つだけ必要です".to_string(),
        );
    }
    None
}

/// テンプレートの `<meta name="mixliner:...">` から読んだ情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateMeta {
    pub width: i64,
    /// (列の id, 画面に出すラベル)
    pub columns: Vec<(String, String)>,
    /// 既定で隠す列の id
    pub hidden: BTreeSet<String>,
}

/// `<meta name="mixliner:NAME" content="...">` の content。引用符は " か '。
/// 前の名前のときに作ったテンプレートの `rsr:NAME` も読む。
fn meta_regex(name: &str) -> Regex {
    // IGNORECASE の i は、Python では ı と İ にも一致する
    let name = name.replace('i', "[iıİ]");
    let quoted = |q: char| format!("{q}(?:mixliner|rsr):{name}{q}");
    compile(&format!(
        "(?is)<meta{WS}+name{WS}*={WS}*(?:{}|{}){WS}+content{WS}*={WS}*(?:\"(.*?)\"|'(.*?)')",
        quoted('"'),
        quoted('\'')
    ))
}

pub(crate) fn meta_content(text: &str, name: &str) -> Option<String> {
    static WIDTH: OnceLock<Regex> = OnceLock::new();
    static COLUMNS: OnceLock<Regex> = OnceLock::new();
    static HIDDEN: OnceLock<Regex> = OnceLock::new();
    static GROUP: OnceLock<Regex> = OnceLock::new();
    static LABEL: OnceLock<Regex> = OnceLock::new();
    let cell = match name {
        "label" => &LABEL,
        "width" => &WIDTH,
        "columns" => &COLUMNS,
        "group" => &GROUP,
        _ => &HIDDEN,
    };
    let caps = cell.get_or_init(|| meta_regex(name)).captures(text)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str().to_string())
}

/// `(?:&#?\w+;|[^;])+` の findall。区切りの `;` と、`&amp;` のような文字参照の `;` を区別する。
fn column_parts(text: &str) -> Vec<&str> {
    // 文字参照の形（& に続く #? \w+ ;）なら、その終わりの位置
    let entity_end = |start: usize| -> Option<usize> {
        let rest = text[start + 1..]
            .strip_prefix('#')
            .map_or(start + 1, |_| start + 2);
        let word_len: usize = text[rest..]
            .chars()
            .take_while(|c| is_word_char(*c))
            .map(char::len_utf8)
            .sum();
        (word_len > 0 && text[rest + word_len..].starts_with(';')).then_some(rest + word_len + 1)
    };
    let mut parts = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if text[i..].starts_with(';') {
            i += 1;
            continue;
        }
        let start = i;
        while let Some(c) = text[i..].chars().next() {
            if c == '&' {
                if let Some(end) = entity_end(i) {
                    i = end;
                    continue;
                }
            }
            if c == ';' {
                break;
            }
            i += c.len_utf8();
        }
        parts.push(&text[start..i]);
    }
    parts
}

/// グループの名前の長さの上限（文字数）
pub const TEMPLATE_GROUP_MAX: usize = 40;

/// `<meta name="mixliner:group" content="...">` のグループの名前（テンプレートの一覧の見出し）。
/// 無い、空、長すぎる、制御文字を含むものは None。出力には関わらない。
pub fn template_group(text: &str) -> Option<String> {
    let raw = meta_content(text, "group")?;
    let unescaped = entities::unescape(&raw);
    let label = py_strip(&unescaped);
    let usable = !label.is_empty()
        && label.chars().count() <= TEMPLATE_GROUP_MAX
        && !label.chars().any(char::is_control);
    usable.then(|| label.to_string())
}

pub fn parse_template_meta(text: &str) -> TemplateMeta {
    let mut width = WIDTH_DEFAULT;
    if let Some(raw) = meta_content(text, "width") {
        let digits = py_strip(&raw);
        // 数字は ASCII だけ（Python の `\d` は他の文字体系の数字も通す）
        if (1..=6).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
            let value: i64 = digits.parse().unwrap_or(WIDTH_DEFAULT);
            width = value.clamp(WIDTH_MIN, WIDTH_MAX);
        }
    }
    let mut columns: Vec<(String, String)> = Vec::new();
    if let Some(raw) = meta_content(text, "columns").filter(|raw| !raw.is_empty()) {
        for part in column_parts(&raw) {
            let Some((col_id, label)) = part.split_once('=') else {
                continue;
            };
            let col_id = py_strip(col_id);
            if !is_column_id(col_id) || columns.iter().any(|(existing, _)| existing == col_id) {
                continue;
            }
            columns.push((
                col_id.to_string(),
                py_strip(&entities::unescape(label)).to_string(),
            ));
        }
    }
    let raw_hidden = meta_content(text, "hidden").unwrap_or_default();
    let hidden = raw_hidden
        .split(is_py_whitespace)
        .filter(|h| !h.is_empty() && columns.iter().any(|(id, _)| id == h))
        .map(str::to_string)
        .collect();
    TemplateMeta {
        width,
        columns,
        hidden,
    }
}

fn hidden_style(hidden: &BTreeSet<String>, meta: &TemplateMeta) -> String {
    // BTreeSet は文字列の昇順（Python の sorted と同じ）
    let ids: Vec<&String> = hidden
        .iter()
        .filter(|h| meta.columns.iter().any(|(id, _)| id == *h) && is_column_id(h))
        .collect();
    if ids.is_empty() {
        return String::new();
    }
    let selectors: Vec<String> = ids.iter().map(|h| format!("[data-col=\"{h}\"]")).collect();
    format!(
        "<style data-mixliner-hidden>{}{{display:none!important}}</style>",
        selectors.join(",")
    )
}

fn valid_px(value: i64) -> bool {
    (LAYOUT_MIN..=LAYOUT_MAX).contains(&value)
}

/// 列幅などの固定。条件を満たす項目がなければ空。
fn layout_style(layout: Option<&Layout>) -> String {
    let Some(layout) = layout else {
        return String::new();
    };
    let mut rules: Vec<String> = Vec::new();
    for (col_id, width) in &layout.widths {
        if is_column_id(col_id) && valid_px(*width) {
            rules.push(format!(
                "th[data-col=\"{col_id}\"]{{width:{width}px!important;min-width:{width}px!important;max-width:{width}px!important}}"
            ));
        }
    }
    if let Some(width) = layout.table_width.filter(|w| valid_px(*w)) {
        rules.push(format!("table{{width:{width}px!important}}"));
    }
    if let Some(width) = layout.body_width.filter(|w| valid_px(*w)) {
        rules.push(format!("body{{width:{width}px!important}}"));
    }
    if rules.is_empty() {
        return String::new();
    }
    format!("<style data-mixliner-layout>{}</style>", rules.concat())
}

/// 10 進の数字の文字列に 1 を足す。
fn increment_digits(digits: &str) -> String {
    let mut out: Vec<u8> = digits.bytes().collect();
    for b in out.iter_mut().rev() {
        if *b == b'9' {
            *b = b'0';
        } else {
            *b += 1;
            return String::from_utf8_lossy(&out).into_owned();
        }
    }
    format!("1{}", String::from_utf8_lossy(&out))
}

/// `str(Decimal(str(bpm)).quantize(Decimal(1), rounding=ROUND_HALF_UP))`。
/// float の文字列表現（最短の桁）を 10 進として、小数第 1 位を四捨五入する（負の値は絶対値で丸める）。
fn round_bpm(bpm: Option<f64>) -> String {
    let Some(x) = bpm else {
        return String::new();
    };
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        // Python では Decimal の例外になる値。DB には入らないので空にする
        return String::new();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let (digits, exp) = if x == 0.0 {
        ("0".to_string(), 0)
    } else {
        shortest_digits(x.abs())
    };
    let n = digits.len() as i32;
    // 値 = 0.DIGITS × 10^decpt。整数部の数字と、小数第 1 位の数字
    let decpt = exp + 1;
    let (int_part, first_fraction) = if decpt <= 0 {
        (
            String::new(),
            if decpt == 0 {
                digits.as_bytes()[0]
            } else {
                b'0'
            },
        )
    } else if decpt >= n {
        (
            format!("{digits}{}", "0".repeat((decpt - n) as usize)),
            b'0',
        )
    } else {
        let split = decpt as usize;
        (digits[..split].to_string(), digits.as_bytes()[split])
    };
    let int_part = if int_part.is_empty() {
        "0".to_string()
    } else {
        int_part
    };
    let rounded = if first_fraction >= b'5' {
        increment_digits(&int_part)
    } else {
        int_part
    };
    // 0 だけの桁は 1 つにそろえる（Decimal の整数は先頭に 0 を付けない）
    let trimmed = rounded.trim_start_matches('0');
    let body = if trimmed.is_empty() { "0" } else { trimmed };
    format!("{sign}{body}")
}

/// 1 回の走査で置き換える（値の中の {{x}} は展開しない）。未知の名前は空にする。
pub(crate) fn substitute(text: &str, values: &HashMap<&str, String>) -> String {
    placeholder_regex()
        .replace_all(text, |caps: &Captures| {
            html_escape(values.get(&caps[1]).map_or("", String::as_str))
        })
        .into_owned()
}

pub fn render_html(
    request: &ExportRequest,
    template_text: Option<&str>,
) -> Result<ExportResult, ExportError> {
    let template_text = match template_text {
        Some(text) if !text.is_empty() => text,
        _ => return Err(ExportError("HTML のテンプレートがありません".to_string())),
    };
    if let Some(problem) = template_problem(template_text) {
        return Err(ExportError(problem));
    }
    let row_block = block_regex()
        .captures(template_text)
        .and_then(|caps| caps.get(1))
        .map_or("", |m| m.as_str());

    let entries = build_entries(request)?;
    let meta = parse_template_meta(template_text);
    let first_local = to_local(entries[0].start_utc, request.zone_name);
    let date = first_local.format("%Y-%m-%d").to_string();
    let mut common: HashMap<&str, String> = HashMap::new();
    common.insert(
        "title",
        request
            .title
            .map_or_else(|| format!("Setlist {date}"), str::to_string),
    );
    common.insert("date", date);
    // セットの開始時刻（最初の曲の開始。日付と同じ曲から取る）。テンプレートは日付の横に出す
    common.insert("set_start", first_local.format("%H:%M").to_string());
    common.insert("time_zone", request.zone_name.to_string());
    common.insert("played_time_sec", request.played_time.seconds.to_string());
    common.insert(
        "played_time_source",
        request.played_time.source.as_str().to_string(),
    );
    common.insert("track_count", entries.len().to_string());
    common.insert(
        "exported_at",
        format_local(request.exported_at_utc, request.zone_name),
    );
    common.insert("tool_version", request.tool_version.to_string());
    common.insert("dj", request.dj_name.to_string());

    // アートワークは {{artwork}} が行のブロックにあるときだけ読む
    let artwork_loader = request
        .artwork
        .filter(|_| artwork_placeholder_regex().is_match(row_block));
    let hours = entries.iter().any(|e| e.offset_sec >= 3600.0);
    let mut rows: Vec<String> = Vec::new();
    for e in &entries {
        let t = e.track;
        let artwork = artwork_loader
            .and_then(|load| load(t.image_path.as_deref()))
            .unwrap_or_default();
        let rating = t.rating.map_or_else(String::new, |r| {
            let stars = r.clamp(0, 5) as usize;
            "★".repeat(stars) + &"☆".repeat(5 - stars)
        });
        let (key_num, key_letter) = key_parts(t.key.as_deref(), request.key_notation);
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let number = |value: Option<i64>| value.map_or_else(String::new, |n| n.to_string());
        let mut values = common.clone();
        values.insert("index", e.index.to_string());
        values.insert("offset", format_offset(e.offset_sec, hours));
        values.insert("clock", format_clock(e.start_utc, request.zone_name));
        values.insert("title", display_title(t));
        values.insert("artist", text(&t.artist));
        values.insert("line", display_line(t));
        values.insert("album", text(&t.album));
        values.insert("genre", text(&t.genre));
        values.insert("bpm", round_bpm(t.bpm));
        values.insert("bpm_exact", t.bpm.map_or_else(String::new, py_format_g));
        values.insert("key", format_key(t.key.as_deref(), request.key_notation));
        values.insert("key_num", key_num);
        values.insert("key_letter", key_letter);
        values.insert("remixer", text(&t.remixer));
        values.insert("composer", text(&t.composer));
        values.insert("original_artist", text(&t.original_artist));
        values.insert(
            "comment",
            newlines_regex()
                .replace_all(t.comment.as_deref().unwrap_or(""), " ")
                .into_owned(),
        );
        values.insert("year", number(t.release_year));
        values.insert("play_count", number(t.play_count));
        values.insert("my_tag", t.my_tags.join(" / "));
        values.insert(
            "start",
            to_local(e.start_utc, request.zone_name)
                .format("%H:%M")
                .to_string(),
        );
        values.insert(
            "length",
            match t.length_seconds {
                Some(length) if length > 0.0 => format_offset(length, false),
                _ => String::new(),
            },
        );
        values.insert("rating", rating);
        values.insert("label", text(&t.label));
        values.insert("artwork", artwork);
        rows.push(substitute(row_block, &values));
    }

    // ブロックの外側だけを置き換えてから、目印の位置に行を入れる（出力済みの行を再走査しない）
    let outer = block_regex().replace_all(template_text, |_: &Captures| MARKER);
    let mut text = substitute(&outer, &common).replace(MARKER, &rows.concat());
    let hidden = request.hidden_columns.unwrap_or(&meta.hidden);
    let style = hidden_style(hidden, &meta) + &layout_style(request.layout);
    if !style.is_empty() {
        let pos = head_close_regex().find(&text).map_or(0, |m| m.start());
        text.insert_str(pos, &style);
    }
    Ok(ExportResult {
        text,
        warnings: Vec::new(),
        file_name: make_file_name(request, "html", "")?,
        encoding: "utf-8",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_lists_match_what_render_html_inserts() {
        let source = include_str!("html.rs");
        let source = &source[..source.find("#[cfg(test)]").unwrap()];
        let inserted = |receiver: &str| -> BTreeSet<String> {
            Regex::new(&format!(r#"\b{receiver}\.insert\(\s*"([a-z_]+)""#))
                .unwrap()
                .captures_iter(source)
                .map(|caps| caps[1].to_string())
                .collect()
        };
        let listed = |fields: &[(&str, &str)]| -> BTreeSet<String> {
            fields.iter().map(|(name, _)| name.to_string()).collect()
        };
        assert_eq!(inserted("common"), listed(COMMON_FIELDS));
        assert_eq!(inserted("values"), listed(ROW_FIELDS));
    }

    #[test]
    fn html_escape_matches_python() {
        assert_eq!(
            html_escape("a&b<c>d\"e'f"),
            "a&amp;b&lt;c&gt;d&quot;e&#x27;f"
        );
        assert_eq!(html_escape("&amp;"), "&amp;amp;");
        assert_eq!(html_escape("日本語"), "日本語");
    }

    #[test]
    fn round_bpm_matches_python_decimal_half_up() {
        // 期待値は Python の str(Decimal(str(bpm)).quantize(Decimal(1), rounding=ROUND_HALF_UP))
        let cases: &[(Option<f64>, &str)] = &[
            (None, ""),
            (Some(0.5), "1"),
            (Some(128.5), "129"),
            (Some(2.5), "3"),
            (Some(127.49999), "127"),
            (Some(1e-7), "0"),
            (Some(121.5), "122"),
            (Some(121.49), "121"),
            (Some(128.0), "128"),
            (Some(120.5), "121"),
            (Some(99.5), "100"),
            (Some(999.5), "1000"),
            (Some(0.0), "0"),
            (Some(-0.0), "-0"),
            (Some(-0.4), "-0"),
            (Some(-0.5), "-1"),
            (Some(-127.5), "-128"),
            (Some(1e16), "10000000000000000"),
            (Some(174.0), "174"),
            (Some(0.05), "0"),
            (Some(2.675), "3"),
        ];
        for (bpm, expected) in cases {
            assert_eq!(round_bpm(*bpm), *expected, "{bpm:?}");
        }
    }

    #[test]
    fn column_parts_split_on_bare_semicolons_only() {
        assert_eq!(
            column_parts("artwork=アート;start=開始 &amp; 時刻;Bad=x;a-b=y"),
            ["artwork=アート", "start=開始 &amp; 時刻", "Bad=x", "a-b=y"]
        );
        assert_eq!(column_parts(";;a;&#38;b;&;c"), ["a", "&#38;b", "&", "c"]);
        assert_eq!(column_parts(""), Vec::<&str>::new());
    }

    #[test]
    fn meta_accepts_either_quote_and_ignores_case() {
        let meta = parse_template_meta(
            "<META  NAME = 'mixliner:Columns' CONTENT = 'a=A;b=B'>\
             <meta name=\"mixliner:HIDDEN\" content='b'>\
             <meta name='mixliner:width\" content=\"900\">",
        );
        assert_eq!(meta.columns.len(), 2);
        assert_eq!(meta.hidden.iter().collect::<Vec<_>>(), ["b"]);
        // 開きと閉じの引用符が違う name は読まない
        assert_eq!(meta.width, WIDTH_DEFAULT);
    }
}
