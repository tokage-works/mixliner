//! テンプレートの一覧と読み込み（同梱のものと、ユーザーのフォルダのもの）。
//!
//! 同梱のテンプレートを埋め込む処理は crate::templates にある。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use super::Application;
use crate::export::{template_problem, MAX_TEMPLATE_BYTES};
use crate::logs;
use crate::settings::{is_template_name, TEMPLATE_NAME_MAX};
use crate::sync::lock;
use crate::templates::{bundled, normalize_newlines};

/// テンプレートの置き場所
#[derive(Clone)]
pub(super) enum TemplateEntry {
    /// exe に埋め込んだもの
    Bundled(&'static str),
    User(PathBuf),
}

/// テンプレートの形式の確認結果。path -> ((更新時刻 ns, 大きさ), 使えない理由。使えるなら None)
pub(super) type TemplateChecks = HashMap<PathBuf, ((u128, u64), Option<String>)>;

/// 同梱のものとユーザーのフォルダのテンプレートの一覧
pub(super) struct TemplateScan {
    /// 名前 -> 置き場所
    pub(super) found: HashMap<String, TemplateEntry>,
    /// ユーザーのフォルダで一覧に出さなかったもの（ファイル名, 理由）。ファイル名の順
    pub(super) rejected: Vec<(String, String)>,
}

/// テンプレートのファイルを読めなかった理由
enum TemplateReadError {
    TooLarge,
    NotUtf8,
    Unreadable,
}

impl TemplateReadError {
    /// 画面に出す理由
    fn reason(&self) -> String {
        match self {
            TemplateReadError::TooLarge => "1 MiB を超えている".to_string(),
            TemplateReadError::NotUtf8 => "UTF-8 ではない".to_string(),
            TemplateReadError::Unreadable => "読めない".to_string(),
        }
    }
}

/// 同梱のテンプレート（改行は LF にそろえてある）。最初に使うときに作る。
fn bundled_templates() -> &'static [(&'static str, String)] {
    static CACHE: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    CACHE.get_or_init(bundled)
}

/// テンプレートを UTF-8 で読む。大きすぎるもの、読めないものは None。改行は LF にそろえる。
fn read_template_file(path: &Path) -> Option<String> {
    load_template_file(path).ok()
}

/// テンプレートを UTF-8 で読む。読めなければその理由。改行は LF にそろえる。
fn load_template_file(path: &Path) -> Result<String, TemplateReadError> {
    match fs::metadata(path) {
        Ok(info) if info.len() > MAX_TEMPLATE_BYTES => return Err(TemplateReadError::TooLarge),
        Ok(_) => {}
        Err(_) => {
            logs::failure("template.read", Some("OSError"));
            return Err(TemplateReadError::Unreadable);
        }
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(_) => {
            logs::failure("template.read", Some("OSError"));
            return Err(TemplateReadError::Unreadable);
        }
    };
    match String::from_utf8(bytes) {
        Ok(text) => Ok(normalize_newlines(&text)),
        Err(_) => {
            logs::failure("template.read", Some("UnicodeDecodeError"));
            Err(TemplateReadError::NotUtf8)
        }
    }
}

/// ユーザーのフォルダのテンプレートの名前が規則に合わない理由（合えば None）
fn template_name_problem(name: &str) -> Option<String> {
    if is_template_name(name) {
        None
    } else if name.chars().count() > TEMPLATE_NAME_MAX {
        Some(format!("名前が長すぎる（{TEMPLATE_NAME_MAX} 文字まで）"))
    } else {
        Some("名前に使えない文字がある".to_string())
    }
}

/// 設定のテンプレートが無くて default を使ったときの警告
pub(super) fn template_fallback_warning(name: &str, action: &str) -> String {
    format!("テンプレート「{name}」が見つからないため、default で{action}。")
}

/// 一覧に出すテンプレートの名前（並べ替え済み）
pub(super) fn sorted_names(scan: &TemplateScan) -> Vec<String> {
    let mut names: Vec<String> = scan.found.keys().cloned().collect();
    names.sort();
    names
}

