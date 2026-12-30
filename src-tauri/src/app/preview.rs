//! セトリ編集・画像化のウィンドウから呼ばれる処理（プレビューの描画、列の幅、編集、画像と HTML と
//! テキストの形式の書き出し）。

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{json, Map, Value};

use super::edits::{field_text, PreviewEdits, EDIT_FIELDS};
use super::input::{int_or_none, number_of, parse_elapsed, parse_shift};
use super::json::{json_strings, rejected_json, sanitize, template_groups_json, widths_json};
use super::templates::{grouped_names, sorted_names, template_fallback_warning};
use super::{base_request, fail, Application, Discard, Origin, Settings, State, WindowKind};
use crate::artwork::ArtworkLoader;
use crate::capture::{Clip, Scale};
use crate::export::common::{make_file_name, ExportError, ExportRequest, ExportResult, Layout};
use crate::export::{format_spec, parse_template_meta, render, TemplateMeta};
use crate::jscompat::py_strip;
use crate::logs;
use crate::model::{PlayedTime, PlayedTrack};
use crate::serato;
use crate::settings::{
    clean_dj_name, normalize, normalize_preview_layout, PreviewLayout, PREVIEW_LAYOUT_MAX_TEMPLATES,
};
use crate::sync::lock;
use crate::timing::{format_clock, format_offset, start_time, to_local};

/// プレビューのタイトルの上限（文字数）
const PREVIEW_TITLE_MAX: usize = 200;
/// 曲や画像を複製せず、元の曲からの変更だけを直近の操作ごとに保持する
const EDIT_HISTORY_LIMIT: usize = 100;
/// 撮影する範囲の上限（px、倍率をかけた後）。大きすぎると WebView2 が撮れない
const MAX_CAPTURE_WIDTH: f64 = 8000.0;
const MAX_CAPTURE_HEIGHT: f64 = 32000.0;
/// このウィンドウから書き出せるテキストの形式（HTML は save_preview_html で書き出す）
const TEXT_FORMATS: [&str; 4] = ["youtube", "mixcloud_cue", "csv", "json"];

/// セトリ編集・画像化のウィンドウに出している内容。開いた時点の曲を持ち、一覧を読み直しても変えない。
#[derive(Clone)]
pub(super) struct PreviewState {
    /// DB から読んだままの曲（編集は edits に持つ）
    tracks: Arc<Vec<PlayedTrack>>,
    /// 各曲の、一覧（選んでいない曲も含む）で次にある曲の時刻
    next_created_at: Arc<Vec<Option<DateTime<Utc>>>>,
    base_index: usize,
    title: Option<String>,
    /// None なら設定の DJ 名
    dj_name: Option<String>,
    edits: Arc<PreviewEdits>,
    undo: VecDeque<Arc<PreviewEdits>>,
    redo: Vec<Arc<PreviewEdits>>,
    /// 編集表に、まだ反映していない入力がある（画面が知らせる）
    typing: bool,
    artwork: Arc<ArtworkLoader>,
    /// 読み込んだデータの曲なら、書き出したときの再生時間設定。None なら今の設定を使う
    played: Option<PlayedTime>,
}

