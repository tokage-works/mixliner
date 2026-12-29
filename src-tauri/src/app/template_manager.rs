//! テンプレートの管理のウィンドウから呼ばれる処理（一覧、見本、AI への依頼文、HTML の編集、取り込み、名前の変更、削除）。
//!
//! 依頼文と、答えの読み取りは crate::export::template_ai、見本の曲は sample.rs。
//! 書くのは `userData/templates/` の中だけ。変えたり消したりするファイルは名前で受け、
//! 一覧にある自分のテンプレートから引く（画面からパスは受けない）。

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::Utc;
use serde_json::{json, Value};

use super::json::{rejected_json, sanitize};
use super::sample::{sample_artwork, sample_tracks, SAMPLE_DJ, SAMPLE_TITLE};
use super::templates::{
    grouped_names, load_template_file, TemplateEntry, TemplateReadError, OWN_GROUP,
};
use super::{base_request, fail, Application, State, WindowKind};
use crate::export::template_ai::{
    extract_template, fix_prompt, is_only_prompt, review_template, template_prompt, writing_guide,
    TemplateReview,
};
use crate::export::{parse_template_meta, render};
use crate::jscompat::py_strip;
use crate::json_file::{rename_with_retry, write_file_atomic};
use crate::logs;
use crate::model::{PlayedTime, PlayedTimeSource};
use crate::settings::{is_template_name, TEMPLATE_NAME_MAX};
use crate::sync::lock;

/// Windows がファイル名に使わせない名前（拡張子を付けても使えない）
const RESERVED_NAMES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// 編集するファイルと同じフォルダに置く、書き方の説明
const GUIDE_FILE: &str = "書き方.txt";

/// ユーザーのフォルダの .html の（名前, 更新時刻, 大きさ）。変わったかを見分けるために比べる
pub(super) type TemplatesStamp = Vec<(String, u128, u64)>;

fn text_of<'a>(options: &'a Value, key: &str) -> Option<&'a str> {
    options.get(key).and_then(Value::as_str)
}

/// 大文字小文字を区別しないで比べるための形（Windows のファイル名と同じ扱いにする）
fn folded(name: &str) -> String {
    name.to_lowercase()
}

fn is_reserved(name: &str) -> bool {
    let stem = folded(name.split('.').next().unwrap_or(name));
    let stem = stem.trim_end();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            rest.len() == 1 && rest != "0" && rest.as_bytes()[0].is_ascii_digit()
        })
    };
    RESERVED_NAMES.contains(&stem) || numbered("com") || numbered("lpt")
}

/// 付けてよい名前にする。使えなければ None
fn clean_name(raw: Option<&str>) -> Option<String> {
    let name = py_strip(raw?);
    (is_template_name(name) && !is_reserved(name)).then(|| name.to_string())
}

/// `base` から作る、まだ使っていない名前（`base-2`、`base-3`…）。`used` は folded の形
fn free_name(base: &str, used: &HashSet<String>) -> String {
    // 「emo-dark-2」から作るときは「emo-dark-3」にする
    let stem = match base.rsplit_once('-') {
        Some((stem, number))
            if !stem.is_empty()
                && (1..=3).contains(&number.len())
                && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            stem
        }
        _ => base,
    };
    // 番号を足しても長さの上限に収める
    let stem: String = stem.chars().take(TEMPLATE_NAME_MAX - 5).collect();
    let stem = stem.trim_end();
    (2..)
        .map(|number: u32| format!("{stem}-{number}"))
        .find(|name| !used.contains(&folded(name)))
        .unwrap_or_default()
}

/// 同じ名前（大文字小文字も同じ）の同梱のテンプレートがあるか
fn has_bundled(name: &str) -> bool {
    crate::templates::BUNDLED_TEMPLATES
        .iter()
        .any(|(known, _)| *known == name)
}

impl State {
    /// テンプレートの名前を変えた（`to` が None なら消した）ことを、設定の選択と列の設定に反映する。
    /// `remains` は、消した名前の同梱のテンプレートが残っているか
    fn follow_template(&mut self, name: &str, to: Option<&str>, remains: bool) {
        let settings = &mut self.settings;
        if settings.preview_template == name && !(to.is_none() && remains) {
            settings.preview_template = to.unwrap_or("default").to_string();
        }
        if let Some(to) = to {
            settings.preview_layouts.retain(|(known, _)| known != to);
        }
        match to {
            Some(to) => {
                for (known, _) in &mut settings.preview_layouts {
                    if known == name {
                        *known = to.to_string();
                    }
                }
            }
            None => settings.preview_layouts.retain(|(known, _)| known != name),
        }
    }
}

