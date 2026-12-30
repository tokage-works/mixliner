//! アプリ設定（userData/settings.json）の読み書き。
//!
//! 既定値はコードに持ち、ファイルには変更した値だけでなく全体を保存する。
//! 前の版（v0.1.0 の Python 版を含む）が書いたファイルは読める。知らないキーは無視し、無いキーは既定値にする。
//! ここで書いたファイルを前の版が読めることは求めない（2026-11-26 に Python 版との互換をやめた）。
//! 書き方はキー名が camelCase、indent 2、末尾に改行。型は厳しく見る（int だけを受ける項目は、
//! true や 15.0 を不正として base のままにする）。

use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use crate::jscompat::{is_js_whitespace, py_strip};
use crate::json_file::{read_json_detailed, write_file_atomic, JsonRead};
use crate::logs;
use crate::rewind::HeatmapUnit;
use crate::timing::{is_known_zone, DEFAULT_TIME_ZONE};

/// rekordbox の再生時間設定の範囲（設定ファイルの正規表現と同じく 4 桁まで）
pub const PLAYED_TIME_MAX: i64 = 9999;
/// DJ 名の最大の文字数（コードポイント数）
pub const DJ_NAME_MAX: usize = 200;

/// DJ 名を整える（前後の空白を除き、DJ_NAME_MAX 文字まで）。設定と JSON の書き出しで共通。
pub fn clean_dj_name(text: &str) -> String {
    py_strip(text).chars().take(DJ_NAME_MAX).collect()
}
pub const PREVIEW_LAYOUT_MAX_TEMPLATES: usize = 50;
pub const PREVIEW_COLUMNS_MAX: usize = 64;
pub const PREVIEW_WIDTH_MIN: i64 = 16;
pub const PREVIEW_WIDTH_MAX: i64 = 2000;
pub const KEY_NOTATIONS: [&str; 2] = ["alphanumeric", "classic"];
/// Rewind「夜明けまで」の背景。先頭が既定。
pub const REWIND_BACKGROUNDS: [&str; 3] = ["night", "noon", "dusk"];
/// よく掛けた曲のテキストに出せる件数
pub const RANKING_COUNTS: [i64; 3] = [10, 20, 30];

/// 鍵の取得元は https の URL だけ（Now Playing の settings.py と同じ判定）。
/// Python 版は `https://[^JS空白]+` を大文字小文字を区別せず（ASCII のみ）全体一致で調べている。
///
/// rb/key/key_sources.rs の `is_https` とは別の規則（まとめない）。こちらは設定に保存する値を選ぶので、
/// `https://` で始まり、空白を含まない形だけを通す。`is_https` は取得の直前とリダイレクト先に使う
/// `urlsplit` 相当の判定で、先頭の空白やタブ、改行を許し、`https:` の後ろの形は見ない。
/// まとめると、保存できる URL か、取得してよい URL のどちらかの範囲が変わる。
fn is_https_url(text: &str) -> bool {
    let Some(prefix) = text.get(..8) else {
        return false;
    };
    let rest = &text[8..];
    prefix.eq_ignore_ascii_case("https://")
        && !rest.is_empty()
        && !rest.chars().any(is_js_whitespace)
}

/// プレビューの列の id（`[a-z_]+` 全体一致）
fn is_column_id(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// テンプレート名の最大の文字数（コードポイント数）
pub const TEMPLATE_NAME_MAX: usize = 64;

/// テンプレート名の規則。設定に保存する名前と、ユーザーのフォルダの一覧に出す名前の両方に使う。
///
/// 1〜64 文字（バイトではなく文字数）、制御文字なし、`/ \ : * ? " < > |` なし、
/// `.` と `..` ではない、前後に空白なし。日本語、空白、ピリオドは使える。
pub fn is_template_name(text: &str) -> bool {
    const FORBIDDEN: [char; 9] = ['/', '\u{5c}', ':', '*', '?', '"', '<', '>', '|'];
    let is_space = |c: char| c.is_whitespace() || is_js_whitespace(c);
    let count = text.chars().count();
    (1..=TEMPLATE_NAME_MAX).contains(&count)
        && text != "."
        && text != ".."
        && !text
            .chars()
            .any(|c| c.is_control() || FORBIDDEN.contains(&c))
        && !text.starts_with(is_space)
        && !text.ends_with(is_space)
}

/// 画面のテーマ（明るさ）。書き出す画像と HTML には関わらない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// Windows の設定（アプリのモード）に合わせる
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    /// settings.json と画面で使う名前
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::System, Self::Light, Self::Dark]
            .into_iter()
            .find(|choice| choice.as_str() == text)
    }
}

/// どの DJ ソフトの履歴を出すか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistorySource {
    Rekordbox,
    Serato,
    VirtualDj,
    Traktor,
}

impl HistorySource {
    /// settings.json と画面で使う名前
    pub fn as_str(self) -> &'static str {
        match self {
            HistorySource::Rekordbox => "rekordbox",
            HistorySource::Serato => "serato",
            HistorySource::VirtualDj => "virtualdj",
            HistorySource::Traktor => "traktor",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Rekordbox,
            Self::Serato,
            Self::VirtualDj,
            Self::Traktor,
        ]
        .into_iter()
        .find(|source| source.as_str() == text)
    }
}

/// Rewind の集計対象。初期値の「すべて」は、後から見つかったソフトも含む。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RewindSources {
    All,
    Main,
    Only(Vec<HistorySource>),
}

impl RewindSources {
    pub fn parse_list(value: &Value) -> Option<Vec<HistorySource>> {
        let values = value.as_array().filter(|a| !a.is_empty() && a.len() <= 4)?;
        let mut sources = Vec::new();
        for value in values {
            let source = HistorySource::parse(value.as_str()?)?;
            if sources.contains(&source) {
                return None;
            }
            sources.push(source);
        }
        Some(sources)
    }