impl PreviewState {
    /// 文字、経過、全件リセットをそれぞれ 1 操作とする。経過は表示文字列から逆算せず、
    /// 後続曲のずれをマイクロ秒のまま復元する。失敗や同じ値の再入力では履歴を変えない。
    fn edit(&mut self, options: &Map<String, Value>) -> Result<(), &'static str> {
        let flag = |name| options.get(name) == Some(&Value::Bool(true));
        if flag("undo") || flag("redo") {
            if options.len() != 1 {
                return Err("bad_request");
            }
            if flag("undo") {
                if let Some(previous) = self.undo.pop_back() {
                    self.redo.push(std::mem::replace(&mut self.edits, previous));
                }
            } else if let Some(next) = self.redo.pop() {
                self.undo
                    .push_back(std::mem::replace(&mut self.edits, next));
            }
            return Ok(());
        }
        let next = if flag("reset") {
            PreviewEdits::default()
        } else {
            let index = options
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|index| usize::try_from(index).ok())
                .ok_or("bad_request")?;
            let mut edits = (*self.edits).clone();
            match (options.get("field"), options.get("offset")) {
                (Some(Value::String(field)), None) => {
                    let value = options
                        .get("value")
                        .and_then(Value::as_str)
                        .ok_or("bad_request")?;
                    edits.set_text(&self.tracks, index, field, value)?;
                }
                (None, Some(offset)) => {
                    // 「+0:30」のような符号つきはずらす量、それ以外は経過そのもの
                    let text = offset.as_str().unwrap_or("");
                    if let Some(seconds) = parse_shift(text) {
                        edits.shift(&self.tracks, self.base_index, index, seconds)?;
                    } else if let Some(seconds) = parse_elapsed(text) {
                        edits.set_offset(&self.tracks, self.base_index, index, seconds)?;
                    } else {
                        return Err("bad_offset");
                    }
                }
                _ => return Err("bad_request"),
            }
            edits
        };
        if next != *self.edits {
            if self.undo.len() == EDIT_HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo
                .push_back(std::mem::replace(&mut self.edits, Arc::new(next)));
            self.redo.clear();
        }
        Ok(())
    }

    /// 編集を当てた曲と、次の曲の時刻
    fn edited(&self) -> (Vec<PlayedTrack>, Vec<Option<DateTime<Utc>>>) {
        self.edits.apply(&self.tracks, &self.next_created_at)
    }

    fn dj_name<'a>(&'a self, settings: &'a Settings) -> &'a str {
        self.dj_name.as_deref().unwrap_or(&settings.dj_name)
    }

    /// 編集表の行
    fn rows(&self, played: PlayedTime, zone: &str) -> Vec<Value> {
        let (edited, _) = self.edited();
        let base = start_time(edited[self.base_index].created_at_utc, played.seconds);
        let zero = base - self.edits.lead();
        let hours = edited.iter().any(|track| {
            let start = start_time(track.created_at_utc, played.seconds);
            (start - zero).num_seconds() >= 3600
        });
        edited
            .iter()
            .enumerate()
            .map(|(index, track)| {
                let start = start_time(track.created_at_utc, played.seconds);
                let offset = (start - zero).num_microseconds().unwrap_or(0) as f64 / 1e6;
                let mut values = Map::new();
                for field in EDIT_FIELDS {
                    values.insert(field.to_string(), Value::String(field_text(track, field)));
                }
                json!({
                    "index": index,
                    "offset": format_offset(offset, hours),
                    "clock": format_clock(start, zone),
                    "isBase": index == self.base_index,
                    // 0:00 より前の曲は書き出しに入らない（split_negative と同じ条件）
                    "beforeZero": offset < 0.0,
                    "offsetEditable": index >= self.base_index,
                    "offsetChanged": self.edits.is_offset_changed(index),
                    "shifted": self.edits.is_shifted(index),
                    "values": Value::Object(values),
                    "edited": self.edits.edited_fields(index),
                })
            })
            .collect()
    }
}

/// プレビューの描画結果
struct Rendered {
    state: PreviewState,
    meta: TemplateMeta,
    hidden: BTreeSet<String>,
    result: ExportResult,
    layout: PreviewLayout,
    template: String,
    template_text: String,
    /// 設定のテンプレートが無くて default を使ったときの、設定のテンプレートの名前
    fallback_from: Option<String>,
    /// 選択の保存に失敗したら false（保存しなかったときは true）
    saved: bool,
}

/// プレビューの書き出しに使う、設定と編集を当てた曲。ExportRequest はここから借りて作る。
struct PreviewInputs {
    settings: Settings,
    played: PlayedTime,
    edited: Vec<PlayedTrack>,
    next_created_at: Vec<Option<DateTime<Utc>>>,
}

