//! AGENTS.md の「絶対に守ること」を、ソースの静的検査で確かめる。
//!
//! 検査するのは src-tauri/src と build.rs、tauri.conf.json、capabilities、ui、templates。
//! 各検査の本体は「テキストを受けて違反の一覧を返す関数」にしてあり、
//! 末尾の試験で、わざと違反を含む文字列を渡しても見つかることを確かめる。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::Value;

// ---------------------------------------------------------------- 読み込みの補助

struct Src {
    /// 基準のフォルダからの相対パス（/ 区切り）
    name: String,
    text: String,
}

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn root() -> PathBuf {
    manifest().join("..")
}

/// base の下を再帰して、accept が true のファイルを読む（UTF-8 でないものは飛ばす）。
fn collect(base: &Path, accept: &dyn Fn(&Path) -> bool, skip_dirs: &[&str]) -> Vec<Src> {
    fn walk(
        base: &Path,
        dir: &Path,
        accept: &dyn Fn(&Path) -> bool,
        skip_dirs: &[&str],
        out: &mut Vec<Src>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if !skip_dirs.contains(&name.as_str()) {
                    walk(base, &path, accept, skip_dirs, out);
                }
            } else if accept(&path) {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let name = path
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push(Src { name, text });
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(base, base, accept, skip_dirs, &mut out);
    out
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some(extension)
}

/// src/ 以下の .rs（名前は src からの相対）
fn rust_sources() -> Vec<Src> {
    let sources = collect(
        &manifest().join("src"),
        &|path| has_extension(path, "rs"),
        &[],
    );
    assert!(sources.len() > 10, "src の .rs が少なすぎます");
    assert!(sources.iter().any(|s| s.name == "rb/db.rs"));
    sources
}

fn read_text(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("{} を読めません: {err}", path.display()))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&read_text(path))
        .unwrap_or_else(|err| panic!("{} が JSON ではありません: {err}", path.display()))
}

/// 1 行ずつ見て、`#[cfg(test)]` の行より前だけを返す。
fn non_test(text: &str) -> &str {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if line.trim() == "#[cfg(test)]" {
            return &text[..offset];
        }
        offset += line.len();
    }
    text
}

/// テストのモジュールがファイルの末尾にあるか（`#[cfg(test)]` の後ろに、別の項目がない）。
fn test_module_position_violations(name: &str, text: &str) -> Vec<String> {
    let rest = &text[non_test(text).len()..];
    if rest.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let base_line = text[..text.len() - rest.len()].matches('\n').count();
    let mut seen_module = false;
    for (index, line) in rest.lines().enumerate() {
        let top_level = !line.is_empty() && !line.starts_with(char::is_whitespace);
        if !top_level {
            continue;
        }
        let allowed = match line.trim_end() {
            "#[cfg(test)]" => !seen_module,
            "mod tests {" | "pub(crate) mod tests {" => {
                seen_module = true;
                true
            }
            "}" => true,
            // テストの中の生文字列の終わり（"##; など）は、列 0 に来ることがある
            other => other.starts_with("//") || matches!(other, "\"#;" | "\"##;"),
        };
        if !allowed {
            found.push(format!(
                "{name}:{}: テストのモジュールの後ろに別の項目があります: {}",
                base_line + index + 1,
                line.trim()
            ));
        }
    }
    found
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count() + 1
}

fn snippet(text: &str) -> String {
    text.chars().take(80).collect::<String>().replace('\n', " ")
}

/// pattern に合う箇所を「名前:行: 該当部分」で返す。
fn find_all(name: &str, text: &str, pattern: &Regex) -> Vec<String> {
    pattern
        .find_iter(text)
        .map(|m| {
            format!(
                "{name}:{}: {}",
                line_of(text, m.start()),
                snippet(m.as_str())
            )
        })
        .collect()
}

fn assert_none(what: &str, violations: Vec<String>) {
    assert!(violations.is_empty(), "{what}:\n{}", violations.join("\n"));
}

// ---------------------------------------------------------------- 1. 書き込み系の SQL と PRAGMA

// 文として書かれた SQL だけを見る（文章中の単語や str::replace では反応しない）
const WRITE_SQL: &str = r"(?i)\b(INSERT\s+(OR\s+\w+\s+)?INTO|REPLACE\s+INTO|UPDATE\s+\w+\s+SET|DELETE\s+FROM|DROP\s+(TABLE|INDEX|VIEW|TRIGGER)|CREATE\s+(TEMP\s+|TEMPORARY\s+|UNIQUE\s+)?(TABLE|INDEX|VIEW|TRIGGER)|ALTER\s+TABLE|VACUUM)\b";
const WRITE_PRAGMA: &str = r"(?i)rekey|journal_mode|wal_checkpoint|wal_autocheckpoint";
/// 使ってよい PRAGMA（鍵、表の列の情報、この接続だけの読み取りのキャッシュの大きさ）
const ALLOWED_PRAGMAS: &[&str] = &["cache_size", "key", "table_info"];

fn write_sql_violations(name: &str, text: &str) -> Vec<String> {
    let mut found = find_all(name, text, &Regex::new(WRITE_SQL).unwrap());
    found.extend(find_all(name, text, &Regex::new(WRITE_PRAGMA).unwrap()));
    found
}

fn pragma_violations(name: &str, text: &str) -> Vec<String> {
    let pragma = Regex::new(r"(?i)\bPRAGMA\s+([A-Za-z_]+)").unwrap();
    pragma
        .captures_iter(text)
        .filter(|c| !ALLOWED_PRAGMAS.contains(&c[1].to_lowercase().as_str()))
        .map(|c| {
            format!(
                "{name}:{}: 許可していない PRAGMA {}",
                line_of(text, c.get(0).unwrap().start()),
                &c[1]
            )
        })
        .collect()
}

#[test]
fn no_write_sql_or_pragma() {
    let mut found = Vec::new();
    for source in rust_sources() {
        let text = non_test(&source.text);
        found.extend(write_sql_violations(&source.name, text));
        found.extend(pragma_violations(&source.name, text));
    }
    assert_none("書き込み系の SQL か PRAGMA があります", found);
}

#[test]
fn test_modules_are_at_the_end_of_files() {
    let mut found = Vec::new();
    for source in rust_sources() {
        found.extend(test_module_position_violations(&source.name, &source.text));
    }
    assert_none("テストのモジュールがファイルの末尾にありません", found);
}

