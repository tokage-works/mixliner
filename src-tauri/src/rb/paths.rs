//! rekordbox 関連のパスと設定ファイルの読み取り。
//!
//! Python 版は Windows の `os.path`（ntpath）で組み立てているので、結果の文字列を同じにするために
//! `nt_join`、`nt_dirname`、`nt_abspath`、`nt_relpath` を用意した（区切りは `\`、`..` の畳み込みも同じ）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::jscompat::JS_S_CLASS;
use crate::runtime;

const SEP: char = '\u{5c}';

fn is_sep(c: char) -> bool {
    c == SEP || c == '/'
}

#[derive(Debug, Clone)]
pub struct PlatformEnv {
    /// sys.platform の値（win32 / darwin など）
    pub platform: String,
    pub home: String,
    /// 空なら未指定（Python 版の None と同じ扱い）
    pub app_data: String,
}

/// `os.path.expanduser("~")`（Windows）と同じ。
fn expand_home() -> String {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return profile.to_string_lossy().into_owned();
    }
    match std::env::var_os("HOMEPATH") {
        None => "~".to_string(),
        Some(path) => {
            let drive = std::env::var_os("HOMEDRIVE")
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            nt_join(&drive, &path.to_string_lossy())
        }
    }
}

/// `str(Path(...))` と同じく、区切りと重複を正規化した文字列にする。
fn path_to_string(path: &Path) -> String {
    path.components()
        .collect::<PathBuf>()
        .to_string_lossy()
        .into_owned()
}

pub fn current_env() -> PlatformEnv {
    PlatformEnv {
        platform: "win32".to_string(),
        home: expand_home(),
        app_data: path_to_string(&runtime::app_data_dir()),
    }
}

// ---- ntpath と同じ動きの関数 ----

/// `ntpath.splitroot`（Python 3.12）。(ドライブ, ルート, 残り) を返す。
fn nt_splitroot(p: &str) -> (String, String, String) {
    let chars: Vec<char> = p.chars().collect();
    let norm: Vec<char> = chars
        .iter()
        .map(|c| if *c == '/' { SEP } else { *c })
        .collect();
    let take = |from: usize, to: usize| -> String {
        let to = to.min(chars.len());
        let from = from.min(to);
        chars[from..to].iter().collect()
    };
    if norm.first() == Some(&SEP) {
        if norm.get(1) == Some(&SEP) {
            // UNC のドライブ。\server\share、または \?\UNC\server\share
            let unc: String = norm.iter().take(8).collect::<String>().to_uppercase();
            let start = if unc == "\u{5c}\u{5c}?\u{5c}UNC\u{5c}" {
                8
            } else {
                2
            };
            let find = |from: usize| {
                norm[from.min(norm.len())..]
                    .iter()
                    .position(|c| *c == SEP)
                    .map(|i| i + from)
            };
            let Some(index) = find(start) else {
                return (p.to_string(), String::new(), String::new());
            };
            let Some(index2) = find(index + 1) else {
                return (p.to_string(), String::new(), String::new());
            };
            return (
                take(0, index2),
                take(index2, index2 + 1),
                take(index2 + 1, chars.len()),
            );
        }
        // ドライブなしでルートだけ
        return (String::new(), take(0, 1), take(1, chars.len()));
    }
    if norm.get(1) == Some(&':') {
        if norm.get(2) == Some(&SEP) {
            return (take(0, 2), take(2, 3), take(3, chars.len()));
        }
        return (take(0, 2), String::new(), take(2, chars.len()));
    }
    (String::new(), String::new(), p.to_string())
}

/// `ntpath.join(a, b)`。
pub fn nt_join(a: &str, b: &str) -> String {
    let (mut result_drive, mut result_root, mut result_path) = nt_splitroot(a);
    let (p_drive, p_root, p_path) = nt_splitroot(b);
    if !p_root.is_empty() {
        // 絶対パス（ルートつき）なら、後ろのパスで置き換える
        if !p_drive.is_empty() || result_drive.is_empty() {
            result_drive = p_drive;
        }
        result_root = p_root;
        result_path = p_path;
    } else if !p_drive.is_empty() && p_drive != result_drive {
        if p_drive.to_lowercase() != result_drive.to_lowercase() {
            // 別のドライブなら、前のパスを無視する
            result_drive = p_drive;
            result_root = p_root;
            result_path = p_path;
        } else {
            result_drive = p_drive;
            append_relative(&mut result_path, &p_path);
        }
    } else {
        append_relative(&mut result_path, &p_path);
    }
    let needs_sep = !result_path.is_empty()
        && result_root.is_empty()
        && result_drive
            .chars()
            .last()
            .is_some_and(|c| c != ':' && !is_sep(c));
    if needs_sep {
        return format!("{result_drive}{SEP}{result_path}");
    }
    format!("{result_drive}{result_root}{result_path}")
}