/// `Path.stem`（先頭のピリオドだけの名前は拡張子を持たない）
fn template_stem(file_name: &str) -> Option<&str> {
    let split = file_name.len().checked_sub(5)?;
    if !file_name.is_char_boundary(split) || !file_name[split..].eq_ignore_ascii_case(".html") {
        return None;
    }
    if file_name[..split].is_empty() {
        // ".html" という名前。Python の Path(".html").stem は ".html" のまま
        return Some(file_name);
    }
    Some(&file_name[..split])
}

impl Application {
    // ---- テンプレート ----

    pub(super) fn user_templates_dir(&self) -> PathBuf {
        self.user_data.join("templates")
    }

    pub(super) fn templates(&self) -> HashMap<String, TemplateEntry> {
        self.scan_templates().found
    }

    /// 同梱のものと、ユーザーのフォルダにある .html のうち名前の規則とテンプレートの形式に合うものすべて。
    /// 名前はファイル名（拡張子なし）。後者を優先する（同梱のものを上書きできる）。
    /// 合わなかったものは、ファイル名と理由を `rejected` に入れる。
    ///
    /// 呼ぶたびにフォルダを見直すので、置いたファイルは再起動せずに一覧へ出る。
    pub(super) fn scan_templates(&self) -> TemplateScan {
        let mut found: HashMap<String, TemplateEntry> = HashMap::new();
        let mut rejected: Vec<(String, String)> = Vec::new();
        for (name, text) in bundled_templates() {
            found.insert((*name).to_string(), TemplateEntry::Bundled(text.as_str()));
        }
        let Ok(entries) = fs::read_dir(self.user_templates_dir()) else {
            return TemplateScan { found, rejected };
        };
        let mut files: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let file_name = entry.file_name().to_string_lossy().into_owned();
                template_stem(&file_name)?;
                Some((file_name, entry.path()))
            })
            .collect();
        // Windows の Path と同じく、大文字小文字を区別せずに並べる
        files.sort_by_key(|(file_name, _)| file_name.to_lowercase());
        for (file_name, path) in files {
            let Some(stem) = template_stem(&file_name) else {
                continue;
            };
            // 名前が規則に合わないものは、中身を読まずに弾く。フォルダなど、ファイルでないものは黙って飛ばす
            let problem = match template_name_problem(stem) {
                Some(reason) if path.is_file() => Some(reason),
                Some(_) => continue,
                None => match self.template_file_problem(&path, &file_name) {
                    Some(problem) => problem,
                    None => continue,
                },
            };
            match problem {
                None => {
                    found.insert(stem.to_string(), TemplateEntry::User(path));
                }
                Some(reason) => rejected.push((file_name, reason)),
            }
        }
        TemplateScan { found, rejected }
    }

    /// 形式に合わない理由。`Some(None)` なら使える。ファイルでないもの（フォルダ、消えたもの）は None。
    /// 結果はファイルが変わるまで覚えておく。
    fn template_file_problem(&self, path: &Path, file_name: &str) -> Option<Option<String>> {
        let info = fs::metadata(path).ok()?;
        if !info.is_file() {
            return None;
        }
        let modified = info
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |elapsed| elapsed.as_nanos());
        let stamp = (modified, info.len());
        if let Some((cached_stamp, problem)) = lock(&self.template_checks).get(path) {
            if *cached_stamp == stamp {
                return Some(problem.clone());
            }
        }
        let problem = match load_template_file(path) {
            Ok(text) => template_problem(&text).map(|detail| format!("形式が違う：{detail}")),
            Err(err) => Some(err.reason()),
        };
        if problem.is_some() {
            // 形式に合わないファイルは一覧に出さない。ログにも残す（変わるまで 1 回）
            logs::failure(&format!("template.skip {file_name}"), None);
        }
        lock(&self.template_checks).insert(path.to_path_buf(), (stamp, problem.clone()));
        Some(problem)
    }

    pub(super) fn read_template_from(
        &self,
        templates: &HashMap<String, TemplateEntry>,
        name: &str,
    ) -> Option<String> {
        match templates.get(name).or_else(|| templates.get("default"))? {
            TemplateEntry::Bundled(text) => Some((*text).to_string()),
            TemplateEntry::User(path) => read_template_file(path),
        }
    }
}