// ---------------------------------------------------------------- 2. DB を開く場所

/// DJ ソフトの読み取り専用 DB と、Mixliner 専用の固定名のキャッシュだけを許す。
fn open_violations(sources: &[Src]) -> Vec<String> {
    let open = Regex::new(r"Connection::open\w*").unwrap();
    sources
        .iter()
        .filter(|s| s.name != "rb/db.rs")
        .flat_map(|s| {
            if s.name == "cache_db.rs" {
                let other =
                    non_test(&s.text).replacen("Connection::open_with_flags(&path, flags)", "", 1);
                return find_all(&s.name, &other, &open);
            }
            find_all(&s.name, &s.text, &open)
        })
        .collect()
}

/// rb/db.rs が読み取り専用でしか開かないこと
fn db_flag_violations(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for required in [
        "Connection::open_with_flags(",
        "mode=ro",
        "immutable=1",
        "SQLITE_OPEN_READ_ONLY",
    ] {
        if !text.contains(required) {
            found.push(format!("rb/db.rs に {required} がありません"));
        }
    }
    for forbidden in [
        "mode=rw",
        "mode=rwc",
        "SQLITE_OPEN_READ_WRITE",
        "SQLITE_OPEN_CREATE",
    ] {
        if let Some(offset) = text.find(forbidden) {
            found.push(format!(
                "rb/db.rs:{}: {forbidden} があります",
                line_of(text, offset)
            ));
        }
    }
    found
}

#[test]
fn database_is_opened_only_in_db_rs_read_only() {
    let sources = rust_sources();
    assert_none(
        "履歴 DB を開くのは rb/db.rs だけです",
        open_violations(&sources),
    );
    let db = sources.iter().find(|s| s.name == "rb/db.rs").unwrap();
    assert_none(
        "rb/db.rs が読み取り専用になっていません",
        db_flag_violations(non_test(&db.text)),
    );
}

#[test]
fn only_the_private_cache_can_use_a_writable_connection() {
    let sources = rust_sources();
    for source in &sources {
        let code = non_test(&source.text);
        if source.name != "cache_db.rs" {
            for marker in ["SQLITE_OPEN_READ_WRITE", "SQLITE_OPEN_CREATE", "sql/cache/"] {
                assert!(!code.contains(marker), "{}: {marker}", source.name);
            }
            continue;
        }
        for marker in [
            "history_cache_dir(user_data)",
            "paths_overlap(",
            "folder.join(FILENAME)",
            "const FILENAME: &str = \"history.sqlite3\";",
            "Connection::open_with_flags(&path, flags)",
            "SQLITE_OPEN_NOFOLLOW",
            "application_id",
            "user_version",
        ] {
            assert!(code.contains(marker), "{marker}");
        }
        for marker in [
            "SQLITE_OPEN_URI",
            "master.db",
            "master.sqlite",
            "open_database(",
            "DbSource",
        ] {
            assert!(!code.contains(marker), "{marker}");
        }
    }
    for file in ["init.sql", "store.sql", "forget.sql"] {
        let sql = std::fs::read_to_string(manifest().join("sql/cache").join(file)).unwrap();
        assert!(sql.contains("cache_entry"));
        for word in [
            "ATTACH",
            "DETACH",
            "MASTER.DB",
            "MASTER.SQLITE",
            "LOAD_EXTENSION",
        ] {
            assert!(!sql.to_ascii_uppercase().contains(word), "{file}: {word}");
        }
    }
}

// ---------------------------------------------------------------- 3. 標準出力

fn print_violations(name: &str, text: &str) -> Vec<String> {
    let print = Regex::new(r"\b(println|eprintln|print|eprint|dbg)!").unwrap();
    find_all(name, text, &print)
}

#[test]
fn no_print_or_dbg_in_src() {
    let mut found = Vec::new();
    for source in rust_sources() {
        found.extend(print_violations(&source.name, &source.text));
    }
    assert_none("標準出力などへ出しています（テストの中も不可）", found);
}

// ---------------------------------------------------------------- 4. ログ

/// `logs::failure(` の第 2 引数の違反を返す。
/// 許すのは None、Some("固定の文字列")、Some(識別子 か 識別子.メソッド())。
fn failure_argument_violations(name: &str, text: &str) -> Vec<String> {
    let allowed = Regex::new(concat!(
        r#"^(None|Some\("[^"\\{}]*"\)"#,
        r"|Some\([A-Za-z_][A-Za-z0-9_]*(\.[A-Za-z_][A-Za-z0-9_]*)*(\(\))?\))$"
    ))
    .unwrap();
    let forbidden = ["format!", "to_string", "to_owned", "String::from", "{"];
    let mut found = Vec::new();
    let marker = "logs::failure(";
    let mut search_from = 0;
    while let Some(relative) = text[search_from..].find(marker) {
        let start = search_from + relative;
        let line = line_of(text, start);
        let body_start = start + marker.len();
        let (args, end) = split_call_arguments(text, body_start);
        search_from = end.max(body_start);
        if args.len() != 2 {
            found.push(format!("{name}:{line}: 引数が 2 つではありません"));
            continue;
        }
        let second = args[1].trim();
        if forbidden.iter().any(|word| second.contains(word)) || !allowed.is_match(second) {
            found.push(format!(
                "{name}:{line}: 第 2 引数が固定の名前ではありません: {}",
                snippet(second)
            ));
        }
    }
    found
}

/// 開き括弧の直後から、閉じ括弧までの引数を（文字列の中を無視して）分ける。
fn split_call_arguments(text: &str, body_start: usize) -> (Vec<&str>, usize) {
    let bytes = text.as_bytes();
    let mut depth = 1;
    let mut in_string = false;
    let mut args = Vec::new();
    let mut arg_start = body_start;
    let mut index = body_start;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            match byte {
                b'\\' => index += 1,
                b'"' => in_string = false,
                _ => {}
            }
        } else {
            match byte {
                b'"' => in_string = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        args.push(&text[arg_start..index]);
                        break;
                    }
                }
                b',' if depth == 1 => {
                    args.push(&text[arg_start..index]);
                    arg_start = index + 1;
                }
                _ => {}
            }
        }
        index += 1;
    }
    // 末尾のカンマのあとの空の引数は数えない
    if args.last().is_some_and(|last| last.trim().is_empty()) {
        args.pop();
    }
    (args, index)
}