    fn parse(value: &Value) -> Option<Self> {
        match value.as_str() {
            Some("all") => Some(Self::All),
            Some("main") => Some(Self::Main),
            _ => Self::parse_list(value).map(Self::Only),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewLayout {
    /// 隠す列の id。None ならテンプレートの既定（mixliner:hidden）を使う
    pub hidden: Option<Vec<String>>,
    /// 列の id -> 幅（px）。順番は保存した順
    pub widths: Vec<(String, i64)>,
}

impl PreviewLayout {
    /// 画面へ渡す形と、settings.json に保存する形。
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        let hidden = match &self.hidden {
            Some(list) => Value::Array(list.iter().cloned().map(Value::String).collect()),
            None => Value::Null,
        };
        map.insert("hidden".to_string(), hidden);
        let mut widths = Map::new();
        for (id, width) in &self.widths {
            widths.insert(id.clone(), Value::from(*width));
        }
        map.insert("widths".to_string(), Value::Object(widths));
        Value::Object(map)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// 表示と出力の時刻帯（IANA の名前）
    pub display_time_zone: String,
    /// None なら rekordbox3.settings の playedTime を使う
    pub played_time_override: Option<i64>,
    pub virtualdj_delay: Option<i64>,
    pub traktor_delay: Option<i64>,
    pub traktor_version: Option<String>,
    /// None なら options.json の db-path か既定の場所
    pub db_path_override: Option<String>,
    /// HTML セトリのテンプレートの名前（拡張子なし）
    pub html_template: String,
    /// 鍵の取得元 URL。保存済みの鍵と options.json で開けないときだけ使う
    pub key_sources: Vec<String>,
    /// 出力に入れる DJ 名
    pub dj_name: String,
    /// プレビューで選んでいる HTML テンプレートの名前
    pub preview_template: String,
    /// テンプレート名 -> プレビューの列の設定。順番は保存した順
    pub preview_layouts: Vec<(String, PreviewLayout)>,
    /// キーの表記（"alphanumeric" = 8A、"classic" = Am）。メイン画面の一覧とセトリに使う
    pub key_notation: String,
    /// 3 枚で共通の背景
    pub rewind_background: String,
    /// よく掛けた曲のテキストに出す件数（RANKING_COUNTS のどれか）
    pub ranking_count: i64,
    /// Rewind の画像のヒートマップの 1 マス
    pub rewind_heatmap: HeatmapUnit,
    /// Rewind の 1 枚目に DJ した回数を入れる
    pub rewind_djs: bool,
    pub rewind_sources: RewindSources,
    /// 年末年始に Rewind を開いた、最後の年（その年の「Rewind 2026」の色を戻すため。app/ranking.rs の open_ranking）
    pub rewind_seen_year: Option<i32>,
    /// 画面のテーマ
    pub theme: ThemeChoice,
    /// 選んだ履歴。None なら、まだ選んでいない（どちらを出すかは app/mod.rs の home）
    pub history_source: Option<HistorySource>,
}

impl Settings {
    /// 画面へ渡す形と、settings.json に保存する形。
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        let text = |value: &str| Value::String(value.to_string());
        map.insert("displayTimeZone".to_string(), text(&self.display_time_zone));
        map.insert(
            "playedTimeOverride".to_string(),
            self.played_time_override.map_or(Value::Null, Value::from),
        );
        map.insert(
            "dbPathOverride".to_string(),
            self.db_path_override.as_deref().map_or(Value::Null, text),
        );
        map.insert("htmlTemplate".to_string(), text(&self.html_template));
        map.insert(
            "keySources".to_string(),
            Value::Array(self.key_sources.iter().map(|url| text(url)).collect()),
        );
        map.insert("djName".to_string(), text(&self.dj_name));
        map.insert("previewTemplate".to_string(), text(&self.preview_template));
        let mut layouts = Map::new();
        for (name, layout) in &self.preview_layouts {
            layouts.insert(name.clone(), layout.to_json());
        }
        map.insert("previewLayouts".to_string(), Value::Object(layouts));
        map.insert("keyNotation".to_string(), text(&self.key_notation));
        map.insert(
            "rewindBackground".to_string(),
            text(&self.rewind_background),
        );
        map.insert("rankingCount".to_string(), Value::from(self.ranking_count));
        map.insert(
            "rewindHeatmap".to_string(),
            text(self.rewind_heatmap.as_str()),
        );
        map.insert("rewindDjs".to_string(), Value::Bool(self.rewind_djs));
        map.insert(
            "rewindSeenYear".to_string(),
            self.rewind_seen_year.map_or(Value::Null, Value::from),
        );
        match &self.rewind_sources {
            RewindSources::All => {}
            RewindSources::Main => {
                map.insert("rewindSources".to_string(), text("main"));
            }
            RewindSources::Only(sources) => {
                map.insert(
                    "rewindSources".to_string(),
                    Value::Array(sources.iter().map(|source| text(source.as_str())).collect()),
                );
            }
        }
        map.insert("theme".to_string(), text(self.theme.as_str()));
        if let Some(value) = self.traktor_delay {
            map.insert("traktorDelay".to_string(), Value::from(value));
        }
        if let Some(value) = &self.traktor_version {
            map.insert("traktorVersion".to_string(), text(value));
        }
        if let Some(value) = self.virtualdj_delay {
            map.insert("virtualdjDelay".to_string(), Value::from(value));
        }
        map.insert(
            "historySource".to_string(),
            self.history_source
                .map_or(Value::Null, |source| text(source.as_str())),
        );
        Value::Object(map)
    }
}

/// 同梱の鍵の取得元。読めなければ空にする。
pub fn default_key_sources() -> Vec<String> {
    static CACHE: OnceLock<Vec<String>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let raw = include_str!("../../resources/default-key-sources.json");
            let parsed: Option<Vec<String>> =
                serde_json::from_str::<Value>(raw)
                    .ok()
                    .and_then(|value| match value {
                        Value::Array(items) => items
                            .into_iter()
                            .map(|item| item.as_str().map(str::to_string))
                            .collect(),
                        _ => None,
                    });
            parsed.unwrap_or_else(|| {
                logs::failure("default_key_sources_unreadable", None);
                Vec::new()
            })
        })
        .clone()
}