impl PreviewInputs {
    /// 必須の項目と、DJ 名、次の曲の時刻を入れた ExportRequest。残りの項目は呼ぶ側で足す。
    fn request<'a>(&'a self, state: &'a PreviewState) -> ExportRequest<'a> {
        let mut request = base_request(
            &self.settings,
            self.played,
            &self.edited,
            state.base_index,
            state.title.as_deref(),
        );
        request.dj_name = state.dj_name(&self.settings);
        request.lead = state.edits.lead();
        request.next_created_at = Some(&self.next_created_at);
        request
    }
}

/// 撮影の結果
pub(super) struct Shot {
    warnings: Vec<String>,
    pub(super) png: Vec<u8>,
    pub(super) file_name: String,
}

/// ウィンドウの表示の拡大率（devicePixelRatio）として受ける範囲。Windows の設定は 100〜500 %
const PIXEL_RATIO_RANGE: std::ops::RangeInclusive<f64> = 0.5..=5.0;

/// 画面が渡した撮影の範囲と倍率を確かめる（セトリ画像とランキングで共通）。
/// 範囲は数値、倍率は 1 か 2、大きさは MAX_CAPTURE_* 以下。
/// pixelRatio（ウィンドウの devicePixelRatio）は撮る回数を減らすためだけに使うので、読めなければ 1 とみなす。
pub(super) fn parse_capture(options: &Value) -> Result<(Clip, Scale), &'static str> {
    let options = options.as_object().ok_or("bad_request")?;
    // Python の `scale in (1, 2)`：1.0 と 2.0 も、True（= 1）も通る
    let scale = match options.get("scale") {
        Some(Value::Bool(true)) => 1.0,
        Some(Value::Number(number)) => match number.as_f64() {
            Some(value) if value == 1.0 || value == 2.0 => value,
            _ => return Err("bad_request"),
        },
        _ => return Err("bad_request"),
    };
    let raw = options
        .get("clip")
        .and_then(Value::as_object)
        .ok_or("bad_request")?;
    let mut values = [0.0f64; 4];
    for (slot, name) in values.iter_mut().zip(["x", "y", "width", "height"]) {
        let value = number_of(raw.get(name).unwrap_or(&Value::Null)).ok_or("bad_request")?;
        if !value.is_finite() || value < 0.0 {
            return Err("bad_request");
        }
        *slot = value;
    }
    let [x, y, width, height] = values;
    if width < 1.0 || height < 1.0 {
        return Err("bad_request");
    }
    if width * scale > MAX_CAPTURE_WIDTH || height * scale > MAX_CAPTURE_HEIGHT {
        return Err("too_large");
    }
    Ok((
        Clip {
            x,
            y,
            width,
            height,
        },
        Scale {
            output: scale,
            pixel_ratio: options
                .get("pixelRatio")
                .and_then(Value::as_f64)
                .filter(|ratio| PIXEL_RATIO_RANGE.contains(ratio))
                .unwrap_or(1.0),
        },
    ))
}

fn resizable_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // 固定の正規表現なので、組み立てに失敗することはない
        Regex::new(r"(?i)<th\b[^>]*\bdata-col\s*=").expect("resizable regex")
    })
}