#[test]
fn logs_failure_takes_only_fixed_error_kind() {
    let mut found = Vec::new();
    let mut calls = 0;
    for source in rust_sources() {
        calls += source.text.matches("logs::failure(").count();
        found.extend(failure_argument_violations(&source.name, &source.text));
    }
    assert!(calls > 5, "logs::failure の呼び出しが見つかりません");
    assert_none("ログに例外の本文を書く恐れがあります", found);
}

#[test]
fn log_file_is_opened_only_in_logs_rs() {
    let file_name = ["mixliner", ".log"].concat();
    let found: Vec<String> = rust_sources()
        .iter()
        .filter(|s| s.name != "logs.rs" && s.text.contains(&file_name))
        .map(|s| s.name.clone())
        .collect();
    assert_none("logs.rs 以外がログのファイルの名前を持っています", found);
}

// ---------------------------------------------------------------- 5. 鍵と取得元

/// 鍵らしい 64 桁の 16 進と、鍵の取得元のホスト名。
/// ホスト名は、この検査自身が引っかからないように分けて組み立てる。
fn key_like_violations(name: &str, text: &str) -> Vec<String> {
    let host = regex::escape(&["raw.github", "usercontent", ".com"].concat());
    let pattern = Regex::new(&format!(
        r"(?:^|[^0-9a-fA-F])[0-9a-fA-F]{{64}}(?:[^0-9a-fA-F]|$)|{host}"
    ))
    .unwrap();
    find_all(name, text, &pattern)
}

#[test]
fn no_key_like_literals_or_key_source_urls() {
    let mut all = Vec::new();
    for source in collect(&manifest().join("src"), &|_| true, &[]) {
        all.push(Src {
            name: format!("src-tauri/src/{}", source.name),
            text: source.text,
        });
    }
    for source in collect(&manifest().join("tests"), &|_| true, &["snapshots"]) {
        all.push(Src {
            name: format!("src-tauri/tests/{}", source.name),
            text: source.text,
        });
    }
    for source in collect(&root().join("ui"), &|_| true, &[]) {
        all.push(Src {
            name: format!("ui/{}", source.name),
            text: source.text,
        });
    }
    for source in collect(&root().join("templates"), &|_| true, &[]) {
        all.push(Src {
            name: format!("templates/{}", source.name),
            text: source.text,
        });
    }
    assert!(all.len() > 30, "検査対象が少なすぎます: {}", all.len());
    let mut found = Vec::new();
    for source in &all {
        found.extend(key_like_violations(&source.name, &source.text));
    }
    assert_none("鍵らしい値か取得元のホスト名があります", found);
}

// ---------------------------------------------------------------- 6. ネットワーク