pub fn default_settings() -> Settings {
    Settings {
        display_time_zone: DEFAULT_TIME_ZONE.to_string(),
        played_time_override: None,
        virtualdj_delay: None,
        traktor_delay: None,
        traktor_version: None,
        db_path_override: None,
        html_template: "default".to_string(),
        key_sources: default_key_sources(),
        dj_name: String::new(),
        preview_template: "default".to_string(),
        preview_layouts: Vec::new(),
        key_notation: KEY_NOTATIONS[0].to_string(),
        rewind_background: REWIND_BACKGROUNDS[0].to_string(),
        ranking_count: RANKING_COUNTS[0],
        rewind_heatmap: HeatmapUnit::default(),
        rewind_djs: false,
        rewind_sources: RewindSources::All,
        rewind_seen_year: None,
        theme: ThemeChoice::default(),
        history_source: None,
    }
}

/// 文字列のリストなら、前後の空白を除き https の URL だけを残す。リストでなければ None。
fn clean_key_sources(value: &Value) -> Option<Vec<String>> {
    let items = value.as_array()?;
    Some(
        items
            .iter()
            .filter_map(Value::as_str)
            .map(py_strip)
            .filter(|item| is_https_url(item))
            .map(str::to_string)
            .collect(),
    )
}

/// 不正な項目は既定にする（hidden はリストでなければ None）。
pub fn normalize_preview_layout(value: Option<&Value>) -> PreviewLayout {
    let mut result = PreviewLayout::default();
    let Some(raw) = value.and_then(Value::as_object) else {
        return result;
    };
    if let Some(hidden) = raw.get("hidden").and_then(Value::as_array) {
        let mut cleaned: Vec<String> = Vec::new();
        for item in hidden {
            if let Some(id) = item.as_str() {
                if is_column_id(id) && !cleaned.iter().any(|seen| seen == id) {
                    cleaned.push(id.to_string());
                }
            }
        }
        cleaned.truncate(PREVIEW_COLUMNS_MAX);
        result.hidden = Some(cleaned);
    }
    if let Some(widths) = raw.get("widths").and_then(Value::as_object) {
        let mut kept: Vec<(String, i64)> = Vec::new();
        for (id, width) in widths {
            if kept.len() >= PREVIEW_COLUMNS_MAX {
                break;
            }
            // as_i64 は整数だけを通す（true や 1.5 は None）
            if let Some(width) = width.as_i64() {
                if is_column_id(id) && (PREVIEW_WIDTH_MIN..=PREVIEW_WIDTH_MAX).contains(&width) {
                    kept.push((id.clone(), width));
                }
            }
        }
        result.widths = kept;
    }
    // 前の版はテンプレートごとに keyNotation を持っていた。今は Settings::key_notation だけを使うので読まない
    result
}

/// 不正な値は base（既定値）のままにする。
pub fn normalize(patch: &Value, base: &Settings) -> Settings {
    let mut result = base.clone();
    let Some(raw) = patch.as_object() else {
        return result;
    };
    if let Some(zone) = raw.get("displayTimeZone").and_then(Value::as_str) {
        if is_known_zone(zone) {
            result.display_time_zone = zone.to_string();
        }
    }
    if let Some(value) = raw.get("playedTimeOverride") {
        if value.is_null() {
            result.played_time_override = None;
        } else if let Some(seconds) = value.as_i64() {
            // int だけを受ける。bool、15.0、"15" は as_i64 が None を返す
            if (0..=PLAYED_TIME_MAX).contains(&seconds) {
                result.played_time_override = Some(seconds);
            }
        }
    }
    for (key, out) in [
        ("virtualdjDelay", &mut result.virtualdj_delay),
        ("traktorDelay", &mut result.traktor_delay),
    ] {
        if let Some(value) = raw.get(key) {
            if value.is_null() {
                *out = None;
            } else if let Some(v) = value.as_i64().filter(|v| (0..=PLAYED_TIME_MAX).contains(v)) {
                *out = Some(v);
            }
        }
    }
    if let Some(value) = raw.get("traktorVersion") {
        if value.is_null() {
            result.traktor_version = None;
        } else if let Some(v) = value
            .as_str()
            .filter(|v| crate::traktor::version(v).is_some())
        {
            result.traktor_version = Some(v.to_owned());
        }
    }
    if let Some(value) = raw.get("dbPathOverride") {
        match value {
            Value::Null => result.db_path_override = None,
            Value::String(path) => {
                let trimmed = py_strip(path);
                result.db_path_override = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            _ => {}
        }
    }
    if let Some(key_sources) = raw.get("keySources").and_then(clean_key_sources) {
        result.key_sources = key_sources;
    }
    if let Some(template) = raw.get("htmlTemplate").and_then(Value::as_str) {
        let trimmed = py_strip(template);
        if !trimmed.is_empty() {
            result.html_template = trimmed.to_string();
        }
    }
    if let Some(dj_name) = raw.get("djName").and_then(Value::as_str) {
        result.dj_name = clean_dj_name(dj_name);
    }
    if let Some(name) = raw.get("previewTemplate").and_then(Value::as_str) {
        if is_template_name(name) {
            result.preview_template = name.to_string();
        }
    }
    if let Some(layouts) = raw.get("previewLayouts").and_then(Value::as_object) {
        let mut cleaned: Vec<(String, PreviewLayout)> = Vec::new();
        for (name, value) in layouts {
            if cleaned.len() >= PREVIEW_LAYOUT_MAX_TEMPLATES {
                break;
            }
            if is_template_name(name) && value.is_object() {
                cleaned.push((name.clone(), normalize_preview_layout(Some(value))));
            }
        }
        result.preview_layouts = cleaned;
    }
    if let Some(notation) = raw.get("keyNotation").and_then(Value::as_str) {
        if KEY_NOTATIONS.contains(&notation) {
            result.key_notation = notation.to_string();
        }
    }
    if let Some(name) = raw.get("rewindBackground").and_then(Value::as_str) {
        if REWIND_BACKGROUNDS.contains(&name) {
            result.rewind_background = name.to_string();
        }
    }
    // int だけを受ける（10.0、"10"、true は不正）
    if let Some(count) = raw.get("rankingCount").and_then(Value::as_i64) {
        if RANKING_COUNTS.contains(&count) {
            result.ranking_count = count;
        }
    }
    if let Some(unit) = raw
        .get("rewindHeatmap")
        .and_then(Value::as_str)
        .and_then(HeatmapUnit::parse)
    {
        result.rewind_heatmap = unit;
    }
    if let Some(shown) = raw.get("rewindDjs").and_then(Value::as_bool) {
        result.rewind_djs = shown;
    }
    if let Some(sources) = raw.get("rewindSources").and_then(RewindSources::parse) {
        result.rewind_sources = sources;
    }
    if let Some(year) = raw
        .get("rewindSeenYear")
        .and_then(Value::as_i64)
        .filter(|year| (1000..=9999).contains(year))
        .and_then(|year| i32::try_from(year).ok())
    {
        result.rewind_seen_year = Some(year);
    }
    if let Some(theme) = raw
        .get("theme")
        .and_then(Value::as_str)
        .and_then(ThemeChoice::parse)
    {
        result.theme = theme;
    }
    if let Some(source) = raw
        .get("historySource")
        .and_then(Value::as_str)
        .and_then(HistorySource::parse)
    {
        result.history_source = Some(source);
    }
    result
}

pub fn load_settings(path: &Path) -> Settings {
    load_settings_with_zone(path, DEFAULT_TIME_ZONE)
}

/// 読み込み時に起きたこと
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsIssue {
    /// 壊れていたので退避して既定値で起動した。`backup` はファイル名だけ。
    Recovered { backup: String },
    /// 読めなかった（元のファイルはそのまま）
    Unreadable,
}

#[derive(Debug, Clone)]
pub struct LoadedSettings {
    pub settings: Settings,
    pub issue: Option<SettingsIssue>,
}

/// 壊れた設定ファイルの退避先。`settings.<YYYYMMDD-HHMMSS>.bad.json`、同名があれば `-2`、`-3`…。
fn quarantine(path: &Path) -> Option<String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    for n in 1..1000 {
        let name = if n == 1 {
            format!("{stem}.{stamp}.bad.json")
        } else {
            format!("{stem}.{stamp}-{n}.bad.json")
        };
        let target = path.with_file_name(&name);
        if target.exists() {
            continue;
        }
        return fs::rename(path, &target).ok().map(|()| name);
    }
    None
}