fn append_relative(result_path: &mut String, p_path: &str) {
    if result_path.chars().last().is_some_and(|c| !is_sep(c)) {
        result_path.push(SEP);
    }
    result_path.push_str(p_path);
}

/// `ntpath.dirname`。
pub fn nt_dirname(p: &str) -> String {
    let (drive, root, rest) = nt_splitroot(p);
    let chars: Vec<char> = rest.chars().collect();
    let mut i = chars.len();
    while i > 0 && !is_sep(chars[i - 1]) {
        i -= 1;
    }
    let head: String = chars[..i].iter().collect();
    format!("{drive}{root}{}", head.trim_end_matches(is_sep))
}

/// `ntpath.abspath`。相対パスは現在のフォルダから求め、`..` と `.` を畳む。
pub fn nt_abspath(p: &str) -> String {
    let target = if p.is_empty() { "." } else { p };
    match std::path::absolute(target) {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => p.to_string(),
    }
}

/// `ntpath.relpath(path, start)`。ドライブが違えば None（Python 版は ValueError）。
pub fn nt_relpath(path: &str, start: &str) -> Option<String> {
    let path = nt_abspath(path);
    let start = nt_abspath(start);
    let (start_drive, _, start_rest) = nt_splitroot(&start);
    let (path_drive, _, path_rest) = nt_splitroot(&path);
    if start_drive.to_lowercase() != path_drive.to_lowercase() {
        return None;
    }
    let split = |text: &str| -> Vec<String> {
        text.split(SEP)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    };
    let start_list = split(&start_rest);
    let path_list = split(&path_rest);
    let common = start_list
        .iter()
        .zip(path_list.iter())
        .take_while(|(a, b)| a.to_lowercase() == b.to_lowercase())
        .count();
    let mut rel_list: Vec<String> = vec!["..".to_string(); start_list.len() - common];
    rel_list.extend_from_slice(&path_list[common..]);
    if rel_list.is_empty() {
        return Some(".".to_string());
    }
    let mut parts = rel_list.iter();
    let mut joined = parts.next().cloned().unwrap_or_default();
    for part in parts {
        joined = nt_join(&joined, part);
    }
    Some(joined)
}

/// `ntpath.isabs`（Python 3.12）。
fn nt_isabs(s: &str) -> bool {
    let head: Vec<char> = s
        .chars()
        .take(3)
        .map(|c| if c == '/' { SEP } else { c })
        .collect();
    head.first() == Some(&SEP) || (head.get(1) == Some(&':') && head.get(2) == Some(&SEP))
}

// ---- rekordbox のパス ----

/// Windows 以外は macOS 相当として扱う。
pub fn pioneer_root(env: &PlatformEnv) -> String {
    if env.platform == "win32" {
        let base = if env.app_data.is_empty() {
            nt_join(&nt_join(&env.home, "AppData"), "Roaming")
        } else {
            env.app_data.clone()
        };
        return nt_join(&base, "Pioneer");
    }
    let path = nt_join(&env.home, "Library");
    nt_join(&nt_join(&path, "Application Support"), "Pioneer")
}

pub fn options_file_path(env: &PlatformEnv) -> String {
    let path = nt_join(&pioneer_root(env), "rekordboxAgent");
    nt_join(&nt_join(&path, "storage"), "options.json")
}

/// rekordbox 本体の設定ファイル。7.x でもフォルダ名は rekordbox6。
pub fn rekordbox_settings_path(env: &PlatformEnv) -> String {
    nt_join(
        &nt_join(&pioneer_root(env), "rekordbox6"),
        "rekordbox3.settings",
    )
}