impl Application {
    // ---- 開く ----

    /// テンプレートの管理のウィンドウを開く（開いていれば前に出す）。
    pub fn open_template_manager(&self) -> Value {
        self.open_templates_from(WindowKind::Main)
    }

    /// セトリ編集・画像化から、今のテンプレートを選んだ状態で管理のウィンドウを開く。
    pub fn manage_template(&self, name: &Value) -> Value {
        lock(&self.state).template_focus = name.as_str().map(str::to_string);
        self.open_templates_from(WindowKind::Preview)
    }

    fn open_templates_from(&self, from: WindowKind) -> Value {
        if !self.host.open_templates(from) {
            return fail("open_failed");
        }
        json!({"ok": true})
    }

    fn templates_stamp(&self) -> TemplatesStamp {
        let Ok(entries) = fs::read_dir(self.user_templates_dir()) else {
            return Vec::new();
        };
        let mut stamp: TemplatesStamp = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !folded(&name).ends_with(".html") {
                    return None;
                }
                let info = entry.metadata().ok()?;
                let modified = info
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |elapsed| elapsed.as_nanos());
                Some((name, modified, info.len()))
            })
            .collect();
        stamp.sort();
        stamp
    }

    /// セトリ編集・画像化が読み直したときの、テンプレートのフォルダの様子を覚える。
    pub(super) fn remember_templates(&self) {
        let stamp = self.templates_stamp();
        lock(&self.state).templates_seen = stamp;
    }

    /// 最後に読み直した後で、テンプレートのフォルダが変わったか。
    pub fn templates_changed(&self) -> Value {
        let stamp = self.templates_stamp();
        let changed = lock(&self.state).templates_seen != stamp;
        json!({"ok": true, "changed": changed})
    }

    fn stamp_text(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.templates_stamp().hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// テンプレートのフォルダの様子。`get_templates` の `stamp` と違えば、読み直すものがある。
    /// エディターで直している間、画面が 1 秒ごとに呼ぶので、ファイルの中身は読まない
    pub fn template_files_stamp(&self) -> Value {
        json!({"ok": true, "stamp": self.stamp_text()})
    }

    // ---- 一覧と見本 ----

    /// 一覧（自分のもの、同梱のものを見出しごと）と、使えないファイル。
    /// `focus` は、セトリ編集・画像化から開いたときに選ぶ名前（1 回だけ返す）
    pub fn get_templates(&self) -> Value {
        // 読む間に変わったら次に気づけるよう、先に取る
        let stamp = self.stamp_text();
        let scan = self.scan_templates();
        let is_own = |name: &String| matches!(scan.found.get(name), Some(TemplateEntry::User(_)));
        let grouped = grouped_names(&scan);
        let mut own: Vec<&String> = scan.found.keys().filter(|name| is_own(name)).collect();
        own.sort();
        let mut groups = Vec::new();
        if !own.is_empty() {
            groups.push(json!({"label": OWN_GROUP, "own": true, "names": own}));
        }
        for (label, names) in &grouped {
            let names: Vec<&String> = names.iter().filter(|name| !is_own(name)).collect();
            if !names.is_empty() {
                groups.push(json!({"label": label, "own": false, "names": names}));
            }
        }
        let (focus, current) = {
            let mut state = lock(&self.state);
            (
                state.template_focus.take(),
                state.settings.preview_template.clone(),
            )
        };
        sanitize(json!({
            "ok": true,
            "stamp": stamp,
            "groups": groups,
            "rejected": rejected_json(&scan.rejected),
            "focus": focus.filter(|name| scan.found.contains_key(name)),
            "current": current,
        }))
    }

    /// 名前のテンプレートの中身。一覧に無ければ None（default に置き換えない）
    fn template_text(&self, name: &str) -> Option<(String, bool)> {
        let found = self.templates();
        let own = matches!(found.get(name)?, TemplateEntry::User(_));
        Some((self.read_template_from(&found, name)?, own))
    }

    /// 見本（架空の曲）で描いた HTML と、画像の幅
    fn render_sample(&self, template: &str) -> Option<(String, i64)> {
        let settings = self.settings();
        let tracks = sample_tracks();
        let played = PlayedTime {
            seconds: 0,
            source: PlayedTimeSource::Manual,
        };
        let mut request = base_request(&settings, played, &tracks, 0, Some(SAMPLE_TITLE));
        request.exported_at_utc = Utc::now();
        if settings.dj_name.is_empty() {
            request.dj_name = SAMPLE_DJ;
        }
        request.key_notation = &settings.key_notation;
        let artwork = |path: Option<&str>| sample_artwork(path);
        request.artwork = Some(&artwork);
        let result = render("html", &request, Some(template)).ok()?;
        Some((result.text, parse_template_meta(template).width))
    }

    /// 選んだテンプレートの見本。
    pub fn show_template(&self, name: &Value) -> Value {
        let Some((name, (text, own))) = name
            .as_str()
            .and_then(|name| Some((name, self.template_text(name)?)))
        else {
            return fail("template_missing");
        };
        let Some((html, width)) = self.render_sample(&text) else {
            return fail("export_failed");
        };
        json!({
            "ok": true,
            "name": name,
            "own": own,
            // 自分のものが、同じ名前の同梱のものの代わりに使われている（大文字小文字が違えば、両方が並ぶ）
            "replacesBundled": own && has_bundled(name),
            "html": html,
            "width": width,
        })
    }

    // ---- AI への依頼文 ----

    pub fn copy_template_prompt(&self, options: &Value) -> Value {
        let Some(name) = text_of(options, "name") else {
            return fail("bad_request");
        };
        let Some((text, _)) = self.template_text(name) else {
            return fail("template_missing");
        };
        let request = text_of(options, "request").unwrap_or_default();
        self.copy_template_text(&template_prompt(&text, request))
    }

    fn copy_template_text(&self, text: &str) -> Value {
        if self.host.copy_text(text).is_err() {
            logs::failure("templates.copy", Some("OSError"));
            return fail("clipboard");
        }
        json!({"ok": true})
    }

    // ---- HTML を自分で編集 ----

    /// エディターで直すためのファイルを、フォルダで示す。同梱のものはコピーを作って選ぶ。`{name, own}`
    pub fn edit_template_html(&self, options: &Value) -> Value {
        let Some(name) = text_of(options, "name") else {
            return fail("bad_request");
        };
        let folder = self.user_templates_dir();
        let own = options.get("own").and_then(Value::as_bool) == Some(true);
        let (name, path) = if own {
            match self.own_file(name) {
                Some(path) => (name.to_string(), path),
                None => return fail("template_missing"),
            }
        } else {
            let Some((text, _)) = self.template_text(name) else {
                return fail("template_missing");
            };
            let base = clean_name(Some(name)).unwrap_or_else(|| "template".to_string());
            let copy = free_name(&base, &self.used_names());
            let path = folder.join(format!("{copy}.html"));
            let written =
                fs::create_dir_all(&folder).and_then(|()| write_file_atomic(&path, &text));
            if written.is_err() {
                logs::failure("templates.copy_file", Some("OSError"));
                return fail("write_failed");
            }
            self.use_new_template(&copy);
            (copy, path)
        };
        // 書き方の説明を隣に置く。置けなくても、編集はできる
        let guide = writing_guide();
        let guide_path = folder.join(GUIDE_FILE);
        if fs::read(&guide_path).ok().as_deref() != Some(guide.as_bytes())
            && write_file_atomic(&guide_path, &guide).is_err()
        {
            logs::failure("templates.guide", Some("OSError"));
        }
        let opened = self.host.reveal_file(&path.to_string_lossy()).is_ok();
        if !opened {
            logs::failure("templates.open", Some("OSError"));
        }
        json!({"ok": true, "name": name, "created": !own, "opened": opened})
    }

    /// 自分のテンプレートのファイル。書き間違えて一覧から外れているものも含む
    fn own_file(&self, name: &str) -> Option<PathBuf> {
        let mut scan = self.scan_templates();
        if let Some(TemplateEntry::User(path)) = scan.found.remove(name) {
            return Some(path);
        }
        scan.rejected
            .iter()
            .find(|(file_name, _)| {
                Path::new(file_name)
                    .file_stem()
                    .is_some_and(|stem| stem == name)
            })
            .map(|(file_name, _)| self.user_templates_dir().join(file_name))
    }

    /// 新しく作ったテンプレートを、セトリ編集・画像化で使うものにする（すぐ使うため）。
    /// 前の中身に合わせた列の選択と幅は、新しい中身には合わないので捨てる
    /// （上書きでなくても、フォルダから手で消したものの分が残っていることがある）
    fn use_new_template(&self, name: &str) {
        self.update_settings(|state| {
            let settings = &mut state.settings;
            settings.preview_layouts.retain(|(known, _)| known != name);
            settings.preview_template = name.to_string();
            Some(())
        });
    }

    // ---- 取り込み ----

    /// 取り込むファイルを選んで、中身を返す。
    pub fn pick_template_file(&self) -> Value {
        let directory = lock(&self.state).last_save_dir.clone();
        let Some(path) = self.host.ask_open_file(
            WindowKind::Templates,
            &directory,
            "取り込むテンプレートを選ぶ",
            "HTML とテキスト",
            &["html", "htm", "txt", "md"],
        ) else {
            return fail("cancelled");
        };
        let path = Path::new(&path);
        match load_template_file(path) {
            Ok(text) => json!({
                "ok": true,
                "text": text,
                "name": path.file_stem().map(|stem| stem.to_string_lossy()),
            }),
            Err(TemplateReadError::TooLarge) => fail("too_large"),
            Err(TemplateReadError::NotUtf8) => fail("not_utf8"),
            Err(TemplateReadError::Unreadable) => fail("read_failed"),
        }
    }

    /// 貼り付けた答えを確かめて、見本と、付ける名前の案を返す。保存はしない。
    /// `{text, base}`。base は元にしたテンプレートの名前
    pub fn check_template(&self, options: &Value) -> Value {
        let Some(answer) = text_of(options, "text") else {
            return fail("bad_request");
        };
        let template = extract_template(answer);
        let mut review = review_template(&template);
        // 依頼文をそのまま貼ったときは、AI に直してもらうことが無い
        let only_prompt = is_only_prompt(answer);
        if only_prompt {
            review.problem = Some(
                "貼り付けたのは、AI に送る依頼文です。AI から返ってきた答えを貼り付けてください"
                    .to_string(),
            );
        }
        let sample = match review.problem {
            None => self.render_sample(&template),
            Some(_) => None,
        };
        if review.problem.is_none() && sample.is_none() {
            review = TemplateReview {
                problem: Some("見本を作れませんでした".to_string()),
                ..review
            };
        }
        let base = clean_name(text_of(options, "base")).unwrap_or_else(|| "template".to_string());
        let (html, width) = sample.unwrap_or_default();
        json!({
            "ok": true,
            "problem": review.problem,
            "fixable": !only_prompt && (review.problem.is_some() || !review.warnings.is_empty()),
            "warnings": review.warnings,
            "html": html,
            "width": width,
            "name": free_name(&base, &self.used_names()),
        })
    }

    /// 見つかった点を AI に直してもらう文をコピーする。
    pub fn copy_fix_prompt(&self, answer: &Value) -> Value {
        let Some(answer) = answer.as_str() else {
            return fail("bad_request");
        };
        match fix_prompt(&review_template(&extract_template(answer))) {
            Some(prompt) => self.copy_template_text(&prompt),
            None => fail("bad_request"),
        }
    }

    /// 一覧に出ている名前と、使えなくて出していないファイルの名前（folded の形）
    fn used_names(&self) -> HashSet<String> {
        let scan = self.scan_templates();
        let rejected = scan.rejected.iter().map(|(file_name, _)| {
            Path::new(file_name)
                .file_stem()
                .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
        });
        scan.found
            .keys()
            .cloned()
            .chain(rejected)
            .map(|name| folded(&name))
            .collect()
    }

    fn is_bundled_name(&self, name: &str) -> bool {
        let name = folded(name);
        crate::templates::BUNDLED_TEMPLATES
            .iter()
            .any(|(known, _)| folded(known) == name)
    }

    /// ユーザーのフォルダにある、同じ名前（大文字小文字は区別しない）のファイル
    fn existing_file(&self, name: &str) -> Option<PathBuf> {
        let wanted = folded(&format!("{name}.html"));
        fs::read_dir(self.user_templates_dir())
            .ok()?
            .filter_map(Result::ok)
            .find(|entry| folded(&entry.file_name().to_string_lossy()) == wanted)
            .map(|entry| entry.path())
    }

    /// 貼り付けた答えを、自分のテンプレートとして保存し、セトリ編集・画像化で選ぶ。`{name, text, overwrite}`
    pub fn save_template(&self, options: &Value) -> Value {
        let Some(answer) = text_of(options, "text") else {
            return fail("bad_request");
        };
        let Some(name) = clean_name(text_of(options, "name")) else {
            return fail("bad_name");
        };
        if self.is_bundled_name(&name) {
            return fail("bundled_name");
        }
        let template = extract_template(answer);
        if review_template(&template).problem.is_some() {
            return fail("bad_template");
        }
        let existing = self.existing_file(&name);
        let overwrite = options.get("overwrite").and_then(Value::as_bool) == Some(true);
        if existing.is_some() && !overwrite {
            return fail("exists");
        }
        let folder = self.user_templates_dir();
        // 上書きは、今のファイル名（大文字小文字）のまま行う
        let path = existing.unwrap_or_else(|| folder.join(format!("{name}.html")));
        let written =
            fs::create_dir_all(&folder).and_then(|()| write_file_atomic(&path, &template));
        if written.is_err() {
            logs::failure("templates.save", Some("OSError"));
            return fail("write_failed");
        }
        let name = path
            .file_stem()
            .map_or(name, |stem| stem.to_string_lossy().into_owned());
        self.use_new_template(&name);
        json!({"ok": true, "name": name})
    }

    // ---- 名前の変更と削除 ----

    /// 一覧にある自分のテンプレートのファイル
    fn own_template(&self, name: Option<&str>) -> Option<(String, PathBuf)> {
        let name = name?;
        match self.templates().remove(name)? {
            TemplateEntry::User(path) => Some((name.to_string(), path)),
            TemplateEntry::Bundled(_) => None,
        }
    }

    /// 自分のテンプレートの名前を変える。`{name, to}`
    pub fn rename_template(&self, options: &Value) -> Value {
        let Some((name, path)) = self.own_template(text_of(options, "name")) else {
            return fail("template_missing");
        };
        let Some(to) = clean_name(text_of(options, "to")) else {
            return fail("bad_name");
        };
        if to == name {
            return json!({"ok": true, "name": name});
        }
        // 大文字小文字だけの変更は、同じファイルなので通す（それで同梱のものを隠すことになるときは断る）
        let same_file = folded(&to) == folded(&name);
        if has_bundled(&to) || (!same_file && self.is_bundled_name(&to)) {
            return fail("bundled_name");
        }
        if !same_file && self.existing_file(&to).is_some() {
            return fail("exists");
        }
        let target = self.user_templates_dir().join(format!("{to}.html"));
        if rename_with_retry(&path, &target).is_err() {
            logs::failure("templates.rename", Some("OSError"));
            return fail("write_failed");
        }
        self.update_settings(|state| {
            state.follow_template(&name, Some(&to), false);
            Some(())
        });
        json!({"ok": true, "name": to})
    }

    /// 自分のテンプレートを消す。確かめるのは画面の側で行う。
    pub fn delete_template(&self, name: &Value) -> Value {
        let Some((name, path)) = self.own_template(name.as_str()) else {
            return fail("template_missing");
        };
        if fs::remove_file(&path).is_err() {
            logs::failure("templates.delete", Some("OSError"));
            return fail("delete_failed");
        }
        let remains = self.templates().contains_key(&name);
        self.update_settings(|state| {
            state.follow_template(&name, None, remains);
            Some(())
        });
        json!({"ok": true})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_and_odd_names_are_refused() {
        for name in ["CON", "nul", "Com1", "lpt9", "con.txt", "aux "] {
            assert!(is_reserved(name), "{name}");
        }
        for name in ["console", "com", "com0", "com10", "コン", "my-party"] {
            assert!(!is_reserved(name), "{name}");
        }
        assert_eq!(clean_name(Some("  夏の夜 ")), Some("夏の夜".to_string()));
        for name in ["", "  ", "..", "a/b", r"..\a", "CON"] {
            assert_eq!(clean_name(Some(name)), None, "{name}");
        }
        assert_eq!(clean_name(None), None);
    }

    #[test]
    fn free_names_count_up() {
        let used: HashSet<String> = ["emo-dark", "emo-dark-2", "a-2"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(free_name("emo-dark", &used), "emo-dark-3");
        assert_eq!(free_name("Emo-Dark-2", &used), "Emo-Dark-3");
        assert_eq!(free_name("flyer", &used), "flyer-2");
        assert_eq!(free_name("-2", &used), "-2-2");
        let long = free_name(&"あ".repeat(TEMPLATE_NAME_MAX), &used);
        assert!(is_template_name(&long), "{long}");
    }
}