fn network_violations(name: &str, whole: &str, outside_tests: &str) -> Vec<String> {
    let mut found = find_all(name, whole, &Regex::new(r"0\.0\.0\.0").unwrap());
    found.extend(find_all(
        name,
        outside_tests,
        &Regex::new(r"\bTcpListener\b|\bbind\(").unwrap(),
    ));
    let url = Regex::new(r#""http://([^"]*)"#).unwrap();
    for c in url.captures_iter(outside_tests) {
        let rest = &c[1];
        let allowed = ["tauri.localhost", "ipc.localhost"]
            .iter()
            .any(|host| rest == *host || rest.starts_with(&format!("{host}/")));
        if !allowed {
            found.push(format!(
                "{name}:{}: 許可していない http:// の文字列 {}",
                line_of(outside_tests, c.get(0).unwrap().start()),
                snippet(&c[0])
            ));
        }
    }
    found
}

#[test]
fn no_listening_sockets_or_unexpected_http_urls() {
    let mut found = Vec::new();
    for source in rust_sources() {
        found.extend(network_violations(
            &source.name,
            &source.text,
            non_test(&source.text),
        ));
    }
    assert_none("ネットワークの使い方が想定と違います", found);
}

// ---------------------------------------------------------------- 7. 画面が外部を読まない

fn remote_load_violations(name: &str, text: &str) -> Vec<String> {
    let remote = Regex::new(
        r#"(?i)(src|href)\s*=\s*["']https?:|@import\s+url\(\s*["']?https?:|\burl\(\s*["']?https?:"#,
    )
    .unwrap();
    find_all(name, text, &remote)
}

#[test]
fn ui_loads_nothing_from_outside() {
    let ui_accept = |path: &Path| {
        ["html", "css", "js"]
            .iter()
            .any(|extension| has_extension(path, extension))
    };
    let mut files = collect(&root().join("ui"), &ui_accept, &[]);
    files.extend(collect(
        &root().join("templates").join("setlist"),
        &|path| has_extension(path, "html"),
        &[],
    ));
    assert!(files.len() >= 6, "検査対象が少なすぎます: {}", files.len());
    let mut found = Vec::new();
    for source in &files {
        found.extend(remote_load_violations(&source.name, &source.text));
    }
    assert_none("画面が外部のものを読み込んでいます", found);
}

// ---------------------------------------------------------------- 8. WebView の固め方

fn webview_violations(host_rs: &str, conf: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for required in [
        ".incognito(true)",
        ".data_directory(",
        ".on_navigation(",
        ".on_new_window(",
        "NewWindowResponse::Deny",
        ".on_download(",
        "SetAreDefaultContextMenusEnabled(false)",
        "SetAreBrowserAcceleratorKeysEnabled(false)",
        // 無いと、初めて出すテンプレートのたびに画面全体が止まる（host.rs の BROWSER_ARGS）
        "--disable-gpu-rasterization",
    ] {
        if !host_rs.contains(required) {
            found.push(format!("host.rs に {required} がありません"));
        }
    }
    if let Some(offset) = host_rs.find("devtools(true)") {
        found.push(format!(
            "host.rs:{}: devtools(true) があります",
            line_of(host_rs, offset)
        ));
    }
    // 拡大を許すと、セトリ画像の撮影の幅がずれる
    if let Some(offset) = host_rs.find("zoom_hotkeys_enabled(true)") {
        found.push(format!(
            "host.rs:{}: zoom_hotkeys_enabled(true) があります",
            line_of(host_rs, offset)
        ));
    }
    match conf.pointer("/app/windows").and_then(Value::as_array) {
        Some(windows) if windows.is_empty() => {}
        _ => found.push("tauri.conf.json の app.windows が空の配列ではありません".into()),
    }
    match conf.pointer("/app/security/csp").and_then(Value::as_str) {
        None => found.push("tauri.conf.json に app.security.csp がありません".into()),
        Some(csp) => {
            if !csp.starts_with("default-src 'self'") {
                found.push("csp が default-src 'self' で始まっていません".into());
            }
            let script = csp
                .split(';')
                .map(str::trim)
                .find(|directive| directive.starts_with("script-src"));
            match script {
                None => found.push("csp に script-src がありません".into()),
                Some(directive) => {
                    for word in ["'unsafe-inline'", "'unsafe-eval'"] {
                        if directive.contains(word) {
                            found.push(format!("csp の script-src に {word} があります"));
                        }
                    }
                }
            }
        }
    }
    if conf.pointer("/bundle/active") != Some(&Value::Bool(false)) {
        found.push("tauri.conf.json の bundle.active が false ではありません".into());
    }
    found
}

#[test]
fn webview_is_locked_down() {
    let host_rs = read_text(&manifest().join("src").join("host.rs"));
    let conf = read_json(&manifest().join("tauri.conf.json"));
    assert_none(
        "WebView の固め方が足りません",
        webview_violations(&host_rs, &conf),
    );
}

// ---------------------------------------------------------------- 9. 画面から呼べる関数の一致

fn strings_in(text: &str) -> BTreeSet<String> {
    Regex::new(r#""([A-Za-z0-9_]+)""#)
        .unwrap()
        .captures_iter(text)
        .map(|c| c[1].to_string())
        .collect()
}

fn idents_in(text: &str) -> BTreeSet<String> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// build.rs の `commands(&[...])` の名前
fn build_commands(build_rs: &str) -> BTreeSet<String> {
    let block = Regex::new(r"(?s)commands\(&\[(.*?)\]\)").unwrap();
    let found = block
        .captures(build_rs)
        .expect("build.rs に commands(&[..])");
    strings_in(&found[1])
}

/// host.rs の `commands!(...)` の呼び出しの名前（マクロの定義は含まない）。
/// generate_handler! もこの一覧から作るので、名前の一覧はここ 1 か所だけ
fn macro_commands(host_rs: &str) -> BTreeSet<String> {
    let block = Regex::new(r"(?ms)^commands!\((.*?)\);").unwrap();
    let found = block.captures(host_rs).expect("host.rs に commands!(..)");
    idents_in(&found[1])
}

/// `allow-get-status` → `get_status`。形が違うものは Err（プラグインの権限など）
fn permission_names(capability: &Value) -> Result<Vec<String>, String> {
    let permissions = capability
        .get("permissions")
        .and_then(Value::as_array)
        .ok_or("permissions がありません")?;
    permissions
        .iter()
        .map(|item| {
            let text = item
                .as_str()
                .ok_or_else(|| format!("文字列ではない権限: {item}"))?;
            text.strip_prefix("allow-")
                .filter(|name| !text.contains(':') && !name.is_empty())
                .map(|name| name.replace('-', "_"))
                .ok_or_else(|| format!("自作の関数の権限ではありません: {text}"))
        })
        .collect()
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn difference(label: &str, expected: &BTreeSet<String>, actual: &BTreeSet<String>) -> Vec<String> {
    let missing: Vec<_> = expected.difference(actual).collect();
    let extra: Vec<_> = actual.difference(expected).collect();
    if missing.is_empty() && extra.is_empty() {
        return Vec::new();
    }
    vec![format!("{label}: 足りない {missing:?} / 余分 {extra:?}")]
}

fn capability_violations(
    label: &str,
    capability: &Value,
    window: &str,
    expected: &[&str],
) -> Vec<String> {
    let mut found = Vec::new();
    if capability.get("windows") != Some(&serde_json::json!([window])) {
        found.push(format!("{label}: windows が [\"{window}\"] ではありません"));
    }
    match permission_names(capability) {
        Err(err) => found.push(format!("{label}: {err}")),
        Ok(list) => {
            let set: BTreeSet<String> = list.iter().cloned().collect();
            if set.len() != list.len() {
                found.push(format!("{label}: 権限が重複しています"));
            }
            found.extend(difference(label, &names(expected), &set));
        }
    }
    found
}

#[test]
fn command_lists_agree() {
    let build_rs = read_text(&manifest().join("build.rs"));
    let host_rs = read_text(&manifest().join("src").join("host.rs"));
    let main_cap = read_json(&manifest().join("capabilities").join("main.json"));
    let preview_cap = read_json(&manifest().join("capabilities").join("preview.json"));
    let ranking_cap = read_json(&manifest().join("capabilities").join("ranking.json"));
    let templates_cap = read_json(&manifest().join("capabilities").join("templates.json"));

    let app: BTreeSet<String> = mixliner_lib::app::MAIN_COMMANDS
        .iter()
        .chain(mixliner_lib::app::PREVIEW_COMMANDS)
        .chain(mixliner_lib::app::RANKING_COMMANDS)
        .chain(mixliner_lib::app::TEMPLATES_COMMANDS)
        .map(|s| s.to_string())
        .collect();
    assert!(app.len() > 10);
    let mut caps = BTreeSet::new();
    for cap in [&main_cap, &preview_cap, &ranking_cap, &templates_cap] {
        caps.extend(permission_names(cap).unwrap_or_default());
    }

    let mut found = Vec::new();
    found.extend(difference(
        "build.rs と app/mod.rs",
        &app,
        &build_commands(&build_rs),
    ));
    found.extend(difference(
        "host.rs の commands! と app/mod.rs",
        &app,
        &macro_commands(&host_rs),
    ));
    found.extend(difference("capabilities と app/mod.rs", &app, &caps));
    found.extend(capability_violations(
        "capabilities/main.json",
        &main_cap,
        "main",
        mixliner_lib::app::MAIN_COMMANDS,
    ));
    found.extend(capability_violations(
        "capabilities/preview.json",
        &preview_cap,
        "preview",
        mixliner_lib::app::PREVIEW_COMMANDS,
    ));
    found.extend(capability_violations(
        "capabilities/ranking.json",
        &ranking_cap,
        "ranking",
        mixliner_lib::app::RANKING_COMMANDS,
    ));
    found.extend(capability_violations(
        "capabilities/templates.json",
        &templates_cap,
        "templates",
        mixliner_lib::app::TEMPLATES_COMMANDS,
    ));
    // tauri.conf.json が並べた capabilities だけが効く。ファイルを足しても、ここに無ければ呼べない
    let conf = read_json(&manifest().join("tauri.conf.json"));
    let enabled: BTreeSet<String> = conf["app"]["security"]["capabilities"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let declared: BTreeSet<String> = [&main_cap, &preview_cap, &ranking_cap, &templates_cap]
        .iter()
        .filter_map(|cap| cap["identifier"].as_str().map(str::to_string))
        .collect();
    found.extend(difference(
        "tauri.conf.json の capabilities と capabilities/*.json",
        &declared,
        &enabled,
    ));
    assert_none("画面から呼べる関数の一覧が食い違っています", found);
}

// ---------------------------------------------------------------- 10. アイコン

/// ICO のヘッダから、画像の大きさ（px）の一覧を読む。
fn ico_sizes(data: &[u8]) -> Result<BTreeSet<u32>, String> {
    if data.len() < 6 {
        return Err("ICO が短すぎます".into());
    }
    let reserved = u16::from_le_bytes([data[0], data[1]]);
    let kind = u16::from_le_bytes([data[2], data[3]]);
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    if (reserved, kind) != (0, 1) {
        return Err(format!("ICO のヘッダが不正です: {reserved}, {kind}"));
    }
    if data.len() < 6 + 16 * count {
        return Err("ICO のディレクトリが途中で切れています".into());
    }
    Ok((0..count)
        .map(|i| match data[6 + 16 * i] {
            0 => 256,
            width => u32::from(width),
        })
        .collect())
}

#[test]
fn app_icon_has_all_sizes_and_is_configured() {
    let data = std::fs::read(root().join("resources").join("app.ico")).expect("app.ico");
    let sizes = ico_sizes(&data).unwrap();
    for size in [16, 20, 24, 32, 48, 256] {
        assert!(
            sizes.contains(&size),
            "app.ico に {size}px がありません: {sizes:?}"
        );
    }
    let conf = read_json(&manifest().join("tauri.conf.json"));
    assert_eq!(
        conf.pointer("/bundle/icon"),
        Some(&serde_json::json!(["../resources/app.ico"])),
        "bundle.icon が ../resources/app.ico を指していません"
    );
}

// ---------------------------------------------------------------- 11. 開発用の環境変数

/// 環境変数を読むファイルとして想定している集合。増えたら中身を確かめて、ここへ足す。
const ENV_READERS: &[&str] = &[
    "rb/key/options_json.rs",
    "rb/paths.rs",
    "runtime.rs",
    "source.rs",
    "update.rs",
];

fn env_readers(sources: &[Src]) -> BTreeSet<String> {
    let read = Regex::new(r"\benv::var(_os)?\(").unwrap();
    sources
        .iter()
        .filter(|s| read.is_match(non_test(&s.text)))
        .map(|s| s.name.clone())
        .collect()
}

/// MIXLINER_DEV_ を読むのが runtime.rs の dev_env だけで、release では None を返す形か。
fn dev_env_violations(sources: &[Src]) -> Vec<String> {
    let mut found = Vec::new();
    for source in sources {
        if source.name != "runtime.rs" && source.text.contains("MIXLINER_DEV_") {
            found.push(format!("{}: MIXLINER_DEV_ を持っています", source.name));
        }
    }
    let Some(runtime) = sources.iter().find(|s| s.name == "runtime.rs") else {
        return vec!["runtime.rs がありません".into()];
    };
    let text = non_test(&runtime.text);
    let reads = Regex::new(r"\benv::var\(").unwrap().find_iter(text).count();
    if reads != 1 {
        found.push(format!(
            "runtime.rs の env::var が {reads} 個あります（1 個だけのはず）"
        ));
    }
    let Some(start) = text.find("fn dev_env(") else {
        found.push("runtime.rs に fn dev_env がありません".into());
        return found;
    };
    let body = &text[start..];
    let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
    if !body.contains("std::env::var(") {
        found.push("dev_env が env::var を読んでいません".into());
    }
    let guard = Regex::new(r"(?s)if\s+is_release\(\)\s*\{\s*None\s*\}\s*else").unwrap();
    if !guard.is_match(body) {
        found.push("dev_env が release のとき None を返す形ではありません".into());
    }
    if !text.contains("!cfg!(debug_assertions)") {
        found.push("is_release が cfg!(debug_assertions) の否定ではありません".into());
    }
    // MIXLINER_DEV_ の名前は、コメント以外では dev_env(" の引数としてだけ現れる
    let dev_literal = Regex::new(r#"MIXLINER_DEV_[A-Z_]+"#).unwrap();
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for m in dev_literal.find_iter(line) {
            let before = &line[..m.start()];
            if !before.ends_with("dev_env(\"") {
                found.push(format!(
                    "runtime.rs:{}: {} が dev_env の外にあります",
                    index + 1,
                    m.as_str()
                ));
            }
        }
    }
    found
}

#[test]
fn dev_inputs_are_read_only_through_dev_env() {
    let sources = rust_sources();
    assert_none(
        "開発用の環境変数の扱いが想定と違います",
        dev_env_violations(&sources),
    );
    let expected: BTreeSet<String> = ENV_READERS.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        env_readers(&sources),
        expected,
        "環境変数を読むファイルが想定と違います（増えたら中身を確かめて ENV_READERS に足す）"
    );
}

/// ビルド時に環境変数を読む `option_env!` の（ファイル、名前）。lib.rs の版だけを許す。
fn build_env_reads(sources: &[Src]) -> BTreeSet<(String, String)> {
    let read = Regex::new(r#"option_env!\("([A-Z_]+)"\)"#).unwrap();
    let mut found = BTreeSet::new();
    for source in sources {
        for caps in read.captures_iter(non_test(&source.text)) {
            found.insert((source.name.clone(), caps[1].to_string()));
        }
    }
    found
}

#[test]
fn build_env_is_read_only_for_pack_version() {
    let expected = BTreeSet::from([("lib.rs".to_string(), "APP_PACK_VERSION".to_string())]);
    assert_eq!(
        build_env_reads(&rust_sources()),
        expected,
        "option_env! で読むのは lib.rs の APP_PACK_VERSION だけです"
    );
}

#[test]
fn build_env_check_detects_violations() {
    let found = build_env_reads(&[
        src("lib.rs", "match option_env!(\"APP_PACK_VERSION\") {}"),
        src("a.rs", "option_env!(\"OTHER_NAME\")"),
        src(
            "b.rs",
            "fn a() {}\n#[cfg(test)]\nmod tests { fn t() { option_env!(\"IN_TEST\"); } }\n",
        ),
    ]);
    assert_eq!(
        found,
        BTreeSet::from([
            ("lib.rs".to_string(), "APP_PACK_VERSION".to_string()),
            ("a.rs".to_string(), "OTHER_NAME".to_string()),
        ])
    );
}

// ---------------------------------------------------------------- 12. unsafe の場所

/// unsafe を含むファイルとして想定している集合（Windows の API を呼ぶ所だけ）。
const UNSAFE_FILES: &[&str] = &[
    "capture.rs",
    "clipboard.rs",
    "freeze.rs",
    "host.rs",
    "rb/kdf.rs",
    "secure_store.rs",
    "shell.rs",
    "window_state.rs",
];

#[test]
fn unsafe_is_limited_to_windows_api_files() {
    let word = Regex::new(r"\bunsafe\b").unwrap();
    let actual: BTreeSet<String> = rust_sources()
        .iter()
        .filter(|s| word.is_match(&s.text))
        .map(|s| s.name.clone())
        .collect();
    let expected: BTreeSet<String> = UNSAFE_FILES.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        actual, expected,
        "unsafe を含むファイルが想定と違います（増えたら Windows の API 呼び出しか確かめて UNSAFE_FILES に足す）"
    );
}

// ---------------------------------------------------------------- 13. ファイルに書く場所

/// ファイルを作る、書く、消す、名前を変える API を（テスト以外で）使うファイルとして想定している集合。
/// rekordbox のフォルダに書かないファイルだけを入れる。増えたら、書き先を確かめて足す。
const WRITE_FILES: &[&str] = &[
    "app/bundle.rs",
    "app/library.rs",
    "app/mod.rs",
    "app/ranking.rs",
    "app/template_manager.rs",
    "cache_db.rs",
    "host.rs",
    "json_file.rs",
    "logs.rs",
    "migrate.rs",
    "secure_store.rs",
    "settings.rs",
    "shell.rs",
    "window_state.rs",
];

fn write_files(sources: &[Src]) -> BTreeSet<String> {
    let write = Regex::new(
        r"\b(fs::write|File::create|File::options|OpenOptions|fs::copy|fs::rename|fs::create_dir|create_dir_all|fs::remove_dir|remove_dir_all|remove_file|write_file_atomic|rename_with_retry)\b",
    )
    .unwrap();
    sources
        .iter()
        .filter(|s| write.is_match(non_test(&s.text)))
        .map(|s| s.name.clone())
        .collect()
}

#[test]
fn files_are_written_only_by_expected_files() {
    let expected: BTreeSet<String> = WRITE_FILES.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        write_files(&rust_sources()),
        expected,
        "ファイルに書くファイルが想定と違います（増えたら、rekordbox のフォルダに書かないことを確かめて WRITE_FILES に足す）"
    );
}

// ---------------------------------------------------------------- 14. 制作者のリンク

#[test]
fn author_links_are_fixed_and_match_readme_and_about() {
    let readme = read_text(&root().join("README.md"));
    let about = read_text(&root().join("ui").join("index.html"));
    let mut kinds = BTreeSet::new();
    for (kind, url) in mixliner_lib::app::LINKS {
        assert!(url.starts_with("https://"), "{url} が https ではありません");
        assert!(
            readme.contains(&format!("({url})")),
            "README の「作った人」に {url} がありません"
        );
        kinds.insert(kind.to_string());
    }
    let button = Regex::new(r#"data-link="([a-z]+)""#).unwrap();
    let shown: BTreeSet<String> = button
        .captures_iter(&about)
        .map(|c| c[1].to_string())
        .collect();
    assert_eq!(shown, kinds, "About のリンクの種類が違います");
}

// ---------------------------------------------------------------- 15. 公開版のビルド

/// Cargo.toml の [name] の節の中身（次の節の見出しの手前まで。行の終わりは \n にそろえる）
fn toml_section(text: &str, name: &str) -> String {
    let head = format!("[{name}]");
    let mut inside = false;
    let mut out = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == head;
            continue;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[test]
fn release_profile_keeps_unwinding() {
    // panic = "abort" にすると、画面からの呼び出しの中の panic を catch_unwind で固定のエラーに変えられない
    let cargo = read_text(&manifest().join("Cargo.toml"));
    let section = toml_section(&cargo, "profile.release");
    assert!(!section.is_empty(), "[profile.release] がありません");
    let abort = Regex::new(r#"(?m)^\s*panic\s*=\s*"abort""#).unwrap();
    assert!(
        !abort.is_match(&section),
        "[profile.release] に panic = \"abort\" があります"
    );
}

#[test]
fn public_builds_do_not_use_dev_feed() {
    // 開発用の更新元（Dropbox）は、公開版（CI のリリースと npm run build）に入れない
    let cargo = read_text(&manifest().join("Cargo.toml"));
    let features = toml_section(&cargo, "features");
    let default = Regex::new(r"(?m)^\s*default\s*=.*dev-feed").unwrap();
    assert!(
        !default.is_match(&features),
        "既定の feature に dev-feed があります"
    );
    let workflows = root().join(".github").join("workflows");
    for entry in std::fs::read_dir(&workflows).unwrap() {
        let path = entry.unwrap().path();
        assert!(
            !read_text(&path).contains("dev-feed"),
            "{} が dev-feed を使っています",
            path.display()
        );
    }
    let package: serde_json::Value =
        serde_json::from_str(&read_text(&root().join("package.json"))).unwrap();
    for name in ["build", "release:local"] {
        let script = package["scripts"][name].as_str().unwrap_or("");
        assert!(
            !script.contains("dev-feed"),
            "npm run {name} が dev-feed を使っています"
        );
    }
}

#[test]
fn toml_section_reads_one_section() {
    let text = "[a]\nx = 1\n[profile.release]\nlto = true\npanic = \"unwind\"\n\n[b]\ny = 2\n";
    assert_eq!(
        toml_section(text, "profile.release"),
        "lto = true\npanic = \"unwind\"\n\n"
    );
    assert_eq!(toml_section(text, "b"), "y = 2\n");
    assert_eq!(toml_section(text, "none"), "");
}

// ---------------------------------------------------------------- 検査そのものの確認

fn src(name: &str, text: &str) -> Src {
    Src {
        name: name.to_string(),
        text: text.to_string(),
    }
}

#[test]
fn write_sql_pattern_detects_statements_but_not_prose() {
    for sql in [
        "INSERT INTO t VALUES (1)",
        "insert or replace into t values (1)",
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "DROP TABLE t",
        "CREATE TABLE t (a)",
        "ALTER TABLE t ADD b",
        "REPLACE INTO t VALUES (1)",
        "VACUUM",
    ] {
        assert!(!write_sql_violations("x.rs", sql).is_empty(), "{sql}");
    }
    for prose in [
        "text.replace('a', 'b')",
        "let s = a.replace(\"x\", \"y\");",
        "// 更新して削除する",
        "// update the cache",
    ] {
        assert!(write_sql_violations("x.rs", prose).is_empty(), "{prose}");
    }
    for name in [
        "rekey",
        "journal_mode",
        "wal_checkpoint",
        "wal_autocheckpoint",
    ] {
        assert!(!write_sql_violations("x.rs", &format!("PRAGMA {name}=1")).is_empty());
        assert!(!pragma_violations("x.rs", &format!("PRAGMA {name}=1")).is_empty());
    }
    assert!(pragma_violations("x.rs", "PRAGMA key='a'; PRAGMA table_info(t)").is_empty());
    assert!(pragma_violations("x.rs", "// PRAGMA は使わない").is_empty());
}

#[test]
fn test_module_position_check_detects_trailing_items() {
    let good = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n";
    assert!(test_module_position_violations("x.rs", good).is_empty());
    let bad = format!("{good}fn after() {{}}\n");
    assert_eq!(test_module_position_violations("x.rs", &bad).len(), 1);
    assert_eq!(non_test(good), "fn a() {}\n");
}

#[test]
fn open_checks_detect_violations() {
    let ok = [
        src("rb/db.rs", "Connection::open_with_flags(a, b)"),
        src("x.rs", "fn a() {}"),
    ];
    assert!(open_violations(&ok).is_empty());
    for call in [
        "Connection::open(p)",
        "Connection::open_in_memory()",
        "Connection::open_with_flags(a, b)",
    ] {
        let bad = [src("rb/db.rs", ""), src("other.rs", call)];
        assert_eq!(open_violations(&bad).len(), 1, "{call}");
    }
    let wrong_cache = [src(
        "cache_db.rs",
        "Connection::open_with_flags(from_user, flags)",
    )];
    assert_eq!(open_violations(&wrong_cache).len(), 1);
    let good_db = "Connection::open_with_flags(u, f) mode=ro immutable=1 SQLITE_OPEN_READ_ONLY";
    assert!(db_flag_violations(good_db).is_empty());
    for extra in [
        "mode=rw",
        "mode=rwc",
        "SQLITE_OPEN_READ_WRITE",
        "SQLITE_OPEN_CREATE",
    ] {
        assert_eq!(
            db_flag_violations(&format!("{good_db} {extra}")).len(),
            if extra == "mode=rwc" { 2 } else { 1 },
            "{extra}"
        );
    }
    assert!(!db_flag_violations("Connection::open_with_flags(u, f)").is_empty());
}

#[test]
fn print_check_detects_violations() {
    for call in [
        "println!(\"x\")",
        "eprintln!(\"x\")",
        "print!(\"x\")",
        "eprint!(\"x\")",
        "dbg!(x)",
    ] {
        assert_eq!(print_violations("x.rs", call).len(), 1, "{call}");
    }
    assert!(print_violations("x.rs", "writeln!(out, \"x\")").is_empty());
}

#[test]
fn failure_argument_check_detects_violations() {
    for good in [
        r#"logs::failure("a", None);"#,
        r#"logs::failure("a", Some("OSError"));"#,
        r#"logs::failure(&format!("a.{b}"), Some("OSError"));"#,
        "logs::failure(\"a\", Some(kind.as_str()));",
        "logs::failure(\n    &format!(\"a.{}\", code.unwrap_or(\"-\")),\n    Some(\"DbError\"),\n);",
    ] {
        assert!(failure_argument_violations("x.rs", good).is_empty(), "{good}");
    }
    for bad in [
        r#"logs::failure("a", Some(&err.to_string()));"#,
        r#"logs::failure("a", Some(format!("{e}")));"#,
        r#"logs::failure("a", Some(&format!("{:?}", e)));"#,
        r#"logs::failure("a", Some("x {}"));"#,
        r#"logs::failure("a");"#,
    ] {
        assert_eq!(failure_argument_violations("x.rs", bad).len(), 1, "{bad}");
    }
}

#[test]
fn key_like_check_detects_violations() {
    let key = "ab12".repeat(16);
    assert_eq!(key.len(), 64);
    assert_eq!(
        key_like_violations("x", &format!("let k = \"{key}\";")).len(),
        1
    );
    // 前後が 16 進なら（65 桁の一部）は対象にしない
    assert!(key_like_violations("x", &format!("\"a{key}\"")).is_empty());
    let host = ["raw.github", "usercontent", ".com"].concat();
    assert_eq!(
        key_like_violations("x", &format!("https://{host}/a")).len(),
        1
    );
    assert!(key_like_violations("x", "https://example.com/a").is_empty());
}

#[test]
fn network_check_detects_violations() {
    let check = |text: &str| network_violations("x.rs", text, non_test(text));
    assert!(check("let a = \"http://tauri.localhost\";").is_empty());
    assert!(check("// http://x.invalid は書かない\n").is_empty());
    assert_eq!(check("let a = \"http://example.invalid/\";").len(), 1);
    assert_eq!(check("let a = \"0.0.0.0:80\";").len(), 1);
    assert_eq!(check("let l = TcpListener::bind(a);").len(), 2);
    let in_tests = "fn a() {}\n#[cfg(test)]\nmod tests {\n    let l = TcpListener::bind(a);\n}\n";
    assert!(check(in_tests).is_empty());
}

#[test]
fn remote_load_check_detects_violations() {
    for bad in [
        r#"<script src="https://a.invalid/x.js">"#,
        r#"<link href='http://a.invalid/x.css'>"#,
        r#"@import url("https://a.invalid/x.css");"#,
        r#"background: url(https://a.invalid/x.png)"#,
    ] {
        assert_eq!(remote_load_violations("x", bad).len(), 1, "{bad}");
    }
    assert!(
        remote_load_violations("x", r#"<script src="app.js"></script> url(data:image/png)"#)
            .is_empty()
    );
}

#[test]
fn webview_check_detects_violations() {
    let host_rs = ".incognito(true) .data_directory(a) .on_navigation(a) .on_new_window(|_, _| NewWindowResponse::Deny) .on_download(a) SetAreDefaultContextMenusEnabled(false) SetAreBrowserAcceleratorKeysEnabled(false) --disable-gpu-rasterization";
    let conf = serde_json::json!({
        "app": {"windows": [], "security": {"csp": "default-src 'self'; script-src 'self'"}},
        "bundle": {"active": false}
    });
    assert!(webview_violations(host_rs, &conf).is_empty());
    assert_eq!(
        webview_violations(&format!("{host_rs} devtools(true)"), &conf).len(),
        1
    );
    assert_eq!(
        webview_violations(&host_rs.replace(".incognito(true)", ""), &conf).len(),
        1
    );
    assert_eq!(
        webview_violations(&format!("{host_rs} .zoom_hotkeys_enabled(true)"), &conf).len(),
        1
    );
    let mut unsafe_csp = conf.clone();
    unsafe_csp["app"]["security"]["csp"] =
        "default-src 'self'; script-src 'self' 'unsafe-inline'".into();
    assert_eq!(webview_violations(host_rs, &unsafe_csp).len(), 1);
    let mut windows = conf.clone();
    windows["app"]["windows"] = serde_json::json!([{"label": "main"}]);
    assert_eq!(webview_violations(host_rs, &windows).len(), 1);
}

#[test]
fn command_checks_detect_violations() {
    let build = r#"commands(&["get_status", "list_sessions"])"#;
    assert_eq!(
        build_commands(build),
        names(&["get_status", "list_sessions"])
    );
    let host_rs =
        "macro_rules! commands {\n}\n\ncommands!(\n    get_status,\n    list_sessions,\n);\n";
    assert_eq!(
        macro_commands(host_rs),
        names(&["get_status", "list_sessions"])
    );
    // 一覧の食い違い
    let extra = "commands!(\n    get_status,\n    list_sessions,\n    extra,\n);\n";
    assert!(difference("x", &build_commands(build), &macro_commands(extra))[0].contains("extra"));

    let cap = serde_json::json!({"windows": ["main"], "permissions": ["allow-get-status", "allow-list-sessions"]});
    assert!(capability_violations("c", &cap, "main", &["get_status", "list_sessions"]).is_empty());
    assert!(!capability_violations("c", &cap, "main", &["get_status"]).is_empty());
    assert!(
        !capability_violations("c", &cap, "preview", &["get_status", "list_sessions"]).is_empty()
    );
    for plugin in ["core:default", "dialog:default", "core:event:allow-listen"] {
        let bad =
            serde_json::json!({"windows": ["main"], "permissions": ["allow-get-status", plugin]});
        assert!(
            !capability_violations("c", &bad, "main", &["get_status"]).is_empty(),
            "{plugin}"
        );
    }
}

#[test]
fn ico_check_reads_sizes() {
    // 16px と 256px（幅 0）の 2 枚
    let mut data = vec![0, 0, 1, 0, 2, 0];
    data.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    data.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ico_sizes(&data).unwrap(), BTreeSet::from([16, 256]));
    assert!(ico_sizes(&[0, 0, 2, 0, 0, 0]).is_err());
}

#[test]
fn dev_env_check_detects_violations() {
    let runtime = "pub fn is_release() -> bool {\n    !cfg!(debug_assertions)\n}\n\n\
        fn dev_env(name: &str) -> Option<String> {\n    if is_release() {\n        None\n    } else {\n        std::env::var(name).ok()\n    }\n}\n\n\
        pub fn a() -> Option<String> {\n    dev_env(\"MIXLINER_DEV_A\")\n}\n";
    assert!(dev_env_violations(&[src("runtime.rs", runtime)]).is_empty());
    // 別のファイルが MIXLINER_DEV_ を持つ
    assert!(!dev_env_violations(&[
        src("runtime.rs", runtime),
        src("other.rs", "\"MIXLINER_DEV_X\"")
    ])
    .is_empty());
    // dev_env の外で直接読む
    let direct = format!("{runtime}pub fn b() {{ std::env::var(\"MIXLINER_DEV_B\"); }}\n");
    assert!(!dev_env_violations(&[src("runtime.rs", &direct)]).is_empty());
    // release でも読む
    let unguarded = runtime.replace(
        "if is_release() {\n        None\n    } else {",
        "if false {\n        None\n    } else {",
    );
    assert!(!dev_env_violations(&[src("runtime.rs", &unguarded)]).is_empty());
    // 想定外のファイルが環境変数を読む
    let readers = env_readers(&[
        src("a.rs", "std::env::var(\"X\")"),
        src("b.rs", "fn a() {}"),
    ]);
    assert_eq!(readers, names(&["a.rs"]));
}

#[test]
fn write_files_check_detects_files() {
    let found = write_files(&[
        src("a.rs", "fn a() { std::fs::write(p, d); }"),
        src("b.rs", "fn a() {}"),
        src(
            "c.rs",
            "fn a() {}\n#[cfg(test)]\nmod tests { fn t() { fs::remove_file(p); } }\n",
        ),
        src("d.rs", "let f = OpenOptions::new();"),
        src("e.rs", "std::fs::copy(from, to)?;"),
        src("f.rs", "json_file::write_file_atomic(path, text)"),
    ]);
    assert_eq!(found, names(&["a.rs", "d.rs", "e.rs", "f.rs"]));
}