fn column_id_ok(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

impl State {
    /// テンプレートの保存済みの選択（なければ既定）
    fn layout_for(&self, name: &str) -> PreviewLayout {
        self.settings
            .preview_layouts
            .iter()
            .find(|(layout_name, _)| layout_name == name)
            .map(|(_, layout)| layout.clone())
            .unwrap_or_default()
    }

    /// テンプレートの選択を設定に入れる（正規化と件数の上限は settings に任せる）。保存は呼ぶ側が行う。
    ///
    /// 件数が上限を超えるときは、今の一覧（`present`）に無いテンプレートの分から古い順に捨てる。
    /// それでも超えるなら、今までどおり新しいものは入らない。
    /// 設定にこのテンプレートの分が入ったら true。
    fn apply_layout(
        &mut self,
        present: &HashSet<String>,
        name: &str,
        layout: PreviewLayout,
    ) -> bool {
        let mut entries: Vec<(String, Value)> = Vec::new();
        let mut replaced = false;
        for (existing, value) in &self.settings.preview_layouts {
            if existing == name {
                entries.push((existing.clone(), layout.to_json()));
                replaced = true;
            } else {
                entries.push((existing.clone(), value.to_json()));
            }
        }
        if !replaced {
            entries.push((name.to_string(), layout.to_json()));
        }
        let mut excess = entries.len().saturating_sub(PREVIEW_LAYOUT_MAX_TEMPLATES);
        if excess > 0 {
            entries.retain(|(existing, _)| {
                if excess > 0 && existing != name && !present.contains(existing) {
                    excess -= 1;
                    false
                } else {
                    true
                }
            });
        }
        let layouts: Map<String, Value> = entries.into_iter().collect();
        let patch = json!({"previewLayouts": Value::Object(layouts)});
        self.settings.preview_layouts = normalize(&patch, &self.settings).preview_layouts;
        self.settings
            .preview_layouts
            .iter()
            .any(|(existing, _)| existing == name)
    }
}

impl Application {
    // ---- セトリ画像 ----

    /// プレビューの曲の再生時間設定。読み込んだデータの曲なら書き出したときの値
    fn preview_played(&self, state: &PreviewState, settings: &Settings) -> PlayedTime {
        state.played.unwrap_or_else(|| self.played_time(settings))
    }

    /// 今の設定と、編集を当てた曲を集める。
    fn preview_inputs(&self, state: &PreviewState) -> PreviewInputs {
        let settings = self.settings();
        let played = self.preview_played(state, &settings);
        let (edited, next_created_at) = state.edited();
        PreviewInputs {
            settings,
            played,
            edited,
            next_created_at,
        }
    }

    /// 選んだ曲で、セトリ画像のウィンドウを開く（開いていれば内容を入れ替える）。
    pub fn open_preview(&self, ids: &Value, options: &Value) -> Value {
        let selected = match self.select(ids, options) {
            Ok(selected) => selected,
            Err(reason) => return fail(reason),
        };
        // 開いているウィンドウは同じものを使い回すので、直した内容が残っていれば先に確かめる
        if !self.may_discard(WindowKind::Main, Discard::ReopenPreview) {
            return fail("cancelled");
        }
        let count = selected.tracks.len();
        // アートワークの読み先と再生時間設定は、曲の出どころ（履歴か読み込んだデータか）で決まる。
        // ロックの外で作る（DB の場所を読むため）
        let artwork = Arc::new(self.artwork_for(&selected.origin));
        let played = match &selected.origin {
            Origin::Db => None,
            Origin::VirtualDj | Origin::Traktor(_) => selected.played,
            Origin::Serato => Some(serato::PLAYED_TIME),
            Origin::Bundle(bundle) => Some(bundle.played),
        };
        let serial = {
            let mut state = lock(&self.state);
            // 同じ URL を読み直させても WebView2 は再読み込みしないので、毎回変える
            state.preview_serial += 1;
            state.preview = Some(PreviewState {
                tracks: Arc::new(selected.tracks),
                next_created_at: Arc::new(selected.next_created_at),
                base_index: selected.base_index,
                title: selected.title,
                dj_name: selected.dj_name,
                edits: Arc::default(),
                undo: VecDeque::new(),
                redo: Vec::new(),
                typing: false,
                artwork,
                played,
            });
            state.preview_serial
        };
        if !self.host.open_preview(serial) {
            return fail("no_window");
        }
        json!({"ok": true, "count": count})
    }

    /// プレビューに出す HTML と、テンプレートの情報。options で選び直した値を覚える。
    ///
    /// `artworkKnown`（画面が受け取り済みのアートワークの数）があれば、HTML にはアートワークの代わりに目印を入れ、
    /// まだ渡していない分だけを `artwork` に入れる。書き出す HTML（save_preview_html）には使わない。
    pub fn get_preview(&self, options: &Value) -> Value {
        sanitize(self.get_preview_impl(options))
    }

    fn get_preview_impl(&self, options: &Value) -> Value {
        // テンプレートを読む前に覚える（読んだ後の変更を見落とさないため）
        self.remember_templates();
        let artwork_known = options
            .get("artworkKnown")
            .and_then(Value::as_u64)
            .and_then(|known| usize::try_from(known).ok());
        let rendered = match self.render_preview(options, None, artwork_known.is_some()) {
            Ok(rendered) => rendered,
            Err(reason) => return fail(reason),
        };
        let artwork = artwork_known.map(|known| rendered.state.artwork.uris_from(known));
        let settings = self.settings();
        let state = &rendered.state;
        let played = self.preview_played(state, &settings);
        let (edited, _) = state.edited();
        let first = to_local(
            start_time(edited[0].created_at_utc, played.seconds),
            &settings.display_time_zone,
        );
        let columns: Vec<Value> = rendered
            .meta
            .columns
            .iter()
            .map(|(id, label)| {
                json!({"id": id, "label": label, "hidden": rendered.hidden.contains(id)})
            })
            .collect();
        let mut warnings = rendered.result.warnings.clone();
        if let Some(missing) = &rendered.fallback_from {
            warnings.push(template_fallback_warning(missing, "表示しています"));
        }
        let scan = self.scan_templates();
        json!({
            "ok": true,
            "html": rendered.result.text,
            "artwork": artwork.unwrap_or_default(),
            "width": rendered.meta.width,
            "columns": columns,
            "templates": json_strings(&sorted_names(&scan)),
            "templateGroups": template_groups_json(&grouped_names(&scan)),
            "rejectedTemplates": rejected_json(&scan.rejected),
            "template": rendered.template,
            "title": state.title.clone().unwrap_or_default(),
            "defaultTitle": format!("Setlist {}", first.format("%Y-%m-%d")),
            "count": state.tracks.len(),
            "djName": state.dj_name(&settings),
            "tracks": state.rows(played, &settings.display_time_zone),
            "edited": !state.edits.is_empty(),
            "canUndo": !state.undo.is_empty(),
            "canRedo": !state.redo.is_empty(),
            "formats": TEXT_FORMATS
                .iter()
                .filter_map(|id| format_spec(id).map(|spec| json!({"id": id, "label": spec.label})))
                .collect::<Vec<Value>>(),
            "columnWidths": widths_json(&rendered.layout.widths),
            // 見出しのセルに data-col がある表のテンプレートだけ、列幅を変えられる
            "resizable": resizable_regex().is_match(&rendered.template_text),
            "warnings": json_strings(&warnings),
            // 選択を保存しようとして保存できなかったときだけ false（保存しなかった呼び出しは true）
            "saved": rendered.saved,
        })
    }

    /// 列幅を覚える（HTML は作り直さない）。reset で列幅を既定に戻す。
    pub fn update_preview_layout(&self, options: &Value) -> Value {
        let Some(options) = options.as_object() else {
            return fail("bad_request");
        };
        // フォルダを見るのはロックの外で行う
        let present: HashSet<String> = self.templates().into_keys().collect();
        let outcome = self.update_settings(|state| {
            state.preview.as_ref()?;
            let mut name = state.settings.preview_template.clone();
            if !present.contains(&name) {
                // 表示は default に替わっている（render_preview と同じ）ので、default の分として覚える
                name = "default".to_string();
            }
            let mut layout = state.layout_for(&name);
            if options.get("reset") == Some(&Value::Bool(true)) {
                layout.widths = Vec::new();
            }
            if let Some(widths) = options.get("columnWidths").and_then(Value::as_object) {
                let mut merged = Map::new();
                for (id, width) in &layout.widths {
                    merged.insert(id.clone(), Value::from(*width));
                }
                for (id, width) in widths {
                    merged.insert(id.clone(), width.clone());
                }
                let cleaned =
                    normalize_preview_layout(Some(&json!({"widths": Value::Object(merged)})));
                layout.widths = cleaned.widths;
            }
            let widths = widths_json(&layout.widths);
            let stored = state.apply_layout(&present, &name, layout);
            Some((widths, stored))
        });
        let Some(((widths, stored), persisted)) = outcome else {
            return fail("no_preview");
        };
        sanitize(json!({"ok": true, "columnWidths": widths, "saved": persisted && stored}))
    }

    pub fn save_preview_image(&self, options: &Value) -> Value {
        let shot = match self.shoot(options) {
            Ok(shot) => shot,
            Err(reason) => return fail(reason),
        };
        let path = match self.save_to_chosen_path(
            WindowKind::Preview,
            &shot.file_name,
            "png",
            &shot.png,
            "preview.save_image",
        ) {
            Ok(path) => path,
            Err(reason) => return fail(reason),
        };
        json!({"ok": true, "path": path, "warnings": shot.warnings})
    }

    pub fn copy_preview_image(&self, options: &Value) -> Value {
        let shot = match self.shoot(options) {
            Ok(shot) => shot,
            Err(reason) => return fail(reason),
        };
        if self.host.copy_image(&shot.png).is_err() {
            logs::failure("preview.copy_image", Some("OSError"));
            return fail("clipboard");
        }
        json!({"ok": true, "warnings": shot.warnings})
    }

    /// 撮影の前に見た目を止め（true）、撮影と後片付けの後に戻す（false）
    pub fn freeze_preview(&self, frozen: &Value) -> Value {
        let Some(frozen) = frozen.as_bool() else {
            return fail("bad_request");
        };
        self.host.freeze(WindowKind::Preview, frozen);
        json!({"ok": true})
    }

    pub fn save_preview_html(&self, options: &Value) -> Value {
        // 画面で計算した列幅、表の幅、本文の幅をそのまま固める（値は描画の側でも検査する）
        let raw = options.get("layout").and_then(Value::as_object);
        let layout = raw.map(|raw| Layout {
            widths: raw
                .get("widths")
                .and_then(Value::as_object)
                .map(|widths| {
                    widths
                        .iter()
                        .filter_map(|(id, width)| Some((id.clone(), width.as_i64()?)))
                        .collect()
                })
                .unwrap_or_default(),
            table_width: int_or_none(raw.get("tableWidth")),
            body_width: int_or_none(raw.get("bodyWidth")),
        });
        let rendered = match self.render_preview(&Value::Null, layout.as_ref(), false) {
            Ok(rendered) => rendered,
            Err(reason) => return fail(reason),
        };
        let result = &rendered.result;
        let path = match self.save_to_chosen_path(
            WindowKind::Preview,
            &result.file_name,
            "html",
            result.encode(),
            "preview.save_html",
        ) {
            Ok(path) => path,
            Err(reason) => return fail(reason),
        };
        let mut warnings = result.warnings.clone();
        if let Some(missing) = &rendered.fallback_from {
            warnings.push(template_fallback_warning(missing, "書き出しました"));
        }
        json!({"ok": true, "path": path, "warnings": json_strings(&warnings)})
    }

    /// 編集表に、まだ反映していない入力があるかを覚える。
    pub fn set_preview_typing(&self, typing: &Value) -> Value {
        let Some(typing) = typing.as_bool() else {
            return fail("bad_request");
        };
        match lock(&self.state).preview.as_mut() {
            Some(preview) => preview.typing = typing,
            None => return fail("no_preview"),
        }
        json!({"ok": true})
    }

    /// セトリ編集・画像化のウィンドウが開いていて、直した内容（入力中のものも）が残っているか。
    pub fn has_unsaved_edits(&self) -> bool {
        if !self.host.preview_is_open() {
            return false;
        }
        lock(&self.state)
            .preview
            .as_ref()
            .is_some_and(|preview| preview.typing || !preview.edits.is_empty())
    }

    /// 直した内容が消える操作をしてよいか。残っていなければ尋ねない。
    pub(super) fn may_discard(&self, window: WindowKind, discard: Discard) -> bool {
        !self.has_unsaved_edits() || self.host.confirm_discard(window, discard)
    }

    /// 曲の文字か経過を編集する。全件の reset、直前の操作の undo、redo も同じ順に処理する。
    /// 返り値は編集表の行（HTML は get_preview で作り直す）。
    pub fn edit_preview(&self, options: &Value) -> Value {
        sanitize(self.edit_preview_impl(options))
    }

    fn edit_preview_impl(&self, options: &Value) -> Value {
        let Some(options) = options.as_object() else {
            return fail("bad_request");
        };
        let settings = self.settings();
        let state = {
            let mut guard = lock(&self.state);
            let Some(preview) = guard.preview.as_mut() else {
                return fail("no_preview");
            };
            if let Err(reason) = preview.edit(options) {
                return fail(reason);
            }
            preview.clone()
        };
        let played = self.preview_played(&state, &settings);
        json!({
            "ok": true,
            "tracks": state.rows(played, &settings.display_time_zone),
            "edited": !state.edits.is_empty(),
            "canUndo": !state.undo.is_empty(),
            "canRedo": !state.redo.is_empty(),
        })
    }

    /// 編集を当てた曲を、テキストの形式（TEXT_FORMATS）で書き出す。
    fn build_preview_export(&self, format_id: &Value) -> Result<ExportResult, &'static str> {
        let format_id = format_id
            .as_str()
            .filter(|id| TEXT_FORMATS.contains(id))
            .ok_or("bad_format")?;
        let state = lock(&self.state).preview.clone().ok_or("no_preview")?;
        let inputs = self.preview_inputs(&state);
        let request = inputs.request(&state);
        render(format_id, &request, None).map_err(|_| {
            logs::failure(&format!("preview.export.{format_id}"), Some("ValueError"));
            "export_failed"
        })
    }

    pub fn copy_preview_export(&self, format_id: &Value) -> Value {
        let result = match self.build_preview_export(format_id) {
            Ok(result) => result,
            Err(reason) => return fail(reason),
        };
        if self.host.copy_text(&result.text).is_err() {
            logs::failure("preview.copy", Some("OSError"));
            return fail("clipboard");
        }
        json!({"ok": true, "warnings": json_strings(&result.warnings)})
    }

    pub fn save_preview_export(&self, format_id: &Value) -> Value {
        let result = match self.build_preview_export(format_id) {
            Ok(result) => result,
            Err(reason) => return fail(reason),
        };
        // build_preview_export が形式を確かめている
        let Some(spec) = format_id.as_str().and_then(format_spec) else {
            return fail("bad_format");
        };
        let path = match self.save_to_chosen_path(
            WindowKind::Preview,
            &result.file_name,
            spec.extension,
            result.encode(),
            "preview.save",
        ) {
            Ok(path) => path,
            Err(reason) => return fail(reason),
        };
        sanitize(json!({"ok": true, "path": path, "warnings": json_strings(&result.warnings)}))
    }

    /// プレビューの選択（テンプレート、タイトル、DJ 名、隠す列）と編集を反映して HTML を作る。
    ///
    /// テンプレートと隠す列は、テンプレートごとに設定へ保存する。キー表記は設定の値を使う。
    /// mark_artwork なら、アートワークの代わりに目印を入れる（get_preview の artworkKnown）。
    fn render_preview(
        &self,
        options: &Value,
        layout: Option<&Layout>,
        mark_artwork: bool,
    ) -> Result<Rendered, &'static str> {
        let empty = Map::new();
        let options = options.as_object().unwrap_or(&empty);
        let templates = self.templates();
        let present: HashSet<String> = templates.keys().cloned().collect();
        let mut saved = true;
        // テンプレートの変更。メモリは state のロックの中で変え、保存はロックの外で行う
        if let Some(name) = options.get("template").and_then(Value::as_str) {
            if templates.contains_key(name) {
                let changed = self.update_settings(|state| {
                    state.preview.as_ref()?;
                    if name == state.settings.preview_template {
                        return None;
                    }
                    state.settings.preview_template = name.to_string();
                    Some(())
                });
                if let Some(((), persisted)) = changed {
                    saved &= persisted;
                }
            }
        }
        let (state, template_name, fallback_from) = {
            let mut guard = lock(&self.state);
            if guard.preview.is_none() {
                return Err("no_preview");
            }
            let mut template_name = guard.settings.preview_template.clone();
            let mut fallback_from = None;
            if !templates.contains_key(&template_name) {
                fallback_from = Some(template_name);
                template_name = "default".to_string();
            }
            if let Some(raw_title) = options.get("title").and_then(Value::as_str) {
                let title: String = py_strip(raw_title)
                    .chars()
                    .take(PREVIEW_TITLE_MAX)
                    .collect();
                if let Some(preview) = guard.preview.as_mut() {
                    preview.title = if title.is_empty() { None } else { Some(title) };
                }
            }
            if let Some(raw_dj_name) = options.get("djName").and_then(Value::as_str) {
                if let Some(preview) = guard.preview.as_mut() {
                    preview.dj_name = Some(clean_dj_name(raw_dj_name));
                }
            }
            let state = guard.preview.clone().ok_or("no_preview")?;
            (state, template_name, fallback_from)
        };
        let template_text = self
            .read_template_from(&templates, &template_name)
            .ok_or("template_missing")?;
        let meta = parse_template_meta(&template_text);
        let known: HashSet<&str> = meta.columns.iter().map(|(id, _)| id.as_str()).collect();
        let mut chosen_layout = lock(&self.state).layout_for(&template_name);
        if let Some(raw_hidden) = options.get("hiddenColumns").and_then(Value::as_array) {
            let chosen: BTreeSet<String> = raw_hidden
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| column_id_ok(id) && known.contains(id))
                .map(str::to_string)
                .collect();
            chosen_layout.hidden = Some(chosen.into_iter().collect());
            let layout = chosen_layout.clone();
            let outcome = self.update_settings(|state| {
                Some(state.apply_layout(&present, &template_name, layout))
            });
            if let Some((stored, persisted)) = outcome {
                saved &= persisted && stored;
            }
        }
        let hidden: BTreeSet<String> = match &chosen_layout.hidden {
            Some(list) => list
                .iter()
                .filter(|id| known.contains(id.as_str()))
                .cloned()
                .collect(),
            None => meta.hidden.clone(),
        };
        let inputs = self.preview_inputs(&state);
        let settings = &inputs.settings;
        let mut request = inputs.request(&state);
        request.hidden_columns = Some(&hidden);
        let artwork = Arc::clone(&state.artwork);
        let loader = move |path: Option<&str>| {
            if mark_artwork {
                artwork.mark(path)
            } else {
                artwork.data_uri(path)
            }
        };
        request.artwork = Some(&loader);
        request.key_notation = &settings.key_notation;
        request.layout = layout;
        let result = match render("html", &request, Some(&template_text)) {
            Ok(result) => result,
            Err(_) => {
                logs::failure("preview.render", Some("ValueError"));
                return Err("export_failed");
            }
        };
        Ok(Rendered {
            state: state.clone(),
            meta,
            hidden,
            result,
            layout: chosen_layout,
            template: template_name,
            template_text,
            fallback_from,
            saved,
        })
    }

    /// 画面が渡した範囲を撮る。範囲は数値と大きさを確かめる。
    fn shoot(&self, options: &Value) -> Result<Shot, &'static str> {
        let state = lock(&self.state).preview.clone();
        let Some(state) = state.filter(|_| self.host.preview_is_open()) else {
            return Err("no_preview");
        };
        let (clip, scale) = parse_capture(options)?;
        let png = match self.host.capture(WindowKind::Preview, clip, scale) {
            Ok(png) => png,
            Err(_) => {
                logs::failure("preview.capture", Some("CaptureError"));
                return Err("capture_failed");
            }
        };
        let inputs = self.preview_inputs(&state);
        let request = inputs.request(&state);
        let file_name =
            make_file_name(&request, "png", "").map_err(|_: ExportError| "export_failed")?;
        Ok(Shot {
            png,
            file_name,
            warnings: request.played_time.warning().into_iter().collect(),
        })
    }
}
