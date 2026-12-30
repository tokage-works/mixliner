//! 画面のファイル（ビルドなしの HTML、JS）の静的な確認。
//!
//! 含むもの：pywebview の名残がないこと、インラインの script とイベントハンドラーがないこと
//! （CSP の script-src 'self' と合わせるため）。
//! ウィンドウの地の色（shell.rs）が CSS の --bg と同じこと。

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Command;

use mixliner_lib::app::{MAIN_COMMANDS, PREVIEW_COMMANDS, RANKING_COMMANDS, TEMPLATES_COMMANDS};
use regex::Regex;

fn ui_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("ui")
}

fn read_ui(name: &str) -> String {
    let path = ui_dir().join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("{} を読めません: {err}", path.display()))
}

/// 画面で動く JS 全体（共通の common.js と、その画面の JS）。
/// call や $ は common.js にもあるので、呼ぶ名前と id はこの和で見る。
fn page_js(name: &str) -> String {
    format!("{}\n{}", read_ui("common.js"), read_ui(name))
}

/// HTML が読む script の src（出てくる順）。
fn script_srcs(html: &str) -> Vec<String> {
    let src = Regex::new(r#"(?i)<script\b[^>]*\bsrc=["']([^"']+)["']"#).unwrap();
    src.captures_iter(html).map(|c| c[1].to_string()).collect()
}

/// common.js が、その画面の JS より前に、1 回だけ読まれていること。違反を返す。
fn common_js_order_violations(html: &str, page: &str) -> Vec<String> {
    let srcs = script_srcs(html);
    let mut found = Vec::new();
    let common: Vec<usize> = (0..srcs.len())
        .filter(|&i| srcs[i] == "common.js")
        .collect();
    let own: Vec<usize> = (0..srcs.len()).filter(|&i| srcs[i] == page).collect();
    if common.len() != 1 {
        found.push(format!("common.js が {} 回読まれています", common.len()));
    }
    if own.len() != 1 {
        found.push(format!("{page} が {} 回読まれています", own.len()));
    }
    if let (Some(c), Some(p)) = (common.first(), own.first()) {
        if c > p {
            found.push(format!("common.js が {page} より後に読まれています"));
        }
    }
    found
}

/// `call("名前"` で呼ぶ関数の名前。
fn called_names(js: &str) -> BTreeSet<String> {
    let call = Regex::new(r#"\bcall\(\s*["']([a-z_]+)["']"#).unwrap();
    call.captures_iter(js).map(|c| c[1].to_string()).collect()
}

/// 三項演算子で選ぶ呼び出し（copy_export / save_export）の名前。
fn ternary_export_names(js: &str) -> BTreeSet<String> {
    let export = Regex::new(r#"["']((?:copy|save)_export)["']"#).unwrap();
    export.captures_iter(js).map(|c| c[1].to_string()).collect()
}

/// `$("id")` で参照する id。
fn used_ids(js: &str) -> BTreeSet<String> {
    let used = Regex::new(r#"\$\(\s*["']([a-z0-9-]+)["']\s*\)"#).unwrap();
    used.captures_iter(js).map(|c| c[1].to_string()).collect()
}

/// HTML で定義されている id。
fn defined_ids(html: &str) -> BTreeSet<String> {
    let defined = Regex::new(r#"\bid=["']([a-z0-9-]+)["']"#).unwrap();
    defined
        .captures_iter(html)
        .map(|c| c[1].to_string())
        .collect()
}

fn missing_ids(js: &str, html: &str) -> Vec<String> {
    let defined = defined_ids(html);
    used_ids(js)
        .into_iter()
        .filter(|id| !defined.contains(id))
        .collect()
}

fn outside_allowed(called: &BTreeSet<String>, allowed: &[&str]) -> Vec<String> {
    called
        .iter()
        .filter(|name| !allowed.contains(&name.as_str()))
        .cloned()
        .collect()
}

/// 構文検査と JS のテスト。node がなければ飛ばしたことを標準エラーに書く。
fn run_node(option: &str, path: PathBuf) {
    let output = match Command::new("node").arg(option).arg(&path).output() {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED: node がないので {} は確かめていません",
                path.display()
            );
            return;
        }
        Err(err) => panic!("node を起動できません: {err}"),
    };
    assert!(
        output.status.success(),
        "node {option} {}\n{}\n{}",
        path.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn node_check(file: &str) {
    run_node("--check", ui_dir().join(file));
}

/// ui 直下の、指定した拡張子のファイル（名前と本文）。
fn ui_files(extension: &str) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(ui_dir()).expect("ui を読めません") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some(extension) {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).expect("UTF-8 で読めません");
        files.push((name, text));
    }
    files.sort();
    files
}

/// src のない script 要素と、on*= のインラインのイベントハンドラーを探す。
fn inline_script_violations(name: &str, html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let script = Regex::new(r"(?is)<script\b([^>]*)>").unwrap();
    let src_attr = Regex::new(r"(?i)(^|[^a-z])src[[:space:]]*=").unwrap();
    for m in script.captures_iter(html) {
        if !src_attr.is_match(&m[1]) {
            let line = html[..m.get(0).unwrap().start()].matches('\n').count() + 1;
            found.push(format!("{name}:{line}: src のない script 要素"));
        }
    }
    let handler = Regex::new(r"(?i)\son[a-z]+\s*=").unwrap();
    for m in handler.find_iter(html) {
        let line = html[..m.start()].matches('\n').count() + 1;
        found.push(format!(
            "{name}:{line}: インラインのイベントハンドラー {:?}",
            m.as_str().trim()
        ));
    }
    found
}

#[test]
fn common_js_parses() {
    node_check("common.js");
}

#[test]
fn app_js_parses() {
    node_check("app.js");
}

#[test]
fn menubar_js_parses() {
    node_check("theme.js");
    node_check("menubar.js");
}

#[test]
fn timeline_js_parses() {
    node_check("timeline.js");
}

#[test]
fn timeline_layout_and_selection() {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/timeline.test.mjs");
    run_node("--test", script);
}

#[test]
fn preview_js_parses() {
    node_check("preview.js");
}

#[test]
fn posting_drafts_and_tags() {
    node_check("share.js");
    let called = called_names(&read_ui("share.js"));
    assert!(called.contains("open_share_composer"));
    assert!(called.contains("copy_share_text"));
    for allowed in [PREVIEW_COMMANDS, RANKING_COMMANDS] {
        assert!(outside_allowed(&called, allowed).is_empty());
    }
    for (page, script) in [
        ("preview.html", "preview.js"),
        ("ranking.html", "ranking.js"),
    ] {
        let scripts = script_srcs(&read_ui(page));
        let share = scripts.iter().position(|name| name == "share.js").unwrap();
        let own = scripts.iter().position(|name| name == script).unwrap();
        assert!(
            share < own,
            "{page} で share.js を {script} より前に読みます"
        );
    }
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/share.test.mjs");
    run_node("--test", script);
}

#[test]
fn ranking_js_parses() {
    node_check("calendar.js");
    node_check("rewind-art.js");
    node_check("ranking.js");
}

#[test]
fn rewind_preview() {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/rewind.test.mjs");
    run_node("--test", script);
}

#[test]
fn templates_js_parses() {
    node_check("templates.js");
}

#[test]
fn templates_js_calls_only_templates_commands() {
    let called = called_names(&page_js("templates.js"));
    // すべての関数が画面から使われている（使わなくなったものを残さない）
    let all: Vec<String> = TEMPLATES_COMMANDS.iter().map(|n| n.to_string()).collect();
    let mut used: Vec<String> = called.iter().cloned().collect();
    used.sort();
    let mut expected = all;
    expected.sort();
    assert_eq!(used, expected, "templates.js の呼ぶ関数が違います");
}

#[test]
fn templates_html_has_ids_used_by_templates_js() {
    let js = page_js("templates.js");
    assert_eq!(
        missing_ids(&js, &read_ui("templates.html")),
        Vec::<String>::new(),
        "templates.js が参照する id が templates.html にありません"
    );
}

#[test]
fn app_js_calls_only_main_commands() {
    let js = page_js("app.js");
    let mut called = called_names(&js);
    called.extend(ternary_export_names(&js));
    assert!(
        !called.is_empty(),
        "app.js に call(...) が 1 つもありません"
    );
    assert_eq!(
        outside_allowed(&called, MAIN_COMMANDS),
        Vec::<String>::new(),
        "app.js が MAIN_COMMANDS にない関数を呼んでいます"
    );
}

#[test]
fn preview_js_calls_only_preview_commands() {
    let called = called_names(&page_js("preview.js"));
    assert!(
        !called.is_empty(),
        "preview.js に call(...) が 1 つもありません"
    );
    assert_eq!(
        outside_allowed(&called, PREVIEW_COMMANDS),
        Vec::<String>::new(),
        "preview.js が PREVIEW_COMMANDS にない関数を呼んでいます"
    );
}

#[test]
fn ranking_js_calls_only_ranking_commands() {
    let called = called_names(&page_js("ranking.js"));
    assert!(
        !called.is_empty(),
        "ranking.js に call(...) が 1 つもありません"
    );
    assert_eq!(
        outside_allowed(&called, RANKING_COMMANDS),
        Vec::<String>::new(),
        "ranking.js が RANKING_COMMANDS にない関数を呼んでいます"
    );
}

#[test]
fn ranking_html_has_ids_used_by_ranking_js() {
    let js = page_js("ranking.js");
    assert!(
        !used_ids(&js).is_empty(),
        "ranking.js に $(\"id\") がありません"
    );
    assert_eq!(
        missing_ids(&js, &read_ui("ranking.html")),
        Vec::<String>::new(),
        "ranking.js が参照する id が ranking.html にありません"
    );
}

#[test]
fn index_html_has_ids_used_by_app_js() {
    let js = page_js("app.js");
    assert!(
        !used_ids(&js).is_empty(),
        "app.js に $(\"id\") がありません"
    );
    assert_eq!(
        missing_ids(&js, &read_ui("index.html")),
        Vec::<String>::new(),
        "app.js が参照する id が index.html にありません"
    );
}

#[test]
fn preview_html_has_ids_used_by_preview_js() {
    let js = page_js("preview.js");
    assert!(
        !used_ids(&js).is_empty(),
        "preview.js に $(\"id\") がありません"
    );
    assert_eq!(
        missing_ids(&js, &read_ui("preview.html")),
        Vec::<String>::new(),
        "preview.js が参照する id が preview.html にありません"
    );
}

#[test]
fn html_loads_common_js_before_page_js() {
    let mut found = Vec::new();
    for (html, page) in [
        ("index.html", "app.js"),
        ("preview.html", "preview.js"),
        ("ranking.html", "ranking.js"),
        ("templates.html", "templates.js"),
    ] {
        for violation in common_js_order_violations(&read_ui(html), page) {
            found.push(format!("ui/{html}: {violation}"));
        }
    }
    assert!(
        found.is_empty(),
        "共通の JS の読み込みが違います:\n{}",
        found.join("\n")
    );
}

#[test]
fn no_pywebview_leftovers() {
    let needle = ["py", "webview"].concat();
    let mut found = Vec::new();
    for extension in ["js", "html"] {
        for (name, text) in ui_files(extension) {
            for (index, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&needle) {
                    found.push(format!("ui/{name}:{}: {}", index + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "Python 版の名残があります:\n{}",
        found.join("\n")
    );
}

#[test]
fn html_has_no_inline_script_or_handlers() {
    let mut found = Vec::new();
    let files = ui_files("html");
    assert!(!files.is_empty());
    for (name, text) in &files {
        found.extend(inline_script_violations(&format!("ui/{name}"), text));
    }
    assert!(
        found.is_empty(),
        "CSP（script-src 'self'）で動かないインラインがあります:\n{}",
        found.join("\n")
    );
}

/// `--bg: #rrggbb` の色。
fn bg_token(css: &str) -> Option<(u8, u8, u8)> {
    let token =
        Regex::new(r"--bg:\s*#([0-9a-fA-F]{2})([0-9a-fA-F]{2})([0-9a-fA-F]{2})\s*;").unwrap();
    let c = token.captures(css)?;
    let part = |i: usize| u8::from_str_radix(&c[i], 16).unwrap();
    Some((part(1), part(2), part(3)))
}

#[test]
fn window_background_matches_css_bg() {
    // ウィンドウと WebView の地（shell.rs）は、読み込み後の CSS の地と同じ色にする
    let css = read_ui("styles.css");
    let dark_at = css
        .find(":root[data-theme=\"dark\"]")
        .expect("styles.css にダークの指定");
    assert_eq!(
        bg_token(&css[..dark_at]),
        Some(mixliner_lib::shell::BACKGROUND_LIGHT),
        "styles.css のライトの --bg と shell.rs の BACKGROUND_LIGHT が違います"
    );
    assert_eq!(
        bg_token(&css[dark_at..]),
        Some(mixliner_lib::shell::BACKGROUND_DARK),
        "styles.css のダークの --bg と shell.rs の BACKGROUND_DARK が違います"
    );
    // ほかの CSS（preview.css）は --bg を上書きしない（セトリ画像のウィンドウも同じ地の色を使う）
    for (name, text) in ui_files("css") {
        if name != "styles.css" {
            assert_eq!(bg_token(&text), None, "{name} が --bg を上書きしています");
        }
    }
}

#[test]
fn pages_take_brightness_from_data_theme() {
    // InPrivate の WebView2 は、設定で選んだテーマを prefers-color-scheme に反映しない
    for kind in ["css", "js"] {
        for (name, text) in ui_files(kind) {
            assert!(
                !text.contains("(prefers-color-scheme"),
                "{name} が prefers-color-scheme を見ています"
            );
        }
    }
    // 最初の描画より前に決まるよう、どの画面も theme.js を CSS より先に読む
    for (name, text) in ui_files("html") {
        let theme = text.find("<script src=\"theme.js\">");
        let css = text.find("<link rel=\"stylesheet\"");
        assert!(
            theme.is_some() && theme < css,
            "{name} が theme.js を CSS より先に読んでいません"
        );
    }
}

/// `user-select: text` を指定している規則のセレクター。
fn selectable_selectors(css: &str) -> Vec<String> {
    let rule = Regex::new(r"(?s)([^{}]+)\{[^{}]*\buser-select:\s*(?:text|all|auto)\b").unwrap();
    let comment = Regex::new(r"(?s)/\*.*?\*/").unwrap();
    rule.captures_iter(&comment.replace_all(css, ""))
        .flat_map(|c| {
            c[1].split(',')
                .map(|s| s.trim().to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn only_inputs_and_notices_are_selectable() {
    // 文字を選べるのは、入力欄、知らせ、版の行だけ。common.js の SELECTABLE も同じ並びにする
    let selectable: Vec<String> = ui_files("css")
        .iter()
        .flat_map(|(_, css)| selectable_selectors(css))
        .collect();
    assert_eq!(selectable, ["input", "textarea", ".toast", ".about-build"]);
    assert!(read_ui("common.js").contains(&format!("\"{}\"", selectable.join(", "))));
    // WebView2 は開いた <dialog> の文字を既定で選べるようにするので、body とは別に止める
    let css = read_ui("styles.css");
    let dialog = Regex::new(r"(?m)^dialog \{\s*user-select: none;").unwrap();
    assert!(
        dialog.is_match(&css),
        "styles.css に dialog の user-select: none がありません"
    );
}

#[test]
fn every_page_guards_browser_behavior() {
    for page in ["app.js", "preview.js", "ranking.js", "templates.js"] {
        assert!(
            read_ui(page).contains("  guardBrowserBehavior();"),
            "{page} が guardBrowserBehavior を呼んでいません"
        );
    }
}

// 以下は、検査そのものが違反を見つけられることの確認

#[test]
fn checks_detect_violations() {
    // 許可されていない関数の呼び出し
    let called = called_names("await call(\"evil_fn\"); call('get_status')");
    assert_eq!(outside_allowed(&called, MAIN_COMMANDS), vec!["evil_fn"]);
    // 三項演算子で選ぶ名前も拾う
    let ternary = ternary_export_names("call(a ? \"copy_export\" : \"save_export\")");
    assert_eq!(ternary.len(), 2);
    // html にない id
    assert_eq!(
        missing_ids("$(\"a\"); $('b')", "<div id=\"a\"></div>"),
        vec!["b"]
    );
    // 文字を選べる指定（コメントの中は見ない）
    assert_eq!(
        selectable_selectors("/* user-select: text */ a { x: y; }\n.b,\n.c { user-select: text; }"),
        [".b", ".c"]
    );
    // インラインの script とハンドラー
    assert_eq!(
        inline_script_violations("x.html", "<script>1</script>\n<a onclick=\"f()\">").len(),
        2
    );
    assert!(inline_script_violations("x.html", "<script src=\"a.js\"></script>").is_empty());
    // common.js の読み込みがない、後にある、2 回ある
    let ok = "<script src=\"common.js\"></script><script src=\"app.js\"></script>";
    assert!(common_js_order_violations(ok, "app.js").is_empty());
    assert_eq!(
        common_js_order_violations("<script src=\"app.js\"></script>", "app.js").len(),
        1
    );
    assert_eq!(
        common_js_order_violations(
            "<script src=\"app.js\"></script><script src=\"common.js\"></script>",
            "app.js"
        )
        .len(),
        1
    );
    assert_eq!(
        common_js_order_violations(
            &format!("{ok}<script src=\"common.js\"></script>"),
            "app.js"
        )
        .len(),
        1
    );
}