fn playback_time_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let ws = JS_S_CLASS;
        let pattern =
            format!(r#"<VALUE[{ws}]+name="playedTime"[{ws}]+val="([0-9]{{1,4}})"[{ws}]*/>"#);
        // 固定の正規表現なので、組み立てに失敗することはない
        Regex::new(&pattern).expect("playedTime regex")
    })
}

/// 設定ファイルから再生時間設定（秒）だけを取り出す。ほかの値は読み取らない。
pub fn parse_playback_time(text: &str) -> Option<i64> {
    let caps = playback_time_regex().captures(text)?;
    caps.get(1)?.as_str().parse().ok()
}

/// 不正な UTF-8 は U+FFFD にして読む（Python 版の errors="replace"）。読めなければ None。
fn read_text_lossy(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn read_playback_time(path: &str) -> Option<i64> {
    parse_playback_time(&read_text_lossy(path)?)
}

/// options.json を読む。失敗時は None（エラーは返さない）。
///
/// 先頭に BOM があると JSON.parse と同じく失敗し、NaN / Infinity も受け付けない。
pub fn read_options(env: &PlatformEnv) -> Option<HashMap<String, String>> {
    let text = read_text_lossy(&options_file_path(env))?;
    let data: serde_json::Value = serde_json::from_str(&text).ok()?;
    let pairs = data.as_object()?.get("options")?.as_array()?;
    let mut out: HashMap<String, String> = HashMap::new();
    for pair in pairs {
        if let Some(items) = pair.as_array() {
            if items.len() >= 2 {
                if let (Some(name), Some(value)) = (items[0].as_str(), items[1].as_str()) {
                    out.insert(name.to_string(), value.to_string());
                }
            }
        }
    }
    Some(out)
}

pub fn resolve_db_path(override_path: Option<&str>, env: &PlatformEnv) -> Option<String> {
    if let Some(path) = override_path.filter(|p| !p.is_empty()) {
        return Some(path.to_string());
    }
    if let Some(options) = read_options(env) {
        if let Some(path) = options.get("db-path").filter(|p| !p.is_empty()) {
            return Some(path.clone());
        }
    }
    if env.platform == "win32" {
        return Some(nt_join(
            &nt_join(&pioneer_root(env), "rekordbox"),
            "master.db",
        ));
    }
    let path = nt_join(&nt_join(&env.home, "Library"), "Pioneer");
    Some(nt_join(&nt_join(&path, "rekordbox"), "master.db"))
}

pub fn share_dir_of(db_path: &str) -> String {
    nt_join(&nt_dirname(db_path), "share")
}

fn is_drive_prefix(text: &str) -> bool {
    let mut chars = text.chars();
    matches!((chars.next(), chars.next()), (Some(a), Some(':')) if a.is_ascii_alphabetic())
}

/// ImagePath を share_dir 配下の絶対パスに解決する。範囲外・不在は None。
pub fn resolve_artwork_path(share_dir: &str, image_path: &str) -> Option<String> {
    if image_path.is_empty() || image_path.contains('\0') {
        return None;
    }
    let rel = image_path.trim_start_matches(['/', SEP]);
    // ドライブ指定（C:foo など）は拒否
    if rel.is_empty() || is_drive_prefix(rel) {
        return None;
    }
    let root = nt_abspath(share_dir);
    let full = nt_abspath(&nt_join(&root, rel));
    let back = nt_relpath(&full, &root)?;
    if back == "." || back.starts_with("..") || nt_isabs(&back) {
        return None;
    }
    if Path::new(&full).exists() {
        Some(full)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    // 期待値は Python の ntpath（3.12）の出力
    // (a, b, join)
    const JOIN_CASES: &[(&str, &str, &str)] = &[
        (r"C:\a", r"b", r"C:\a\b"),
        (r"C:\a\", r"b", r"C:\a\b"),
        (r"C:\a", r"\b", r"C:\b"),
        (r"C:\a", r"D:\b", r"D:\b"),
        (r"C:\a", r"d:b", r"d:b"),
        (r"C:", r"b", r"C:b"),
        (r"", r"b", r"b"),
        (r"a", r"b", r"a\b"),
        (r"a/", r"b", r"a/b"),
        (r"\\srv\sh\x", r"y", r"\\srv\sh\x\y"),
        (r"C:\a", r"c:b", r"c:\a\b"),
        (r"a", r"C:b", r"C:b"),
        (r"C:\a", r"//srv/sh/q", r"//srv/sh/q"),
        (r"C:\a", r"", r"C:\a\"),
        (r"C:\a", r"C:\b", r"C:\b"),
        (r"C:\a", r"c:\b", r"c:\b"),
        (r"C:\a", r"x/y", r"C:\a\x/y"),
        (r"\\srv\sh", r"z", r"\\srv\sh\z"),
        (r"C:\a", r"..\b", r"C:\a\..\b"),
    ];
    const DIRNAME_CASES: &[(&str, &str)] = &[
        (r"C:\a\b.db", r"C:\a"),
        (r"master.db", r""),
        (r"C:\", r"C:\"),
        (r"C:\a\", r"C:\a"),
        (r"a/b", r"a"),
        (r"\\srv\sh\f", r"\\srv\sh\"),
        (r"C:f", r"C:"),
        (r"C:/a/b/c.db", r"C:/a/b"),
        (r"\x", r"\"),
        (r"\\srv\sh", r"\\srv\sh"),
    ];
    // (path, start, relpath。別のドライブは None)
    const RELPATH_CASES: &[(&str, &str, Option<&str>)] = &[
        (r"C:\r\share\a\b.jpg", r"C:\r\share", Some(r"a\b.jpg")),
        (r"C:\r\share\..\x", r"C:\r\share", Some(r"..\x")),
        (r"C:\r\share", r"C:\r\share", Some(r".")),
        (r"C:\r\share\..foo", r"C:\r\share", Some(r"..foo")),
        (r"D:\x", r"C:\r\share", None),
        (r"C:\R\SHARE\a", r"C:\r\share", Some(r"a")),
        (r"C:\r\share\a\..\..\q", r"C:\r\share", Some(r"..\q")),
        (r"C:\r\sharex\a", r"C:\r\share", Some(r"..\sharex\a")),
    ];

    fn env(app_data: &str) -> PlatformEnv {
        PlatformEnv {
            platform: "win32".to_string(),
            home: r"C:\Users\dummy".to_string(),
            app_data: app_data.to_string(),
        }
    }

    #[test]
    fn nt_join_matches_python() {
        for (a, b, expected) in JOIN_CASES {
            assert_eq!(nt_join(a, b), *expected, "join({a:?}, {b:?})");
        }
    }

    #[test]
    fn nt_dirname_matches_python() {
        for (path, expected) in DIRNAME_CASES {
            assert_eq!(nt_dirname(path), *expected, "dirname({path:?})");
        }
    }

    #[test]
    fn nt_relpath_matches_python() {
        for (path, start, expected) in RELPATH_CASES {
            assert_eq!(
                nt_relpath(path, start).as_deref(),
                *expected,
                "relpath({path:?}, {start:?})"
            );
        }
    }

    #[test]
    fn pioneer_paths() {
        let e = env(r"C:\Users\dummy\AppData\Roaming");
        assert_eq!(pioneer_root(&e), r"C:\Users\dummy\AppData\Roaming\Pioneer");
        assert_eq!(
            options_file_path(&e),
            r"C:\Users\dummy\AppData\Roaming\Pioneer\rekordboxAgent\storage\options.json"
        );
        assert_eq!(
            rekordbox_settings_path(&e),
            r"C:\Users\dummy\AppData\Roaming\Pioneer\rekordbox6\rekordbox3.settings"
        );
        // app_data がなければホームから求める
        assert_eq!(
            pioneer_root(&env("")),
            r"C:\Users\dummy\AppData\Roaming\Pioneer"
        );
        // Windows 以外は macOS 相当（区切りは Windows 上の Python 版と同じ）
        let mac = PlatformEnv {
            platform: "darwin".to_string(),
            home: "/Users/dummy".to_string(),
            app_data: String::new(),
        };
        assert_eq!(
            pioneer_root(&mac),
            r"/Users/dummy\Library\Application Support\Pioneer"
        );
    }

    #[test]
    fn current_env_uses_app_data_dir() {
        let e = current_env();
        assert_eq!(e.platform, "win32");
        assert_eq!(e.app_data, path_to_string(&runtime::app_data_dir()));
        assert!(!e.home.is_empty());
    }

    #[test]
    fn playback_time_parsing() {
        assert_eq!(
            parse_playback_time(r#"<VALUE name="playedTime" val="15"/>"#),
            Some(15)
        );
        assert_eq!(
            parse_playback_time("x<VALUE \t name=\"playedTime\"\n val=\"1234\" />y"),
            Some(1234)
        );
        assert_eq!(
            parse_playback_time(r#"<VALUE name="playedTime" val="12345"/>"#),
            None
        );
        assert_eq!(
            parse_playback_time(r#"<VALUE name="playedTime" val=""/>"#),
            None
        );
        assert_eq!(
            parse_playback_time(r#"<VALUE name="other" val="15"/>"#),
            None
        );
        assert_eq!(
            parse_playback_time(r#"<VALUE name="playedTime" val="-1"/>"#),
            None
        );
        assert_eq!(
            parse_playback_time(r#"<VALUE name="playedTime" val="0"/>"#),
            Some(0)
        );
        // 最初に見つかったものを使う
        assert_eq!(
            parse_playback_time(
                r#"<VALUE name="playedTime" val="7"/><VALUE name="playedTime" val="9"/>"#
            ),
            Some(7)
        );
        // 全角の数字は受け付けない
        assert_eq!(
            parse_playback_time("<VALUE name=\"playedTime\" val=\"\u{FF11}\"/>"),
            None
        );
    }

    #[test]
    fn read_playback_time_handles_bad_bytes_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rekordbox3.settings");
        let mut bytes = vec![0xFF, 0xFE, b'<'];
        bytes.extend_from_slice(br#"VALUE name="playedTime" val="30"/>"#);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(read_playback_time(path.to_str().unwrap()), Some(30));
        assert_eq!(
            read_playback_time(dir.path().join("none").to_str().unwrap()),
            None
        );
        // BOM つきでも、この関数は正規表現で探すだけなので読める
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(br#"<VALUE name="playedTime" val="5"/>"#);
        fs::write(&path, &bom).unwrap();
        assert_eq!(read_playback_time(path.to_str().unwrap()), Some(5));
    }

    /// 一時フォルダの中に options.json を置いた環境を作る。
    fn env_with_options(dir: &Path, content: Option<&[u8]>) -> PlatformEnv {
        let e = env(dir.to_str().unwrap());
        if let Some(content) = content {
            let path = PathBuf::from(options_file_path(&e));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        e
    }

    #[test]
    fn read_options_pairs() {
        let dir = tempfile::tempdir().unwrap();
        let json = r#"{"options":[["a","1"],["b","2"],["a","3"],["c",5],[1,"x"],["d"],"e",["f","6","extra"]]}"#;
        let e = env_with_options(dir.path(), Some(json.as_bytes()));
        let options = read_options(&e).unwrap();
        // 後ろの同じキーが勝ち、文字列でない組は無視する
        assert_eq!(options.len(), 3);
        assert_eq!(options["a"], "3");
        assert_eq!(options["b"], "2");
        assert_eq!(options["f"], "6");
    }

    #[test]
    fn read_options_failures() {
        let bom_json = [&[0xEF, 0xBB, 0xBF][..], br#"{"options":[]}"#].concat();
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"not json".to_vec(),
            b"[]".to_vec(),
            br#"{"options":"x"}"#.to_vec(),
            br#"{"other":[]}"#.to_vec(),
            br#"{"options":[],"x":NaN}"#.to_vec(),
            br#"{"options":[["a",Infinity]]}"#.to_vec(),
            bom_json,
        ];
        for content in cases {
            let dir = tempfile::tempdir().unwrap();
            let e = env_with_options(dir.path(), Some(&content));
            assert_eq!(
                read_options(&e),
                None,
                "{:?}",
                String::from_utf8_lossy(&content)
            );
        }
        // ファイルがない
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_options(&env_with_options(dir.path(), None)), None);
        // 空の options は空の表
        let dir = tempfile::tempdir().unwrap();
        let e = env_with_options(dir.path(), Some(br#"{"options":[]}"#));
        assert_eq!(read_options(&e), Some(HashMap::new()));
    }

    #[test]
    fn read_options_replaces_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let mut content = br#"{"options":[["k","v"#.to_vec();
        content.push(0xFF);
        content.extend_from_slice(br#""]]}"#);
        let e = env_with_options(dir.path(), Some(&content));
        assert_eq!(read_options(&e).unwrap()["k"], "v\u{FFFD}");
    }

    #[test]
    fn db_path_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let e = env_with_options(dir.path(), None);
        let default = nt_join(&nt_join(&pioneer_root(&e), "rekordbox"), "master.db");
        assert_eq!(resolve_db_path(None, &e), Some(default.clone()));
        assert_eq!(resolve_db_path(Some(""), &e), Some(default.clone()));
        assert_eq!(
            resolve_db_path(Some(r"D:\x\master.db"), &e),
            Some(r"D:\x\master.db".to_string())
        );

        let e = env_with_options(dir.path(), Some(br#"{"options":[["db-path",""]]}"#));
        assert_eq!(resolve_db_path(None, &e), Some(default));
        let e = env_with_options(dir.path(), Some(br#"{"options":[["db-path",{}]]}"#));
        assert!(resolve_db_path(None, &e).is_some());
        let e = env_with_options(
            dir.path(),
            Some(br#"{"options":[["db-path","E:/rb/master.db"]]}"#),
        );
        assert_eq!(
            resolve_db_path(None, &e),
            Some("E:/rb/master.db".to_string())
        );
        // 明示の指定が優先
        assert_eq!(resolve_db_path(Some("X"), &e), Some("X".to_string()));
        // macOS 相当
        let mac = PlatformEnv {
            platform: "darwin".to_string(),
            home: "/Users/dummy".to_string(),
            app_data: String::new(),
        };
        assert_eq!(
            resolve_db_path(None, &mac),
            Some(r"/Users/dummy\Library\Pioneer\rekordbox\master.db".to_string())
        );
    }

    #[test]
    fn share_dir() {
        assert_eq!(
            share_dir_of(r"C:\a\rekordbox\master.db"),
            r"C:\a\rekordbox\share"
        );
        assert_eq!(share_dir_of("master.db"), "share");
        assert_eq!(share_dir_of(r"C:\master.db"), r"C:\share");
    }

    #[test]
    fn artwork_path_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let share = dir.path().join("share");
        fs::create_dir_all(share.join("a")).unwrap();
        fs::write(share.join("a").join("x.jpg"), b"x").unwrap();
        fs::write(dir.path().join("outside.jpg"), b"x").unwrap();
        fs::write(share.join("..hidden.jpg"), b"x").unwrap();
        let share_str = share.to_str().unwrap();
        let expected = nt_abspath(&nt_join(&nt_abspath(share_str), r"a\x.jpg"));

        // 先頭の区切りは取り除く。/ と \ のどちらでも同じ
        assert_eq!(
            resolve_artwork_path(share_str, "/a/x.jpg"),
            Some(expected.clone())
        );
        assert_eq!(
            resolve_artwork_path(share_str, r"\a\x.jpg"),
            Some(expected.clone())
        );
        assert_eq!(
            resolve_artwork_path(share_str, "a/x.jpg"),
            Some(expected.clone())
        );
        assert_eq!(
            resolve_artwork_path(share_str, "//a//x.jpg"),
            Some(expected.clone())
        );
        assert_eq!(
            resolve_artwork_path(share_str, "/a/../a/x.jpg"),
            Some(expected)
        );
        // 範囲外、不在、空、NUL、ドライブ指定、フォルダそのもの
        assert_eq!(resolve_artwork_path(share_str, "/../outside.jpg"), None);
        assert_eq!(
            resolve_artwork_path(share_str, "/a/../../outside.jpg"),
            None
        );
        assert_eq!(resolve_artwork_path(share_str, "/a/none.jpg"), None);
        assert_eq!(resolve_artwork_path(share_str, ""), None);
        assert_eq!(resolve_artwork_path(share_str, "///"), None);
        assert_eq!(resolve_artwork_path(share_str, "/a/x\0.jpg"), None);
        assert_eq!(resolve_artwork_path(share_str, "C:x.jpg"), None);
        assert_eq!(resolve_artwork_path(share_str, r"/c:\x.jpg"), None);
        assert_eq!(resolve_artwork_path(share_str, "/."), None);
        // Python 版と同じく、「..」で始まるだけのファイル名も拒否する
        assert_eq!(resolve_artwork_path(share_str, "/..hidden.jpg"), None);
    }
}