/// 保存済みの値がないときの表示の時刻帯を `default_zone` にして読む。
/// 壊れていたら退避し、読めなければそのまま残す。どちらも既定値で返し、`issue` に理由を入れる。
pub fn load_settings_detailed(path: &Path, default_zone: &str) -> LoadedSettings {
    let mut base = default_settings();
    if is_known_zone(default_zone) {
        base.display_time_zone = default_zone.to_string();
    }
    let (raw, issue) = match read_json_detailed(path) {
        JsonRead::Missing => (Value::Null, None),
        JsonRead::Unreadable => (Value::Null, Some(SettingsIssue::Unreadable)),
        JsonRead::Value(value) if value.is_object() => (value, None),
        JsonRead::Value(_) | JsonRead::Invalid => {
            let issue = match quarantine(path) {
                Some(backup) => SettingsIssue::Recovered { backup },
                None => SettingsIssue::Unreadable,
            };
            (Value::Null, Some(issue))
        }
    };
    LoadedSettings {
        settings: normalize(&raw, &base),
        issue,
    }
}

/// 保存済みの `displayTimeZone` があればそちらが優先される。
pub fn load_settings_with_zone(path: &Path, default_zone: &str) -> Settings {
    load_settings_detailed(path, default_zone).settings
}

/// `json.dumps(ensure_ascii=False, indent=2) + "\n"` と同じ書き方で保存する。
pub fn save_settings(path: &Path, settings: &Settings) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(&settings.to_json())
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
    text.push('\n');
    write_file_atomic(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn layout(hidden: Option<&[&str]>, widths: &[(&str, i64)]) -> PreviewLayout {
        PreviewLayout {
            hidden: hidden.map(|list| list.iter().map(|s| s.to_string()).collect()),
            widths: widths.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    fn norm(patch: Value) -> Settings {
        normalize(&patch, &default_settings())
    }

    #[test]
    fn defaults() {
        let d = default_settings();
        assert_eq!(d.display_time_zone, "Asia/Tokyo");
        assert_eq!(d.played_time_override, None);
        assert_eq!(d.db_path_override, None);
        assert_eq!(d.html_template, "default");
        assert_eq!(d.dj_name, "");
        assert_eq!(d.preview_template, "default");
        assert!(d.preview_layouts.is_empty());
        assert_eq!(d.key_notation, "alphanumeric");
        assert_eq!(d.theme, ThemeChoice::System);
        // Python 版が読む同梱ファイルと同じ内容（2 件の https）
        assert_eq!(d.key_sources.len(), 2);
        assert!(d.key_sources.iter().all(|url| is_https_url(url)));
    }

    #[test]
    fn dj_name_strip_and_limit() {
        assert_eq!(norm(json!({"djName": "  DJ Foo  "})).dj_name, "DJ Foo");
        let long = "あ".repeat(300);
        assert_eq!(norm(json!({"djName": long})).dj_name, "あ".repeat(200));
        // Python の strip は \u3000 と \x1c を空白として扱う
        assert_eq!(norm(json!({"djName": "  x\u{3000}\u{1c}"})).dj_name, "x");
        // 文字数はコードポイント数（絵文字 1 つが 1 文字）
        let emoji = "\u{1F600}".repeat(250);
        assert_eq!(norm(json!({"djName": emoji})).dj_name.chars().count(), 200);
    }

    #[test]
    fn dj_name_wrong_type_keeps_base() {
        let mut base = default_settings();
        base.dj_name = "keep".to_string();
        for bad in [
            json!(null),
            json!(1),
            json!(["x"]),
            json!({"a": 1}),
            json!(true),
        ] {
            assert_eq!(normalize(&json!({"djName": bad}), &base).dj_name, "keep");
        }
        assert_eq!(normalize(&json!({"djName": ""}), &base).dj_name, "");
        assert_eq!(normalize(&json!("not an object"), &base), base);
        assert_eq!(normalize(&json!(null), &base), base);
    }

    #[test]
    fn played_time_override_accepts_only_int() {
        let mut base = default_settings();
        base.played_time_override = Some(7);
        let get = |v: Value| normalize(&json!({"playedTimeOverride": v}), &base);
        assert_eq!(get(json!(15)).played_time_override, Some(15));
        assert_eq!(get(json!(0)).played_time_override, Some(0));
        assert_eq!(get(json!(9999)).played_time_override, Some(9999));
        assert_eq!(get(json!(null)).played_time_override, None);
        for bad in [
            json!(true),
            json!(15.0),
            json!("15"),
            json!(10000),
            json!(-1),
            json!([1]),
        ] {
            assert_eq!(get(bad.clone()).played_time_override, Some(7), "{bad}");
        }
        // JSON の文字列から読んだ 15.0 も float として拒否する
        let parsed: Value = serde_json::from_str("{\"playedTimeOverride\": 15.0}").unwrap();
        assert_eq!(normalize(&parsed, &base).played_time_override, Some(7));
        // キーがなければ base のまま
        assert_eq!(normalize(&json!({}), &base).played_time_override, Some(7));
    }

    #[test]
    fn db_path_html_template_and_zone() {
        let mut base = default_settings();
        base.db_path_override = Some("a".to_string());
        let get = |v: Value| normalize(&v, &base);
        assert_eq!(get(json!({"dbPathOverride": "  "})).db_path_override, None);
        assert_eq!(get(json!({"dbPathOverride": null})).db_path_override, None);
        assert_eq!(
            get(json!({"dbPathOverride": 5})).db_path_override,
            Some("a".to_string())
        );
        assert_eq!(
            get(json!({"dbPathOverride": " x "})).db_path_override,
            Some("x".to_string())
        );
        assert_eq!(get(json!({"htmlTemplate": "  t "})).html_template, "t");
        assert_eq!(get(json!({"htmlTemplate": "  "})).html_template, "default");
        assert_eq!(get(json!({"htmlTemplate": 1})).html_template, "default");
        assert_eq!(
            get(json!({"displayTimeZone": "UTC"})).display_time_zone,
            "UTC"
        );
        assert_eq!(
            get(json!({"displayTimeZone": "asia/tokyo"})).display_time_zone,
            "Asia/Tokyo"
        );
        assert_eq!(
            get(json!({"displayTimeZone": ""})).display_time_zone,
            "Asia/Tokyo"
        );
        assert_eq!(
            get(json!({"displayTimeZone": 1})).display_time_zone,
            "Asia/Tokyo"
        );
    }

    #[test]
    fn key_sources_are_filtered() {
        // 期待値は Python 版 clean_key_sources の出力
        let patch = json!({"keySources": [
            "HTTPS://a.b/c ", "http://x", "https://", "https://a b", 5, "\u{feff}https://x",
            "https://x\u{feff}", "https://ok\u{200b}", "https://x\u{1c}y", "http\u{17f}://x"
        ]});
        assert_eq!(
            norm(patch).key_sources,
            vec!["HTTPS://a.b/c", "https://ok\u{200b}", "https://x\u{1c}y"]
        );
        assert_eq!(
            norm(json!({"keySources": []})).key_sources,
            Vec::<String>::new()
        );
        assert_eq!(
            norm(json!({"keySources": "x"})).key_sources,
            default_key_sources()
        );
    }

    #[test]
    fn preview_template_validation() {
        assert_eq!(
            norm(json!({"previewTemplate": "my-tpl_1"})).preview_template,
            "my-tpl_1"
        );
        let mut base = default_settings();
        base.preview_template = "keep".to_string();
        let long = "a".repeat(65);
        let bad_values = [
            json!(""),
            json!(" a"),
            json!("../x"),
            json!("a:b"),
            json!(long),
        ];
        for bad in bad_values
            .into_iter()
            .chain([json!("a\n"), json!(null), json!(1), json!(["a"])])
        {
            let got = normalize(&json!({"previewTemplate": bad}), &base);
            assert_eq!(got.preview_template, "keep", "{bad}");
        }
        let ok = "a".repeat(64);
        assert_eq!(
            norm(json!({"previewTemplate": ok.clone()})).preview_template,
            ok
        );
        // ユーザーのフォルダの名前（日本語、空白、ピリオド）も保存できる
        for name in ["マイセトリ", "my setlist", "v1.2"] {
            assert_eq!(
                norm(json!({"previewTemplate": name})).preview_template,
                name
            );
        }
    }

    #[test]
    fn ranking_settings_validation() {
        let d = default_settings();
        assert_eq!(d.rewind_background, "night");
        assert_eq!(d.ranking_count, 10);
        assert_eq!(d.rewind_heatmap, HeatmapUnit::Day);
        assert!(!d.rewind_djs);
        assert_eq!(d.rewind_seen_year, None);
        let got = norm(json!({"rewindBackground": "noon", "rankingCount": 30}));
        assert_eq!(got.rewind_background, "noon");
        assert_eq!(got.ranking_count, 30);
        let mut base = default_settings();
        base.rewind_background = "dusk".to_string();
        base.ranking_count = 20;
        base.rewind_heatmap = HeatmapUnit::Week;
        base.rewind_djs = true;
        base.rewind_seen_year = Some(2026);
        for bad in [json!(null), json!("2025"), json!(2025.0), json!(0)] {
            let got = normalize(&json!({"rewindSeenYear": bad}), &base);
            assert_eq!(got.rewind_seen_year, Some(2026), "{bad}");
        }
        for background in REWIND_BACKGROUNDS {
            let got = norm(json!({"rewindBackground": background}));
            assert_eq!(got.rewind_background, background);
        }
        // 旧版の単体画像と「自動・月・なし」の設定は 3 枚組の既定値に戻す。
        for previous in ["auto", "month", "off"] {
            let got = norm(
                json!({"rankingTemplate":"ticket", "rewindHeatmap": previous, "rewindDjs": true}),
            );
            assert_eq!(got.rewind_background, "night");
            assert_eq!(got.rewind_heatmap, HeatmapUnit::Day);
            assert!(got.rewind_djs);
        }
        for unit in HeatmapUnit::ALL {
            let got = norm(json!({"rewindHeatmap": unit.as_str()}));
            assert_eq!(got.rewind_heatmap, unit);
        }
        for bad in [json!(null), json!("year"), json!("Day"), json!(1)] {
            let got = normalize(&json!({"rewindHeatmap": bad, "rewindDjs": bad}), &base);
            assert_eq!(got.rewind_heatmap, HeatmapUnit::Week, "{bad}");
            assert!(got.rewind_djs, "{bad}");
        }
        for bad in [
            json!(null),
            json!(1),
            json!(["a"]),
            json!("../x"),
            json!(""),
            json!(" a"),
            json!("a\n"),
        ] {
            let got = normalize(&json!({"rewindBackground": bad}), &base);
            assert_eq!(got.rewind_background, "dusk", "{bad}");
        }
        for bad in [
            json!(null),
            json!(0),
            json!(15),
            json!(40),
            json!(10.0),
            json!("10"),
            json!(true),
            json!([10]),
        ] {
            let got = normalize(&json!({"rankingCount": bad}), &base);
            assert_eq!(got.ranking_count, 20, "{bad}");
        }
        // 読めた値は保存して読み直しても変わらない
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        save_settings(&path, &base).unwrap();
        assert_eq!(load_settings(&path), base);
    }

    #[test]
    fn template_name_rule() {
        for name in [
            "default",
            "rekordbox",
            "emo-dark",
            "emo-light",
            "マイセトリ",
            "my setlist",
            "v1.2",
            ".html",
            "...x",
        ] {
            assert!(is_template_name(name), "{name}");
        }
        // 文字数はバイトではなくコードポイント数
        assert!(is_template_name(&"あ".repeat(64)));
        assert!(!is_template_name(&"あ".repeat(65)));
        assert!(!is_template_name(&"a".repeat(65)));
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\u{5c}b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a\nb",
            "a\u{0}b",
            "a\u{7f}b",
            "a\u{85}b",
            " a",
            "a ",
            "\u{3000}a",
            "a\u{3000}",
            "\ta",
        ] {
            assert!(!is_template_name(name), "{name:?}");
        }
    }

    #[test]
    fn preview_layouts_accept_user_folder_names() {
        let patch = json!({"previewLayouts": {
            "マイセトリ": {"widths": {"title": 300}},
            "my setlist": {"keyNotation": "classic"},
            "a/b": {"hidden": []},
            " x": {"hidden": []}
        }});
        let layouts = norm(patch).preview_layouts;
        let names: Vec<&str> = layouts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["マイセトリ", "my setlist"]);
        assert_eq!(layouts[0].1.widths, vec![("title".to_string(), 300)]);
    }

    #[test]
    fn preview_layouts_normalize() {
        let patch = json!({"previewLayouts": {
            "default": {
                "hidden": ["start", "start", "Bad", 1, "a-b", "rating"],
                "widths": {"title": 300, "artist": 15, "x": 2001, "Bad": 50, "y": true, "z": 1.5},
                "keyNotation": "classic"
            },
            "bad/name": {"hidden": []},
            "notdict": [1],
            "other": {"hidden": "x", "widths": [], "keyNotation": "raw"}
        }});
        let layouts = norm(patch).preview_layouts;
        let names: Vec<&str> = layouts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["default", "other"]);
        assert_eq!(
            layouts[0].1,
            layout(Some(&["start", "rating"]), &[("title", 300)])
        );
        assert_eq!(layouts[1].1, layout(None, &[]));
    }

    #[test]
    fn preview_layouts_wrong_type_keeps_base() {
        let mut base = default_settings();
        base.preview_layouts = vec![("keep".to_string(), layout(Some(&[]), &[]))];
        for bad in [json!(null), json!([]), json!("x"), json!(1)] {
            let got = normalize(&json!({"previewLayouts": bad}), &base);
            assert_eq!(got.preview_layouts, base.preview_layouts);
        }
        assert!(normalize(&json!({"previewLayouts": {}}), &base)
            .preview_layouts
            .is_empty());
    }

    #[test]
    fn preview_layouts_limits() {
        let mut many = Map::new();
        for i in 0..80 {
            many.insert(format!("t{i}"), json!({"hidden": []}));
        }
        let got = norm(json!({"previewLayouts": many}));
        assert_eq!(got.preview_layouts.len(), 50);
        // 順番は入力のまま（先頭の 50 件）
        assert_eq!(got.preview_layouts[0].0, "t0");
        assert_eq!(got.preview_layouts[49].0, "t49");
        let cols: Vec<String> = (0..100u8)
            .map(|i| format!("{}{}", char::from(97 + i % 26), char::from(97 + i / 26)))
            .collect();
        let widths: Map<String, Value> = cols.iter().map(|c| (c.clone(), json!(100))).collect();
        let l = normalize_preview_layout(Some(
            &json!({"hidden": cols, "widths": widths, "keyNotation": "classic"}),
        ));
        assert_eq!(l.hidden.unwrap().len(), 64);
        assert_eq!(l.widths.len(), 64);
    }

    #[test]
    fn key_notation_accepts_known_values_only() {
        assert_eq!(
            norm(json!({"keyNotation": "classic"})).key_notation,
            "classic"
        );
        let mut base = default_settings();
        base.key_notation = "classic".to_string();
        for bad in [
            json!("raw"),
            json!(""),
            json!(null),
            json!(1),
            json!("Classic"),
        ] {
            let got = normalize(&json!({"keyNotation": bad}), &base);
            assert_eq!(got.key_notation, "classic", "{bad}");
        }
        assert_eq!(
            normalize(&json!({"keyNotation": "alphanumeric"}), &base).key_notation,
            "alphanumeric"
        );
    }

    #[test]
    fn rewind_sources_preserve_the_choice_and_reject_invalid_lists() {
        let mut base = default_settings();
        assert_eq!(base.rewind_sources, RewindSources::All);
        for value in [json!("main"), json!(["serato", "traktor"]), json!("all")] {
            let got = normalize(&json!({"rewindSources": value}), &base);
            assert_eq!(got.rewind_sources, RewindSources::parse(&value).unwrap());
            assert_eq!(normalize(&got.to_json(), &default_settings()), got);
            base = got;
        }
        base.rewind_sources = RewindSources::Main;
        for value in [
            json!([]),
            json!(["serato", "serato"]),
            json!(["x"]),
            json!("saved"),
            Value::Null,
        ] {
            assert_eq!(normalize(&json!({"rewindSources":value}), &base), base);
        }
    }

    #[test]
    fn history_source_accepts_known_values_only() {
        let mut base = default_settings();
        assert_eq!(base.history_source, None);
        for (name, source) in [
            ("rekordbox", HistorySource::Rekordbox),
            ("serato", HistorySource::Serato),
        ] {
            let got = norm(json!({"historySource": name}));
            assert_eq!(got.history_source, Some(source));
            assert_eq!(got.to_json()["historySource"], name);
        }
        base.history_source = Some(HistorySource::Serato);
        for bad in [json!("Serato"), json!(""), json!(1), Value::Null] {
            let got = normalize(&json!({"historySource": bad}), &base);
            assert_eq!(got.history_source, Some(HistorySource::Serato), "{bad}");
        }
    }

    #[test]
    fn theme_accepts_known_values_only() {
        for (name, theme) in [
            ("system", ThemeChoice::System),
            ("light", ThemeChoice::Light),
            ("dark", ThemeChoice::Dark),
        ] {
            let got = norm(json!({"theme": name}));
            assert_eq!(got.theme, theme);
            assert_eq!(got.to_json()["theme"], name);
        }
        let mut base = default_settings();
        base.theme = ThemeChoice::Dark;
        for bad in [json!("Dark"), json!(""), json!(null), json!(1), json!(true)] {
            let got = normalize(&json!({"theme": bad}), &base);
            assert_eq!(got.theme, ThemeChoice::Dark, "{bad}");
        }
    }

    #[test]
    fn load_uses_given_default_zone_only_when_unsaved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // ファイルなし：渡した既定になる
        assert_eq!(
            load_settings_with_zone(&path, "America/New_York").display_time_zone,
            "America/New_York"
        );
        // 保存済み：渡した既定に関係なくその値
        std::fs::write(&path, "{\"displayTimeZone\": \"Europe/London\"}").unwrap();
        assert_eq!(
            load_settings_with_zone(&path, "America/New_York").display_time_zone,
            "Europe/London"
        );
    }

    #[test]
    fn normalize_preview_layout_defaults() {
        let expected = layout(None, &[]);
        for raw in [json!(null), json!(1), json!("x"), json!([]), json!({})] {
            assert_eq!(normalize_preview_layout(Some(&raw)), expected);
        }
        assert_eq!(normalize_preview_layout(None), expected);
        let hidden = normalize_preview_layout(Some(&json!({"hidden": []}))).hidden;
        assert_eq!(hidden, Some(Vec::new()));
        let with = |w: Value| normalize_preview_layout(Some(&json!({"widths": w}))).widths;
        assert_eq!(with(json!({"a": 16})), vec![("a".to_string(), 16)]);
        assert_eq!(with(json!({"a": 2000})), vec![("a".to_string(), 2000)]);
        assert!(with(json!({"a": 15})).is_empty());
    }

    // 保存の形（キーの順番、indent 2、エスケープ、末尾の改行）が変わっていないか。
    // 2026-11-26 までは Python 版の json.dumps(ensure_ascii=False, indent=2) + "\n" と同じにしていた。
    // @ はバックスラッシュ、<DEL> は U+007F、<LS> は U+2028 に置き換えて使う
    const EXPECTED_FULL: &str = r##"{
  "displayTimeZone": "Asia/Tokyo",
  "playedTimeOverride": 15,
  "dbPathOverride": "C:@@Users@@x@@master.db",
  "htmlTemplate": "default",
  "keySources": [],
  "djName": "DJ @"Foo@"@@ あ😀@n@t@u0001<DEL><LS>",
  "previewTemplate": "default",
  "previewLayouts": {
    "default": {
      "hidden": [],
      "widths": {}
    },
    "emo-dark": {
      "hidden": [
        "start",
        "rating"
      ],
      "widths": {
        "title": 300,
        "artist": 120
      }
    },
    "n": {
      "hidden": null,
      "widths": {}
    }
  },
  "keyNotation": "classic",
  "rewindBackground": "night",
  "rankingCount": 10,
  "rewindHeatmap": "day",
  "rewindDjs": false,
  "rewindSeenYear": null,
  "theme": "dark",
  "historySource": "serato"
}
"##;

    fn expected_full() -> String {
        EXPECTED_FULL
            .replace('@', "\u{5c}")
            .replace("<DEL>", "\u{7f}")
            .replace("<LS>", "\u{2028}")
    }

    fn full_settings() -> Settings {
        let mut s = default_settings();
        s.dj_name = "DJ \"Foo\"\u{5c} \u{3042}\u{1F600}\n\t\u{1}\u{7f}\u{2028}".to_string();
        s.db_path_override = Some("C:\u{5c}Users\u{5c}x\u{5c}master.db".to_string());
        s.played_time_override = Some(15);
        s.key_sources = Vec::new();
        s.key_notation = "classic".to_string();
        s.theme = ThemeChoice::Dark;
        s.history_source = Some(HistorySource::Serato);
        s.preview_layouts = vec![
            ("default".to_string(), layout(Some(&[]), &[])),
            (
                "emo-dark".to_string(),
                layout(
                    Some(&["start", "rating"]),
                    &[("title", 300), ("artist", 120)],
                ),
            ),
            ("n".to_string(), PreviewLayout::default()),
        ];
        s
    }

    #[test]
    fn saved_bytes_are_stable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("settings.json");
        save_settings(&path, &full_settings()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes, expected_full().into_bytes());
        // 保存したものを読み直すと同じ値になる。ただし末尾の U+2028 は空白なので djName の strip で消える
        let mut expected = full_settings();
        expected.dj_name = expected.dj_name.trim_end_matches('\u{2028}').to_string();
        assert_eq!(load_settings(&path), expected);
    }

    #[test]
    fn default_settings_bytes_are_stable() {
        let expected = r##"{
  "displayTimeZone": "Asia/Tokyo",
  "playedTimeOverride": null,
  "dbPathOverride": null,
  "htmlTemplate": "default",
  "keySources": [
    "@SOURCE0@",
    "@SOURCE1@"
  ],
  "djName": "",
  "previewTemplate": "default",
  "previewLayouts": {},
  "keyNotation": "alphanumeric",
  "rewindBackground": "night",
  "rankingCount": 10,
  "rewindHeatmap": "day",
  "rewindDjs": false,
  "rewindSeenYear": null,
  "theme": "system",
  "historySource": null
}
"##;
        // 取得元の URL はソースに書かない決まりなので、同梱のファイルから差し込む
        let sources = default_key_sources();
        assert_eq!(sources.len(), 2);
        let expected = expected
            .replace("@SOURCE0@", &sources[0])
            .replace("@SOURCE1@", &sources[1]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        save_settings(&path, &default_settings()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected.as_bytes());
    }

    #[test]
    fn to_json_key_order_is_stable() {
        let value = full_settings().to_json();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "displayTimeZone",
                "playedTimeOverride",
                "dbPathOverride",
                "htmlTemplate",
                "keySources",
                "djName",
                "previewTemplate",
                "previewLayouts",
                "keyNotation",
                "rewindBackground",
                "rankingCount",
                "rewindHeatmap",
                "rewindDjs",
                "rewindSeenYear",
                "theme",
                "historySource"
            ]
        );
        let layout_json = layout(None, &[("b", 20), ("a", 30)]).to_json();
        let layout_keys: Vec<&str> = layout_json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(layout_keys, ["hidden", "widths"]);
        // 幅の順番は挿入順のまま
        let width_keys: Vec<&str> = layout_json["widths"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(width_keys, ["b", "a"]);
    }

    #[test]
    fn load_reads_old_and_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // 存在しない、壊れている（退避される）ものは既定値。BOM つきは読める
        assert_eq!(load_settings(&path), default_settings());
        std::fs::write(&path, b"{ broken").unwrap();
        assert_eq!(load_settings(&path), default_settings());
        std::fs::write(&path, b"\xEF\xBB\xBF{\"djName\": \"x\"}").unwrap();
        assert_eq!(load_settings(&path).dj_name, "x");
        // 一部だけのファイルは、残りが既定値
        std::fs::write(
            &path,
            "{\"djName\": \"x\", \"playedTimeOverride\": 20}".as_bytes(),
        )
        .unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded.dj_name, "x");
        assert_eq!(loaded.played_time_override, Some(20));
        assert_eq!(loaded.display_time_zone, "Asia/Tokyo");
        // 保存と読み込みで値が変わらない
        save_settings(&path, &loaded).unwrap();
        assert_eq!(load_settings(&path), loaded);
        // 前の版が書いた previewLayouts の keyNotation と、知らないキーは無視する
        std::fs::write(
            &path,
            r#"{"previewLayouts": {"default": {"widths": {"title": 300}, "keyNotation": "classic"}}, "unknown": 1}"#,
        )
        .unwrap();
        let old = load_settings(&path);
        assert_eq!(
            old.preview_layouts,
            vec![("default".to_string(), layout(None, &[("title", 300)]))]
        );
        assert_eq!(old.key_notation, "alphanumeric");
    }

    #[test]
    fn broken_file_is_quarantined() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{ broken").unwrap();
        let loaded = load_settings_detailed(&path, "Asia/Tokyo");
        assert_eq!(loaded.settings, default_settings());
        let Some(SettingsIssue::Recovered { backup }) = loaded.issue else {
            panic!("Recovered になるはず");
        };
        assert!(backup.starts_with("settings.") && backup.ends_with(".bad.json"));
        assert!(!path.exists());
        assert_eq!(
            std::fs::read(dir.path().join(&backup)).unwrap(),
            b"{ broken"
        );
        // 同名があれば連番になる
        std::fs::write(&path, b"[1]").unwrap();
        let again = load_settings_detailed(&path, "Asia/Tokyo");
        assert!(matches!(again.issue, Some(SettingsIssue::Recovered { .. })));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn bom_file_loads_without_issue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"\xEF\xBB\xBF{\"djName\": \"y\"}").unwrap();
        let loaded = load_settings_detailed(&path, "Asia/Tokyo");
        assert_eq!(loaded.settings.dj_name, "y");
        assert_eq!(loaded.issue, None);
        assert!(path.exists());
    }

    #[test]
    fn unreadable_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        // フォルダは読めない
        let path = dir.path().join("settings.json");
        std::fs::create_dir(&path).unwrap();
        let loaded = load_settings_detailed(&path, "Asia/Tokyo");
        assert_eq!(loaded.settings, default_settings());
        assert_eq!(loaded.issue, Some(SettingsIssue::Unreadable));
        assert!(path.is_dir());
    }
}
