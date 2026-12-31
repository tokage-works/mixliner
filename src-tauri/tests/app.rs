//! app.rs / source.rs の試験。架空の DB だけを使う。

mod common;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use chrono::Utc;
use common::{
    build_closed_fixture, build_fixture, file_names, make_fixture, random_key, run_sql,
    write_pioneer,
};
use mixliner_lib::app::{
    parse_elapsed, parse_local_input, parse_month, parse_session_key, parse_shift, sanitize,
    session_key, AppOptions, Application, Discard, Host, ShareLink, WindowKind, MAIN_COMMANDS,
    PREVIEW_COMMANDS, RANKING_COMMANDS, TEMPLATES_COMMANDS,
};
use mixliner_lib::capture::{CaptureError, Clip, Scale};
use mixliner_lib::jscompat::now_ms;
use mixliner_lib::ranking::season_year;
use mixliner_lib::rb::db::{open_database, DbError, DbErrorKind};
use mixliner_lib::rb::key::resolver::KeyResolver;
use mixliner_lib::rb::paths::PlatformEnv;
use mixliner_lib::rb::schema::{HistoryError, SchemaError};
use mixliner_lib::secure_store::KeyStore;
use mixliner_lib::settings::ThemeChoice;
use mixliner_lib::source::{DbSource, SourceError};
use serde_json::{json, Value};
use tempfile::TempDir;

// ---- 偽物 ----

const PNG_BYTES: &[u8] = &[0x89, b'P', b'N', b'G', 1, 2, 3, 4];

#[derive(Clone)]
struct SaveCall {
    window: WindowKind,
    directory: String,
    file_name: String,
    type_label: String,
    extension: String,
}

#[derive(Default)]
struct HostState {
    copied: Vec<String>,
    save_choice: Option<String>,
    save_calls: Vec<SaveCall>,
    /// ask_folder が返すフォルダ
    folder_choice: Option<String>,
    /// ask_folder に渡された最初のフォルダ
    folder_calls: Vec<String>,
    open_preview_fails: bool,
    preview_open: bool,
    preview_serials: Vec<u64>,
    /// セトリ編集・画像化の撮影と静止画
    captures: Vec<(Clip, Scale)>,
    freezes: Vec<bool>,
    /// Rewind の撮影と静止画
    ranking_captures: Vec<(Clip, Scale)>,
    ranking_freezes: Vec<bool>,
    /// capture に渡されたウィンドウの種類（呼ばれた順）
    capture_windows: Vec<WindowKind>,
    open_ranking_fails: bool,
    ranking_open: bool,
    shown_sessions: Vec<String>,
    show_session_fails: bool,
    shown_history: Option<String>,
    ranking_serials: Vec<u64>,
    open_templates_fails: bool,
    templates_open: bool,
    /// open_templates に渡された、開いた元のウィンドウ
    templates_from: Vec<WindowKind>,
    /// ask_open_file が返すファイル
    open_choice: Option<String>,
    fail_capture: bool,
    copied_images: Vec<Vec<u8>>,
    fail_copy_image: bool,
    composers: Vec<String>,
    opened_folders: Vec<String>,
    fail_open_folder: bool,
    revealed_files: Vec<String>,
    opened_urls: Vec<&'static str>,
    fail_open_url: bool,
    /// set_theme に渡されたテーマ（呼ばれた順）
    themes: Vec<ThemeChoice>,
    /// confirm_discard が返す答え（true = 消してよい）
    discard_choice: bool,
    discards: Vec<(WindowKind, Discard)>,
    quits: usize,
    /// find_update が返す新しい版
    update_version: Option<String>,
    fail_download: bool,
    fail_apply: bool,
    /// 呼ばれた更新の関数の名前
    update_calls: Vec<&'static str>,
}

type Hook = Arc<dyn Fn() + Send + Sync>;

/// ウィンドウと OS の偽物。呼ばれた内容を覚える。
#[derive(Default)]
struct FakeHost {
    state: Mutex<HostState>,
    /// どの関数でも、状態を触る前に呼ぶ（Application のロックが外れているかの確認に使う）
    hook: Mutex<Option<Hook>>,
}

impl FakeHost {
    fn new() -> Arc<FakeHost> {
        Arc::new(FakeHost::default())
    }

    fn with<R>(&self, f: impl FnOnce(&mut HostState) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }

    fn run_hook(&self) {
        let hook = self.hook.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    fn set_save_choice(&self, path: Option<&Path>) {
        self.with(|s| s.save_choice = path.map(|p| p.to_string_lossy().into_owned()));
    }

    fn copied(&self) -> Vec<String> {
        self.with(|s| s.copied.clone())
    }

    fn last_copied(&self) -> String {
        self.copied().last().cloned().expect("コピーされていない")
    }
}

impl Host for FakeHost {
    fn copy_text(&self, text: &str) -> std::io::Result<()> {
        self.run_hook();
        self.with(|s| s.copied.push(text.to_string()));
        Ok(())
    }

    fn ask_save_path(
        &self,
        window: WindowKind,
        directory: &str,
        file_name: &str,
        type_label: &str,
        extension: &str,
    ) -> Option<String> {
        self.run_hook();
        self.with(|s| {
            s.save_calls.push(SaveCall {
                window,
                directory: directory.to_string(),
                file_name: file_name.to_string(),
                type_label: type_label.to_string(),
                extension: extension.to_string(),
            });
            s.save_choice.clone()
        })
    }

    fn ask_open_file(
        &self,
        _window: WindowKind,
        _directory: &str,
        _title: &str,
        _type_label: &str,
        _extensions: &[&str],
    ) -> Option<String> {
        self.run_hook();
        self.with(|s| s.open_choice.clone())
    }

    fn open_templates(&self, from: WindowKind) -> bool {
        self.run_hook();
        self.with(|s| {
            s.templates_from.push(from);
            s.templates_open = !s.open_templates_fails;
            s.templates_open
        })
    }

    fn templates_is_open(&self) -> bool {
        self.with(|s| s.templates_open)
    }

    fn ask_folder(&self, _window: WindowKind, directory: &str, _title: &str) -> Option<String> {
        self.run_hook();
        self.with(|s| {
            s.folder_calls.push(directory.to_string());
            s.folder_choice.clone()
        })
    }

    fn open_preview(&self, serial: u64) -> bool {
        self.run_hook();
        self.with(|s| {
            s.preview_serials.push(serial);
            !s.open_preview_fails
        })
    }

    fn preview_is_open(&self) -> bool {
        self.with(|s| s.preview_open)
    }

    fn open_ranking(&self, serial: u64) -> bool {
        self.run_hook();
        self.with(|s| {
            s.ranking_serials.push(serial);
            !s.open_ranking_fails
        })
    }

    fn ranking_is_open(&self) -> bool {
        self.with(|s| s.ranking_open)
    }

    fn show_session(&self, key: &str, source: Option<&str>) -> bool {
        self.run_hook();
        self.with(|s| {
            s.shown_sessions.push(key.to_string());
            s.shown_history = source.map(str::to_owned);
            !s.show_session_fails
        })
    }

    fn capture(
        &self,
        window: WindowKind,
        clip: Clip,
        scale: Scale,
    ) -> Result<Vec<u8>, CaptureError> {
        self.run_hook();
        self.with(|s| {
            if s.fail_capture {
                return Err(CaptureError::Failed);
            }
            s.capture_windows.push(window);
            match window {
                WindowKind::Ranking => s.ranking_captures.push((clip, scale)),
                _ => s.captures.push((clip, scale)),
            }
            Ok(PNG_BYTES.to_vec())
        })
    }

    fn freeze(&self, window: WindowKind, frozen: bool) {
        self.run_hook();
        self.with(|s| match window {
            WindowKind::Ranking => s.ranking_freezes.push(frozen),
            _ => s.freezes.push(frozen),
        });
    }

    fn copy_image(&self, png: &[u8]) -> std::io::Result<()> {
        self.run_hook();
        self.with(|s| {
            if s.fail_copy_image {
                return Err(std::io::Error::other("no clipboard"));
            }
            s.copied_images.push(png.to_vec());
            Ok(())
        })
    }

    fn open_folder(&self, path: &str) -> std::io::Result<()> {
        self.run_hook();
        self.with(|s| {
            if s.fail_open_folder {
                return Err(std::io::Error::other("no explorer"));
            }
            s.opened_folders.push(path.to_string());
            Ok(())
        })
    }

    fn reveal_file(&self, path: &str) -> std::io::Result<()> {
        self.run_hook();
        self.with(|s| {
            if s.fail_open_folder {
                return Err(std::io::Error::other("no explorer"));
            }
            s.revealed_files.push(path.to_string());
            Ok(())
        })
    }

    fn open_url(&self, url: &'static str) -> std::io::Result<()> {
        self.run_hook();
        self.with(|s| {
            if s.fail_open_url {
                return Err(std::io::Error::other("no browser"));
            }
            s.opened_urls.push(url);
            Ok(())
        })
    }

    fn open_composer(&self, link: &ShareLink) -> std::io::Result<()> {
        self.run_hook();
        self.with(|s| {
            if s.fail_open_url {
                return Err(std::io::Error::other("no browser"));
            }
            s.composers.push(link.as_str().to_string());
            Ok(())
        })
    }

    fn set_theme(&self, theme: ThemeChoice) {
        self.run_hook();
        self.with(|s| s.themes.push(theme));
    }

    fn confirm_discard(&self, window: WindowKind, discard: Discard) -> bool {
        self.run_hook();
        self.with(|s| {
            s.discards.push((window, discard));
            s.discard_choice
        })
    }

    fn quit(&self) {
        self.run_hook();
        self.with(|s| s.quits += 1);
    }

    fn find_update(&self) -> Option<String> {
        self.run_hook();
        self.with(|s| {
            s.update_calls.push("find");
            s.update_version.clone()
        })
    }

    fn download_update(&self) -> bool {
        self.run_hook();
        self.with(|s| {
            s.update_calls.push("download");
            !s.fail_download
        })
    }

    fn apply_update(&self) -> bool {
        self.run_hook();
        self.with(|s| {
            s.update_calls.push("apply");
            !s.fail_apply
        })
    }
}

#[derive(Default)]
struct MemoryStore {
    value: Mutex<Option<String>>,
}

impl MemoryStore {
    fn value(&self) -> Option<String> {
        self.value.lock().unwrap().clone()
    }
}

impl KeyStore for MemoryStore {
    fn is_encryption_available(&self) -> bool {
        true
    }
    fn exists(&self) -> bool {
        self.value().is_some()
    }
    fn load(&self) -> Option<String> {
        self.value()
    }
    fn save(&self, value: &str) -> bool {
        *self.value.lock().unwrap() = Some(value.to_string());
        true
    }
    fn clear(&self) {
        *self.value.lock().unwrap() = None;
    }
}

fn fake_env(app_data: &Path) -> PlatformEnv {
    PlatformEnv {
        platform: "win32".to_string(),
        home: app_data
            .parent()
            .unwrap_or(app_data)
            .join("home")
            .to_string_lossy()
            .into_owned(),
        app_data: app_data.to_string_lossy().into_owned(),
    }
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn plain_app(ud: &Path, db: &Path, app_data: &Path, host: &Arc<FakeHost>) -> Arc<Application> {
    Arc::new(Application::new(AppOptions {
        user_data: ud.to_path_buf(),
        dev_db_path: Some(s(db)),
        dev_plain: true,
        traktor_root: None,
        virtualdj_home: None,
        serato_db_path: None,
        host: host.clone(),
        key_store: Some(Arc::new(MemoryStore::default())),
        env: Some(fake_env(app_data)),
        default_time_zone: "Asia/Tokyo".to_string(),
    }))
}

/// 平文の架空の DB、playedTime=15 の設定、userData
struct Env {
    _dir: TempDir,
    root: PathBuf,
    host: Arc<FakeHost>,
    app: Arc<Application>,
    db: PathBuf,
    ud: PathBuf,
    app_data: PathBuf,
}

impl Env {
    fn new() -> Env {
        let dir = TempDir::new().unwrap();
        let root = dir.path().to_path_buf();
        let fixture = make_fixture(&root, None);
        let host = FakeHost::new();
        let ud = root.join("ud");
        let app = plain_app(&ud, &fixture.db_path, &fixture.app_data, &host);
        Env {
            _dir: dir,
            root,
            host,
            app,
            db: fixture.db_path,
            ud,
            app_data: fixture.app_data,
        }
    }

    /// 同じ userData と DB で作り直したアプリ
    fn restart(&self) -> Arc<Application> {
        plain_app(&self.ud, &self.db, &self.app_data, &self.host)
    }
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} が文字列でない: {value}"))
}

fn first_session_tracks(app: &Application) -> Vec<Value> {
    let sessions = app.list_sessions();
    assert_eq!(sessions["ok"], true, "{sessions}");
    let named: Vec<&Value> = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|session| session["key"] != "orphan")
        .collect();
    let result = app.list_tracks(&json!({"kind": "session", "key": named.last().unwrap()["key"]}));
    assert_eq!(result["ok"], true, "{result}");
    result["tracks"].as_array().unwrap().clone()
}

fn ids_of(tracks: &[Value]) -> Vec<String> {
    tracks.iter().map(|t| str_of(t, "id").to_string()).collect()
}

fn ids_json(ids: &[String]) -> Value {
    json!(ids)
}

/// 引用符つきの CSV を行と列に分ける（試験用の最小限）
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            }
            (true, _) => field.push(c),
            (false, '"') => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut field)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (false, _) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn csv_records(text: &str) -> Vec<std::collections::HashMap<String, String>> {
    let rows = parse_csv(text);
    let header = rows[0].clone();
    rows[1..]
        .iter()
        .map(|row| header.iter().cloned().zip(row.iter().cloned()).collect())
        .collect()
}

fn master_db_files(dir: &Path) -> Vec<String> {
    file_names(dir)
        .into_iter()
        .filter(|name| name.starts_with("master.db"))
        .collect()
}

// ---- 公開する関数 ----

#[test]
fn dispatch_matches_command_lists() {
    let env = Env::new();
    assert_eq!(MAIN_COMMANDS.len(), 21);
    assert_eq!(PREVIEW_COMMANDS.len(), 15);
    assert_eq!(RANKING_COMMANDS.len(), 9);
    assert_eq!(TEMPLATES_COMMANDS.len(), 12);
    for name in MAIN_COMMANDS {
        assert!(
            env.app.dispatch(WindowKind::Main, name, &[]).is_some(),
            "{name}"
        );
        if !PREVIEW_COMMANDS.contains(name) {
            assert!(
                env.app.dispatch(WindowKind::Preview, name, &[]).is_none(),
                "{name}"
            );
        }
        assert!(
            env.app.dispatch(WindowKind::Ranking, name, &[]).is_none(),
            "{name}"
        );
    }
    for name in RANKING_COMMANDS {
        assert!(
            env.app.dispatch(WindowKind::Ranking, name, &[]).is_some(),
            "{name}"
        );
        assert!(
            env.app.dispatch(WindowKind::Main, name, &[]).is_none(),
            "{name}"
        );
        assert_eq!(
            env.app.dispatch(WindowKind::Preview, name, &[]).is_some(),
            matches!(*name, "open_share_composer" | "copy_share_text"),
            "{name}"
        );
    }
    for name in PREVIEW_COMMANDS {
        assert!(
            env.app.dispatch(WindowKind::Preview, name, &[]).is_some(),
            "{name}"
        );
        if !MAIN_COMMANDS.contains(name) {
            assert!(
                env.app.dispatch(WindowKind::Main, name, &[]).is_none(),
                "{name}"
            );
        }
    }
    for name in TEMPLATES_COMMANDS {
        assert!(
            env.app.dispatch(WindowKind::Templates, name, &[]).is_some(),
            "{name}"
        );
        for kind in [WindowKind::Main, WindowKind::Preview, WindowKind::Ranking] {
            // 見本を読む処理だけは、セトリ編集・画像化の「見本から選ぶ」でも使える。
            assert_eq!(
                env.app.dispatch(kind, name, &[]).is_some(),
                kind == WindowKind::Preview && *name == "show_template",
                "{name}"
            );
        }
    }
    for name in MAIN_COMMANDS
        .iter()
        .chain(PREVIEW_COMMANDS)
        .chain(RANKING_COMMANDS)
    {
        assert_eq!(
            env.app.dispatch(WindowKind::Templates, name, &[]).is_some(),
            *name == "show_template",
            "{name}"
        );
    }
    let shared: Vec<&&str> = MAIN_COMMANDS
        .iter()
        .filter(|name| PREVIEW_COMMANDS.contains(name))
        .collect();
    // 両方の窓で呼べる関数は無い（テンプレートのフォルダは管理の画面だけで開く）
    assert!(shared.is_empty(), "{shared:?}");
    for name in ["", "nope", "handlers", "_source", "GET_STATUS"] {
        assert!(env.app.dispatch(WindowKind::Main, name, &[]).is_none());
        assert!(env.app.dispatch(WindowKind::Preview, name, &[]).is_none());
    }
}

#[test]
fn dispatch_passes_arguments_and_treats_missing_ones_as_null() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let args = [json!("youtube"), json!(ids_of(&tracks[..2])), json!({})];
    let result = env
        .app
        .dispatch(WindowKind::Main, "copy_export", &args)
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    // options が省略されても動く（Python の既定値 None）
    let result = env
        .app
        .dispatch(WindowKind::Main, "copy_export", &args[..2])
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let result = env
        .app
        .dispatch(WindowKind::Main, "list_tracks", &[])
        .unwrap();
    assert_eq!(result["reason"], "bad_request");
}

#[test]
fn build_info_is_shortened_and_rejects_other_shapes() {
    let raw = r#"{"builtAt": 1764999000000, "commit": "8ea3333abcdef0123456789abcdef0123456789a",
        "commitAt": 1764990000000, "dirty": true, "sourceDir": "C:\\x"}"#;
    assert_eq!(
        mixliner_lib::app::build_info_json(raw),
        json!({"builtAt": 1764999000000_i64, "commit": "8ea3333", "commitAt": 1764990000000_i64, "dirty": true})
    );
    // 未コミットの変更の有無が無ければ false、コミット日時が無ければ null
    assert_eq!(
        mixliner_lib::app::build_info_json(r#"{"builtAt": 1, "commit": "abcdef0"}"#),
        json!({"builtAt": 1, "commit": "abcdef0", "commitAt": null, "dirty": false})
    );
    for raw in [
        "",
        "null",
        "[]",
        r#"{"builtAt": 1}"#,
        r#"{"builtAt": 1, "commit": "abc"}"#,
        r#"{"builtAt": 1, "commit": "<script>"}"#,
        r#"{"builtAt": "1", "commit": "abcdef0"}"#,
    ] {
        assert_eq!(
            mixliner_lib::app::build_info_json(raw),
            Value::Null,
            "{raw}"
        );
    }
}

#[test]
fn status_reports_played_time_from_rekordbox_settings() {
    let env = Env::new();
    let status = env.app.get_status();
    assert_eq!(
        status["playedTime"],
        json!({"seconds": 15, "source": "settings_file"})
    );
    assert_eq!(status["source"]["keySource"], "plain-dev");
    assert_eq!(status["timeZone"], "Asia/Tokyo");
    let keys: Vec<&String> = status.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "version",
            "build",
            "theme",
            "rewind",
            "source",
            "key",
            "playedTime",
            "timeZone",
            "settingsNotice",
            "update",
            "bundle",
            "histories",
            "history",
            "serato",
            "importing"
        ]
    );
    // テストのビルドには scripts/build-release.mjs がビルドの情報を渡さない
    assert_eq!(status["build"], Value::Null);
    assert_eq!(status["settingsNotice"], Value::Null);
    assert_eq!(status["update"], Value::Null);
    let keys: Vec<&String> = status["source"].as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "dbPath",
            "walPresent",
            "keySource",
            "keyResolving",
            "lastError",
            "lastReadAt"
        ]
    );
}

#[test]
fn sessions_and_tracks() {
    let env = Env::new();
    let sessions = env.app.list_sessions();
    let list = sessions["sessions"].as_array().unwrap();
    assert!(list.iter().any(|s| s["key"] == "orphan"));
    assert!(list.iter().all(|s| s["count"].as_i64().unwrap() > 0));
    let tracks = first_session_tracks(&env.app);
    assert!(!tracks.is_empty());
    for track in &tracks {
        let keys: Vec<&String> = track.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            [
                "id",
                "date",
                "clock",
                "startMs",
                "gapSec",
                "lengthSec",
                "title",
                "artist",
                "album",
                "genre",
                "bpm",
                "key",
                "spotify",
                "unknown"
            ]
        );
    }
    let starts: Vec<i64> = tracks
        .iter()
        .map(|t| t["startMs"].as_i64().unwrap())
        .collect();
    let mut sorted = starts.clone();
    sorted.sort_unstable();
    assert_eq!(starts, sorted);
    assert!(tracks[0]["gapSec"].is_null());
    assert_eq!(tracks[0]["lengthSec"], 415.0);
    assert!(tracks[1]["lengthSec"].is_null()); // Length が 0
}

#[test]
fn numbers_are_sanitized_like_the_bridge() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    // 整数値の秒は、小数点なしの整数で出る
    assert_eq!(tracks[1]["gapSec"], 300);
    assert_eq!(serde_json::to_string(&tracks[1]["gapSec"]).unwrap(), "300");
    let bpms: Vec<String> = tracks
        .iter()
        .map(|t| serde_json::to_string(&t["bpm"]).unwrap())
        .collect();
    assert!(bpms.contains(&"132".to_string()), "{bpms:?}");
    assert!(bpms.contains(&"124.5".to_string()), "{bpms:?}");
    for track in &tracks {
        for key in ["gapSec", "bpm"] {
            if let Some(number) = track[key].as_number() {
                assert!(!number.is_f64() || number.as_f64().unwrap().fract() != 0.0);
            }
        }
    }
}

#[test]
fn sanitize_matches_python() {
    let value = json!({
        "a": 300.0, "b": 128.0, "c": 174.5, "d": -0.0, "e": [1.0, 2.5, {"f": 3.0}],
        "g": f64::NAN, "h": f64::INFINITY, "i": 7, "j": "x", "k": null, "l": true,
    });
    let out = sanitize(value);
    assert_eq!(
        serde_json::to_string(&out).unwrap(),
        r#"{"a":300,"b":128,"c":174.5,"d":0,"e":[1,2.5,{"f":3}],"g":null,"h":null,"i":7,"j":"x","k":null,"l":true}"#
    );
}

#[test]
fn copy_youtube_uses_first_selected_as_zero() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let mut ids = ids_of(&tracks[1..4]);
    ids.reverse();
    let result = env
        .app
        .copy_export(&json!("youtube"), &ids_json(&ids), &json!({}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["count"], 3);
    assert_eq!(result, json!({"ok": true, "warnings": [], "count": 3}));
    let text = env.host.last_copied();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("0:00 "), "{lines:?}");
    assert_eq!(lines.len(), 3);
}

#[test]
fn copy_tracklist_is_tab_separated_in_played_order() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let mut ids = ids_of(&tracks[..3]);
    ids.reverse();
    // 0:00 の曲より前の曲も除かない
    let result = env.app.copy_export(
        &json!("tracklist"),
        &ids_json(&ids),
        &json!({"baseId": ids[0]}),
    );
    assert_eq!(result, json!({"ok": true, "warnings": [], "count": 3}));
    let text = env.host.last_copied();
    let rows: Vec<Vec<&str>> = text
        .split('\n')
        .map(|line| line.split('\t').collect())
        .collect();
    assert_eq!(rows.len(), 3, "{text:?}");
    for (row, track) in rows.iter().zip(&tracks) {
        assert_eq!(row.len(), 3, "{text:?}");
        assert_eq!(row[0], track["title"].as_str().unwrap());
        assert_eq!(row[1], track["artist"].as_str().unwrap_or_default());
    }
}

#[test]
fn copy_with_base_id() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let ids = ids_of(&tracks[..4]);
    let result = env
        .app
        .copy_export(&json!("csv"), &ids_json(&ids), &json!({"baseId": ids[2]}));
    assert_eq!(result["ok"], true, "{result}");
    let rows = csv_records(&env.host.last_copied());
    assert_eq!(rows[2]["offset_sec"].parse::<f64>().unwrap(), 0.0);
    assert!(rows[0]["offset_sec"].parse::<f64>().unwrap() < 0.0);
    let played: HashSet<&str> = rows.iter().map(|r| r["played_time_sec"].as_str()).collect();
    assert_eq!(played, HashSet::from(["15"]));
}

#[test]
fn export_rejects_unknown_ids_and_formats() {
    let env = Env::new();
    first_session_tracks(&env.app);
    let reason = |format: Value, ids: Value| {
        env.app.copy_export(&format, &ids, &json!({}))["reason"].clone()
    };
    assert_eq!(reason(json!("youtube"), json!(["nope"])), "stale");
    assert_eq!(reason(json!("bogus"), json!(["x"])), "bad_format");
    assert_eq!(reason(json!(1), json!(["x"])), "bad_format");
    // 保存でも同じ。鍵の形式の理由（bad_key_format）とは別
    assert_eq!(
        env.app
            .save_export(&json!("bogus"), &json!(["x"]), &json!({}))["reason"],
        "bad_format"
    );
    assert_eq!(reason(json!("youtube"), json!([])), "no_selection");
    assert_eq!(reason(json!("youtube"), json!([1])), "no_selection");
    assert_eq!(reason(json!("youtube"), json!("x")), "no_selection");
    assert!(env.host.copied().is_empty());
}

#[test]
fn save_html_writes_file_with_played_time() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let out = env.root.join("out");
    fs::create_dir(&out).unwrap();
    env.host.set_save_choice(Some(&out.join("setlist")));
    let ids = ids_json(&ids_of(&tracks));
    let result = env.app.save_export(&json!("html"), &ids, &json!({}));
    assert_eq!(result["ok"], true, "{result}");
    let saved = PathBuf::from(str_of(&result, "path"));
    assert_eq!(saved.extension().unwrap(), "html");
    let text = fs::read_to_string(&saved).unwrap();
    assert!(text.contains(r#"name="mixliner:played-time" content="15""#));
    let calls = env.host.with(|st| st.save_calls.clone());
    assert!(calls[0].file_name.ends_with(".html"));
    assert_eq!(calls[0].window, WindowKind::Main);
    assert_eq!(calls[0].type_label, "HTML");
    assert_eq!(calls[0].extension, "html");
    assert_eq!(calls[0].directory, "");
    // 前回のフォルダを覚える
    env.app.save_export(&json!("html"), &ids, &json!({}));
    let calls = env.host.with(|st| st.save_calls.clone());
    assert_eq!(calls[1].directory, s(&out));
}

#[test]
fn save_csv_has_bom_and_cancel_is_reported() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let target = env.root.join("a.csv");
    env.host.set_save_choice(Some(&target));
    let ids = json!([tracks[0]["id"]]);
    assert_eq!(
        env.app.save_export(&json!("csv"), &ids, &json!({}))["ok"],
        true
    );
    assert!(fs::read(&target).unwrap().starts_with(&[0xEF, 0xBB, 0xBF]));
    env.host.set_save_choice(None);
    assert_eq!(
        env.app.save_export(&json!("csv"), &ids, &json!({}))["reason"],
        "cancelled"
    );
}

#[test]
fn save_keeps_lf_and_adds_missing_extension_only() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let ids = json!([tracks[0]["id"]]);
    // 拡張子があればそのまま、なければ足す
    env.host.set_save_choice(Some(&env.root.join("named.dat")));
    let result = env.app.save_export(&json!("youtube"), &ids, &json!({}));
    assert_eq!(result["path"], s(&env.root.join("named.dat")));
    env.host.set_save_choice(Some(&env.root.join("noext")));
    let result = env.app.save_export(&json!("youtube"), &ids, &json!({}));
    assert_eq!(result["path"], s(&env.root.join("noext.txt")));
    // 先頭のピリオドだけの名前は拡張子ではない
    env.host.set_save_choice(Some(&env.root.join(".hidden")));
    let result = env.app.save_export(&json!("youtube"), &ids, &json!({}));
    assert_eq!(result["path"], s(&env.root.join(".hidden.txt")));
    // 改行は出力のまま（CRLF に変えない）
    env.host.set_save_choice(Some(&env.root.join("cue")));
    let result = env
        .app
        .save_export(&json!("mixcloud_cue"), &ids, &json!({}));
    let bytes = fs::read(str_of(&result, "path")).unwrap();
    assert!(!bytes.contains(&b'\r'));
    // 書けないときは write_failed
    env.host
        .set_save_choice(Some(&env.root.join("no-such-dir").join("x.txt")));
    let result = env.app.save_export(&json!("youtube"), &ids, &json!({}));
    assert_eq!(result, json!({"ok": false, "reason": "write_failed"}));
}

#[test]
fn settings_override_played_time_and_persist() {
    let env = Env::new();
    let result = env
        .app
        .set_settings(&json!({"playedTimeOverride": 30, "displayTimeZone": "UTC"}));
    assert_eq!(result["ok"], true);
    let keys: Vec<&String> = result.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "ok",
            "settings",
            "filePlayedTime",
            "templates",
            "rejectedTemplates",
            "dbPath"
        ]
    );
    assert_eq!(
        env.app.get_status()["playedTime"],
        json!({"seconds": 30, "source": "manual"})
    );
    let saved: Value =
        serde_json::from_str(&fs::read_to_string(env.ud.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["playedTimeOverride"], 30);
    assert_eq!(saved["displayTimeZone"], "UTC");
    // 不正な値は無視する
    env.app
        .set_settings(&json!({"playedTimeOverride": -1, "displayTimeZone": "Nowhere/Zone"}));
    let settings = env.app.get_settings();
    assert_eq!(settings["settings"]["playedTimeOverride"], 30);
    assert_eq!(settings["settings"]["displayTimeZone"], "UTC");
    assert!(settings["templates"]
        .as_array()
        .unwrap()
        .contains(&json!("default")));
    assert_eq!(settings["filePlayedTime"], 15);
    assert_eq!(env.app.set_settings(&json!("x"))["reason"], "bad_request");
    // 再起動しても残る
    let again = env.restart();
    assert_eq!(
        again.get_status()["playedTime"],
        json!({"seconds": 30, "source": "manual"})
    );
}

#[test]
fn key_sources_accept_only_https() {
    let env = Env::new();
    let result = env.app.set_settings(&json!({
        "keySources": ["  https://example.invalid/a  ", "http://example.invalid/b", "x", 1]
    }));
    assert_eq!(
        result["settings"]["keySources"],
        json!(["https://example.invalid/a"])
    );
    env.app.set_settings(&json!({"keySources": []}));
    assert_eq!(env.app.get_settings()["settings"]["keySources"], json!([]));
}

#[test]
fn db_path_override_recreates_the_source() {
    let env = Env::new();
    let before = env.app.get_settings();
    assert_eq!(before["dbPath"], s(&env.db));
    // dev_db_path があるときは、設定の dbPathOverride より優先する
    let result = env
        .app
        .set_settings(&json!({"dbPathOverride": "C:/somewhere/other.db"}));
    assert_eq!(
        result["settings"]["dbPathOverride"],
        "C:/somewhere/other.db"
    );
    assert_eq!(result["dbPath"], s(&env.db));
    assert_eq!(env.app.list_sessions()["ok"], true);
    // dev_db_path がなければ設定の値を使い、読めないので db_missing
    let app = Arc::new(Application::new(AppOptions {
        user_data: env.ud.clone(),
        dev_db_path: None,
        dev_plain: true,
        traktor_root: None,
        virtualdj_home: None,
        serato_db_path: None,
        host: env.host.clone(),
        key_store: Some(Arc::new(MemoryStore::default())),
        env: Some(fake_env(&env.app_data)),
        default_time_zone: "Asia/Tokyo".to_string(),
    }));
    assert_eq!(app.get_settings()["dbPath"], "C:/somewhere/other.db");
    assert_eq!(
        app.list_sessions(),
        json!({"ok": false, "reason": "db_missing"})
    );
    assert_eq!(app.get_status()["source"]["lastError"], "db_missing");
    // 戻すと、また読める
    let result = app.set_settings(&json!({"dbPathOverride": s(&env.db)}));
    assert_eq!(result["dbPath"], s(&env.db));
    assert_eq!(app.list_sessions()["ok"], true);
}

#[test]
fn range_query() {
    let env = Env::new();
    let result = env.app.list_tracks(
        &json!({"kind": "range", "from": "2026-10-31T00:00", "to": "2026-11-03T00:00"}),
    );
    assert_eq!(result["ok"], true, "{result}");
    assert!(!result["tracks"].as_array().unwrap().is_empty());
    let reason = |query: Value| env.app.list_tracks(&query)["reason"].clone();
    assert_eq!(
        reason(json!({"kind": "range", "from": "x", "to": "y"})),
        "bad_range"
    );
    assert_eq!(
        reason(json!({"kind": "range", "from": "2026-11-03T00:00", "to": "2026-11-01T00:00"})),
        "bad_range"
    );
    assert_eq!(
        reason(json!({"kind": "range", "from": "2026-11-01T00:00"})),
        "bad_range"
    );
    assert_eq!(reason(json!({"kind": "nope"})), "bad_request");
    assert_eq!(
        reason(json!({"kind": "session", "key": "bad"})),
        "bad_request"
    );
    assert_eq!(reason(json!("x")), "bad_request");
    assert_eq!(reason(json!({})), "bad_request");
}

#[test]
fn helpers() {
    assert_eq!(parse_session_key(&json!(session_key(None))), (true, None));
    assert_eq!(
        parse_session_key(&json!(session_key(Some("h1")))),
        (true, Some("h1".to_string()))
    );
    assert_eq!(parse_session_key(&json!("bad")), (false, None));
    assert_eq!(parse_session_key(&json!("h:")), (false, None));
    assert_eq!(parse_session_key(&json!(5)), (false, None));
    let utc = parse_local_input(&json!("2026-11-01T09:00"), "Asia/Tokyo").unwrap();
    assert_eq!(utc.to_rfc3339(), "2026-11-01T00:00:00+00:00");
}

#[test]
fn parse_local_input_matches_python_fromisoformat() {
    let utc = |text: &str, zone: &str| {
        parse_local_input(&json!(text), zone).map(|t| t.format("%Y-%m-%dT%H:%M:%S%.f").to_string())
    };
    // 期待値は Python 3.12 の datetime.fromisoformat と astimezone(UTC)
    assert_eq!(
        utc("2026-11-01", "Asia/Tokyo").unwrap(),
        "2026-10-31T15:00:00"
    );
    assert_eq!(
        utc("2026-11-01 09:00:30.5", "Asia/Tokyo").unwrap(),
        "2026-11-01T00:00:30.500"
    );
    assert_eq!(utc("20261101T0930", "UTC").unwrap(), "2026-11-01T09:30:00");
    assert_eq!(
        utc("2026-11-01T09:00Z", "Asia/Tokyo").unwrap(),
        "2026-11-01T09:00:00"
    );
    assert_eq!(
        utc("2026-11-01T09:00+09:00", "America/New_York").unwrap(),
        "2026-11-01T00:00:00"
    );
    assert_eq!(utc("2026-11-01T09", "UTC").unwrap(), "2026-11-01T09:00:00");
    for bad in [
        "2026-11-01T24:00",
        "2026-11-01T9:00",
        "  2026-11-01",
        "x",
        "",
        "2026-13-01",
    ] {
        assert_eq!(utc(bad, "UTC"), None, "{bad}");
    }
    assert!(parse_local_input(&json!(5), "UTC").is_none());
    assert!(parse_local_input(&Value::Null, "UTC").is_none());
    // 夏時間：時計が戻る時間は早い方、進んで存在しない時刻は進む前のずれで読む（zoneinfo と同じ）
    assert_eq!(
        utc("2026-11-01T01:30", "America/New_York").unwrap(),
        "2026-11-01T05:30:00"
    );
    assert_eq!(
        utc("2026-03-08T02:30", "America/New_York").unwrap(),
        "2026-03-08T07:30:00"
    );
}

// ---- rekordbox の起動と終了 ----

#[test]
fn reads_after_rekordbox_quit_without_creating_files() {
    let dir = TempDir::new().unwrap();
    let app_data = dir.path().join("appdata");
    write_pioneer(&app_data);
    let fixture = dir.path().join("fixture");
    let db = build_closed_fixture(&fixture, None);
    assert_eq!(master_db_files(&fixture), ["master.db"]);
    let top_level = file_names(&fixture);
    let host = FakeHost::new();
    let app = plain_app(&dir.path().join("ud"), &db, &app_data, &host);
    let before = app.list_sessions();
    assert_eq!(before["ok"], true, "{before}");
    let tracks = first_session_tracks(&app);
    assert!(!tracks.is_empty());
    assert_eq!(app.list_sessions(), before);
    assert_eq!(app.get_status()["source"]["walPresent"], false);
    // immutable=1 で開くので、-wal も -shm も作らない
    assert_eq!(master_db_files(&fixture), ["master.db"]);
    assert_eq!(file_names(&fixture), top_level);
}

#[test]
fn encrypted_db_after_quit_resolves_key_without_creating_files() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let fixture = dir.path().join("enc");
    let db = build_closed_fixture(&fixture, Some(&key));
    let store = Arc::new(MemoryStore::default());
    let source = DbSource::with_env(
        Some(s(&db)),
        false,
        store.clone(),
        Vec::new(),
        fake_env(&dir.path().join("appdata")),
    );
    source.submit_key(&key);
    let count = source.read(count_history).unwrap();
    assert!(count > 0);
    assert_eq!(master_db_files(&fixture), ["master.db"]);
    assert_eq!(store.value(), Some(key));
}

fn count_history(conn: &rusqlite::Connection) -> Result<i64, HistoryError> {
    Ok(conn.query_row("SELECT count(*) FROM djmdSongHistory", [], |row| row.get(0))?)
}

#[test]
fn rereads_when_rekordbox_starts_during_read() {
    let dir = TempDir::new().unwrap();
    let db = build_closed_fixture(&dir.path().join("fx"), None);
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    assert!(!wal.exists());
    let calls = AtomicUsize::new(0);
    let reader = |conn: &rusqlite::Connection| {
        calls.fetch_add(1, Ordering::SeqCst);
        if !wal.exists() {
            // 読んでいる間に rekordbox が起動して -wal ができた
            fs::write(&wal, b"").unwrap();
        }
        count_history(conn)
    };
    let source = DbSource::new(
        Some(s(&db)),
        true,
        Arc::new(MemoryStore::default()),
        Vec::new(),
    );
    assert!(source.read(reader).unwrap() > 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

// ---- DbSource ----

fn count_source_resolver(calls: Arc<AtomicUsize>) -> KeyResolver {
    KeyResolver::new(
        Box::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Vec::new()
        }),
        Box::new(|_| Vec::new()),
        Vec::new(),
        Box::new(now_ms),
        None,
    )
}

fn plain_parts_source(
    path: Option<String>,
    open: impl Fn(&str, Option<&str>) -> Result<rusqlite::Connection, DbError> + Send + Sync + 'static,
) -> DbSource {
    DbSource::with_parts(
        path,
        true,
        Arc::new(MemoryStore::default()),
        count_source_resolver(Arc::new(AtomicUsize::new(0))),
        Box::new(open),
    )
}

#[test]
fn source_reports_error_reasons() {
    let dir = TempDir::new().unwrap();
    let db = build_fixture(&dir.path().join("fx"), None);
    let nothing = |_: &rusqlite::Connection| -> Result<(), HistoryError> { Ok(()) };
    let read_err = |source: &DbSource| source.read(nothing).unwrap_err();

    let missing = plain_parts_source(Some(s(&dir.path().join("none.db"))), open_database);
    assert_eq!(
        read_err(&missing),
        SourceError {
            reason: "db_missing"
        }
    );
    assert_eq!(missing.status()["lastError"], "db_missing");
    let no_path = plain_parts_source(None, open_database);
    assert_eq!(
        read_err(&no_path),
        SourceError {
            reason: "db_missing"
        }
    );
    assert_eq!(no_path.status()["walPresent"], false);
    assert!(no_path.status()["dbPath"].is_null());

    let failing =
        |kind: DbErrorKind| plain_parts_source(Some(s(&db)), move |_, _| Err(DbError { kind }));
    assert_eq!(
        read_err(&failing(DbErrorKind::Busy)),
        SourceError { reason: "busy" }
    );
    assert_eq!(
        read_err(&failing(DbErrorKind::Other)),
        SourceError { reason: "io_error" }
    );
    assert_eq!(
        read_err(&failing(DbErrorKind::NotADb)),
        SourceError {
            reason: "key_error"
        }
    );

    let ok = plain_parts_source(Some(s(&db)), open_database);
    assert!(ok.status()["lastReadAt"].is_null());
    ok.read(count_history).unwrap();
    let status = ok.status();
    assert!(status["lastError"].is_null());
    assert!(status["lastReadAt"].as_i64().unwrap() > 0);
    assert_eq!(status["walPresent"], true);
    // スキーマの不備は schema_error。成功すれば lastError は消える
    let schema = |_: &rusqlite::Connection| -> Result<(), HistoryError> {
        Err(HistoryError::Schema(SchemaError {
            reason: "missing_table",
        }))
    };
    assert_eq!(
        ok.read(schema).unwrap_err(),
        SourceError {
            reason: "schema_error"
        }
    );
    assert_eq!(ok.status()["lastError"], "schema_error");
    ok.read(nothing).unwrap();
    assert!(ok.status()["lastError"].is_null());
}

#[test]
fn wrong_key_is_key_error_and_three_failures_restart_resolution() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let wrong = random_key();
    let db = build_fixture(&dir.path().join("enc"), Some(&key));
    let store = Arc::new(MemoryStore::default());
    store.save(&key);
    let option_calls = Arc::new(AtomicUsize::new(0));
    // 解決には正しい鍵を使えるが、読むときは違う鍵で開く（鍵が変わった状況）
    let source = DbSource::with_parts(
        Some(s(&db)),
        false,
        store.clone(),
        count_source_resolver(option_calls.clone()),
        Box::new(move |path, _key| open_database(path, Some(&wrong))),
    );
    for round in 0..3 {
        let err = source.read(count_history).unwrap_err();
        assert_eq!(err.reason, "key_error", "{round}");
        assert_eq!(source.status()["lastError"], "key_error");
        // 保存済みの鍵（cache）で解決できているので、options は取り直さない
        assert_eq!(option_calls.load(Ordering::SeqCst), 0, "{round}");
        let expected = if round < 2 {
            json!("cache")
        } else {
            Value::Null
        };
        assert_eq!(source.status()["keySource"], expected, "{round}");
    }
    // 3 回続いたので鍵を捨てた。次は取得からやり直す（保存済みの鍵も使わない）
    let err = source.read(count_history).unwrap_err();
    assert_eq!(err.reason, "key_unresolved");
    assert_eq!(option_calls.load(Ordering::SeqCst), 1);
    // 正しい鍵を入れても、読むときの鍵が違うので key_error のまま。鍵は戻り値に出ない
    source.submit_key(&key);
    assert_eq!(source.read(count_history).unwrap_err().reason, "key_error");
    assert!(!source.status().to_string().contains(&key));
}

#[test]
fn successful_read_resets_the_not_a_db_counter() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let db = build_fixture(&dir.path().join("enc"), Some(&key));
    let store = Arc::new(MemoryStore::default());
    store.save(&key);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    // 2 回失敗してから成功し、また 2 回失敗する（連続は 3 回に届かないので、鍵は捨てない）
    let plan = [true, true, false, true, true];
    let source = DbSource::with_parts(
        Some(s(&db)),
        false,
        store,
        count_source_resolver(Arc::new(AtomicUsize::new(0))),
        Box::new(move |path, key| {
            let index = counter.fetch_add(1, Ordering::SeqCst);
            if plan.get(index).copied().unwrap_or(false) {
                Err(DbError {
                    kind: DbErrorKind::NotADb,
                })
            } else {
                open_database(path, key)
            }
        }),
    );
    let reasons: Vec<&str> = (0..5)
        .map(|_| match source.read(count_history) {
            Ok(_) => "ok",
            Err(err) => err.reason,
        })
        .collect();
    assert_eq!(
        reasons,
        ["key_error", "key_error", "ok", "key_error", "key_error"]
    );
    // 数えなおしていなければ 4 回目で鍵を捨てて、keySource が null になる
    assert_eq!(source.status()["keySource"], "cache");
}

#[test]
fn encrypted_db_resolves_manual_key_and_never_returns_it() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let db = build_fixture(&dir.path().join("enc"), Some(&key));
    let store = Arc::new(MemoryStore::default());
    let source = DbSource::with_parts(
        Some(s(&db)),
        false,
        store.clone(),
        count_source_resolver(Arc::new(AtomicUsize::new(0))),
        Box::new(open_database),
    );
    let err = source.read(count_history).unwrap_err();
    assert_eq!(err.reason, "key_unresolved");
    source.submit_key(&format!("  {key}\n"));
    assert!(source.read(count_history).unwrap() > 0);
    assert_eq!(store.value(), Some(key.clone()));
    assert_eq!(source.status()["keySource"], "manual");
    assert!(!source.status().to_string().contains(&key));
    // 解決した鍵は覚えていて、2 回目以降は取り直さない
    assert!(source.read(count_history).unwrap() > 0);
}

#[test]
fn unreadable_db_is_not_reported_as_missing_key() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    // 鍵は合っているが、DB のパスがフォルダで読めない（鍵と関係なく判断できない）
    let folder = dir.path().join("master.db");
    fs::create_dir_all(&folder).unwrap();
    let store = Arc::new(MemoryStore::default());
    store.save(&key);
    let calls = Arc::new(AtomicUsize::new(0));
    let source = DbSource::with_parts(
        Some(s(&folder)),
        false,
        store.clone(),
        count_source_resolver(calls.clone()),
        Box::new(open_database),
    );
    let err = source.read(count_history).unwrap_err();
    assert_eq!(err.reason, "db_unreadable");
    assert_eq!(source.status()["lastError"], "db_unreadable");
    // 判断できなかったので、保存済みの鍵を捨てて取り直したりしない
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.value(), Some(key.clone()));
    // 手入力の鍵でも同じ（鍵の手入力へは誘導しない）
    let manual = DbSource::with_parts(
        Some(s(&folder)),
        false,
        Arc::new(MemoryStore::default()),
        count_source_resolver(Arc::new(AtomicUsize::new(0))),
        Box::new(open_database),
    );
    manual.submit_key(&key);
    assert_eq!(
        manual.read(count_history).unwrap_err().reason,
        "db_unreadable"
    );
    assert!(!manual.status().to_string().contains(&key));
}

#[test]
fn wrong_key_is_still_key_unresolved() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let wrong = random_key();
    let db = build_fixture(&dir.path().join("enc"), Some(&key));
    let store = Arc::new(MemoryStore::default());
    store.save(&wrong);
    let source = DbSource::with_parts(
        Some(s(&db)),
        false,
        store,
        count_source_resolver(Arc::new(AtomicUsize::new(0))),
        Box::new(open_database),
    );
    assert_eq!(
        source.read(count_history).unwrap_err().reason,
        "key_unresolved"
    );
    source.submit_key(&wrong);
    assert_eq!(
        source.read(count_history).unwrap_err().reason,
        "key_unresolved"
    );
    source.submit_key(&key);
    assert!(source.read(count_history).unwrap() > 0);
}

#[test]
fn status_tells_while_key_is_being_resolved() {
    use std::sync::mpsc;
    let dir = TempDir::new().unwrap();
    let db = build_fixture(&dir.path().join("enc"), Some(&random_key()));
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    // options の候補の取得（asar の読み込みなど）が終わらない間に status を読む
    let resolver = KeyResolver::new(
        Box::new(move || {
            entered_tx.lock().unwrap().send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Vec::new()
        }),
        Box::new(|_| Vec::new()),
        Vec::new(),
        Box::new(now_ms),
        None,
    );
    let source = Arc::new(DbSource::with_parts(
        Some(s(&db)),
        false,
        Arc::new(MemoryStore::default()),
        resolver,
        Box::new(open_database),
    ));
    assert_eq!(source.status()["keyResolving"], false);
    let reader = {
        let source = source.clone();
        std::thread::spawn(move || source.read(count_history).map_err(|e| e.reason))
    };
    entered_rx.recv().unwrap();
    assert_eq!(source.status()["keyResolving"], true);
    release_tx.send(()).unwrap();
    assert_eq!(reader.join().unwrap(), Err("key_unresolved"));
    assert_eq!(source.status()["keyResolving"], false);
}

#[test]
fn source_serializes_reads_from_many_threads() {
    let dir = TempDir::new().unwrap();
    let db = build_fixture(&dir.path().join("fx"), None);
    let active = Arc::new(AtomicUsize::new(0));
    let source = Arc::new(plain_parts_source(Some(s(&db)), open_database));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let (source, active) = (source.clone(), active.clone());
            std::thread::spawn(move || {
                for _ in 0..3 {
                    source
                        .read(|conn| {
                            assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0);
                            let count = count_history(conn);
                            active.fetch_sub(1, Ordering::SeqCst);
                            count
                        })
                        .unwrap();
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
}

#[test]
fn submit_key_rejects_bad_format() {
    let env = Env::new();
    assert_eq!(
        env.app.submit_key(&json!("abc"))["reason"],
        "bad_key_format"
    );
    assert_eq!(env.app.submit_key(&json!(5))["reason"], "bad_key_format");
    assert_eq!(env.app.submit_key(&Value::Null)["reason"], "bad_key_format");
    assert_eq!(
        env.app.submit_key(&json!(format!(" {} ", random_key()))),
        json!({"ok": true})
    );
}

#[test]
fn application_status_never_contains_key() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let root = dir.path();
    let db = build_fixture(&root.join("enc"), Some(&key));
    // 通信しないように、鍵の取得元 URL を空にしておく
    let ud = root.join("ud");
    fs::create_dir_all(&ud).unwrap();
    fs::write(ud.join("settings.json"), r#"{"keySources": []}"#).unwrap();
    let store = Arc::new(MemoryStore::default());
    let host = FakeHost::new();
    let app = Arc::new(Application::new(AppOptions {
        user_data: ud,
        dev_db_path: Some(s(&db)),
        dev_plain: false,
        traktor_root: None,
        virtualdj_home: None,
        serato_db_path: None,
        host: host.clone(),
        key_store: Some(store.clone()),
        env: Some(fake_env(&root.join("appdata"))),
        default_time_zone: "Asia/Tokyo".to_string(),
    }));
    // 起動時の解決（Now Playing の watcher と同じく画面の操作を待たない）
    app.start();
    app.list_sessions();
    assert_eq!(app.get_status()["source"]["lastError"], "key_unresolved");
    assert_eq!(app.list_sessions()["reason"], "key_unresolved");
    assert_eq!(
        app.get_status()["key"],
        json!({"stored": false, "encryptionAvailable": true})
    );
    assert_eq!(app.submit_key(&json!(key))["ok"], true);
    let sessions = app.list_sessions();
    assert_eq!(sessions["ok"], true, "{sessions}");
    for payload in [sessions, app.get_status(), app.get_settings()] {
        assert!(!payload.to_string().contains(&key));
    }
    assert_eq!(store.value(), Some(key));
    assert_eq!(app.get_status()["key"]["stored"], true);
    assert_eq!(app.get_status()["source"]["keySource"], "manual");
}

#[test]
fn stored_key_is_used_after_restart() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let root = dir.path();
    let db = build_fixture(&root.join("enc"), Some(&key));
    let ud = root.join("ud");
    fs::create_dir_all(&ud).unwrap();
    fs::write(ud.join("settings.json"), r#"{"keySources": []}"#).unwrap();
    let store = Arc::new(MemoryStore::default());
    store.save(&key);
    let app = Arc::new(Application::new(AppOptions {
        user_data: ud,
        dev_db_path: Some(s(&db)),
        dev_plain: false,
        traktor_root: None,
        virtualdj_home: None,
        serato_db_path: None,
        host: FakeHost::new(),
        key_store: Some(store),
        env: Some(fake_env(&root.join("appdata"))),
        default_time_zone: "Asia/Tokyo".to_string(),
    }));
    assert_eq!(app.list_sessions()["ok"], true);
    assert_eq!(app.get_status()["source"]["keySource"], "cache");
}

// ---- セトリ画像のウィンドウ ----

fn clip_args() -> Value {
    json!({"clip": {"x": 16, "y": 90, "width": 1080, "height": 400}, "scale": 2})
}

struct PreviewEnv {
    env: Env,
    tracks: Vec<Value>,
}

impl PreviewEnv {
    fn new() -> PreviewEnv {
        let env = Env::new();
        let tracks = first_session_tracks(&env.app);
        PreviewEnv { env, tracks }
    }

    fn app(&self) -> &Application {
        &self.env.app
    }

    fn ids(&self) -> Value {
        ids_json(&ids_of(&self.tracks))
    }

    fn open(&self) {
        let result = self.app().open_preview(&self.ids(), &json!({}));
        assert_eq!(result["ok"], true, "{result}");
    }

    fn set_open(&self, open: bool) {
        self.env.host.with(|st| st.preview_open = open);
    }
}

fn hidden_ids(data: &Value) -> HashSet<String> {
    data["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["hidden"] == true)
        .map(|c| str_of(c, "id").to_string())
        .collect()
}

fn set_of(items: &[&str]) -> HashSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn open_preview_needs_selection_and_a_window() {
    let p = PreviewEnv::new();
    assert_eq!(p.app().get_preview(&json!({}))["reason"], "no_preview");
    assert_eq!(
        p.app().open_preview(&json!(["nope"]), &json!({}))["reason"],
        "stale"
    );
    assert_eq!(
        p.app().open_preview(&json!([]), &json!({}))["reason"],
        "no_selection"
    );
    p.env.host.with(|st| st.open_preview_fails = true);
    let ids = ids_json(&ids_of(&p.tracks[..1]));
    assert_eq!(
        p.app().open_preview(&ids, &json!({}))["reason"],
        "no_window"
    );
}

#[test]
fn open_preview_opens_the_window_with_a_new_serial_each_time() {
    let p = PreviewEnv::new();
    let result = p.app().open_preview(&p.ids(), &json!({}));
    assert_eq!(result, json!({"ok": true, "count": p.tracks.len()}));
    p.app().open_preview(&p.ids(), &json!({}));
    assert_eq!(p.env.host.with(|st| st.preview_serials.clone()), [1, 2]);
    assert_eq!(
        p.app().open_preview(&json!(["nope"]), &json!({}))["reason"],
        "stale"
    );
    // 開いた内容は、一覧を読み直しても変えない
    first_session_tracks(p.app());
    assert_eq!(p.app().get_preview(&json!({}))["count"], p.tracks.len());
}

#[test]
fn get_preview_switches_template_title_and_columns() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let first = app.get_preview(&json!({}));
    assert_eq!(first["ok"], true, "{first}");
    let keys: Vec<&String> = first.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "ok",
            "html",
            "artwork",
            "width",
            "columns",
            "templates",
            "templateGroups",
            "rejectedTemplates",
            "template",
            "title",
            "defaultTitle",
            "count",
            "djName",
            "tracks",
            "edited",
            "canUndo",
            "canRedo",
            "formats",
            "columnWidths",
            "resizable",
            "warnings",
            "saved"
        ]
    );
    let templates: Vec<&str> = first["templates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    assert!(["default", "rekordbox"]
        .iter()
        .all(|t| templates.contains(t)));
    let mut sorted = templates.clone();
    sorted.sort_unstable();
    assert_eq!(templates, sorted);
    assert!(str_of(&first, "defaultTitle").starts_with("Setlist "));
    assert_eq!(first["title"], "");

    let rb = app.get_preview(&json!({"template": "rekordbox", "title": "  VRCRD  "}));
    assert_eq!(rb["template"], "rekordbox");
    assert_eq!(rb["title"], "VRCRD");
    assert_eq!(rb["width"], 1280);
    let hidden = hidden_ids(&rb);
    // 最初に見えるのは セットの開始時刻（日付の横）、アート、アーティスト、アルバム、BPM、キー、経過
    let all: HashSet<String> = rb["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| str_of(c, "id").to_string())
        .collect();
    let shown: HashSet<String> = all.difference(&hidden).cloned().collect();
    assert_eq!(
        shown,
        set_of(&[
            "set_start",
            "artwork",
            "artist",
            "album",
            "bpm",
            "key",
            "offset"
        ])
    );
    // セットの開始時刻は、切り替えの欄の先頭
    assert_eq!(rb["columns"][0]["id"], "set_start");
    assert_eq!(rb["columns"][0]["label"], "セットの開始時刻（日付の横）");
    for id in ["comment", "label", "my_tag", "play_count"] {
        assert!(hidden.contains(id), "{id}");
    }
    assert_eq!(rb["resizable"], true);
    assert!(str_of(&rb, "html").contains("VRCRD"));
    // fixture の artwork.png は data URI で埋め込まれる
    assert!(str_of(&rb, "html").contains("data:image/png;base64,"));

    let shown = app.get_preview(&json!({"hiddenColumns": ["artwork", "bogus", "<x>"]}));
    assert_eq!(hidden_ids(&shown), set_of(&["artwork"]));
    assert!(str_of(&shown, "html").contains(r#"[data-col="artwork"]{display:none!important}"#));
    // テンプレートごとの選択を覚えている
    assert_eq!(
        app.get_preview(&json!({"template": "default"}))["template"],
        "default"
    );
    let again = app.get_preview(&json!({"template": "rekordbox"}));
    assert_eq!(hidden_ids(&again), set_of(&["artwork"]));
    // 長いタイトルは 200 文字まで、空白だけなら既定に戻る
    let long = app.get_preview(&json!({"title": "あ".repeat(300)}));
    assert_eq!(str_of(&long, "title").chars().count(), 200);
    assert_eq!(app.get_preview(&json!({"title": "   "}))["title"], "");
}

#[test]
fn preview_choices_persist_across_restart() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    app.get_preview(&json!({"template": "rekordbox", "hiddenColumns": ["album"]}));
    let result = app.update_preview_layout(&json!({
        "columnWidths": {"title": 420, "bogus-id": 50, "bpm": 5}
    }));
    assert_eq!(
        result,
        json!({"ok": true, "columnWidths": {"title": 420}, "saved": true})
    );
    assert_eq!(
        app.update_preview_layout(&json!("x"))["reason"],
        "bad_request"
    );

    let saved: Value =
        serde_json::from_str(&fs::read_to_string(p.env.ud.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["previewTemplate"], "rekordbox");
    assert_eq!(
        saved["previewLayouts"]["rekordbox"],
        json!({"hidden": ["album"], "widths": {"title": 420}})
    );

    // 作り直したアプリでも、テンプレート、隠した列、列幅が残る
    let again = p.env.restart();
    first_session_tracks(&again);
    again.open_preview(&p.ids(), &json!({}));
    let restored = again.get_preview(&json!({}));
    assert_eq!(restored["template"], "rekordbox");
    assert_eq!(hidden_ids(&restored), set_of(&["album"]));
    assert_eq!(restored["columnWidths"], json!({"title": 420}));

    assert_eq!(
        again.update_preview_layout(&json!({"reset": true}))["columnWidths"],
        json!({})
    );
    assert_eq!(again.get_preview(&json!({}))["columnWidths"], json!({}));
}

#[test]
fn update_preview_layout_needs_a_preview_and_merges_widths() {
    let p = PreviewEnv::new();
    assert_eq!(
        p.app().update_preview_layout(&json!({}))["reason"],
        "no_preview"
    );
    p.open();
    let app = p.app();
    app.get_preview(&json!({"template": "rekordbox"}));
    app.update_preview_layout(&json!({"columnWidths": {"title": 420, "artist": 200}}));
    let merged = app.update_preview_layout(&json!({"columnWidths": {"title": 500, "album": 100}}));
    assert_eq!(
        serde_json::to_string(&merged["columnWidths"]).unwrap(),
        r#"{"title":500,"artist":200,"album":100}"#
    );
    // 小数や真偽値は捨てる
    let result = app.update_preview_layout(&json!({
        "columnWidths": {"bpm": 90.5, "key": true}
    }));
    assert_eq!(
        serde_json::to_string(&result["columnWidths"]).unwrap(),
        r#"{"title":500,"artist":200,"album":100}"#
    );
}

#[test]
fn emo_templates_are_not_resizable() {
    let p = PreviewEnv::new();
    p.open();
    for name in ["emo-dark", "emo-light"] {
        let data = p.app().get_preview(&json!({"template": name}));
        assert_eq!(data["ok"], true, "{data}");
        assert_eq!(data["template"], name);
        assert_eq!(data["resizable"], false);
        assert!(!data["columns"].as_array().unwrap().is_empty());
    }
}

#[test]
fn added_templates_open_and_only_tables_are_resizable() {
    let p = PreviewEnv::new();
    p.open();
    for (name, resizable, width) in [
        ("playlist", false, 720),
        ("flyer", true, 1080),
        ("harmonic", true, 1080),
        ("receipt", false, 480),
        ("liner", true, 1080),
        ("cassette", false, 760),
        ("swing-deco", true, 1080),
        ("swing-marquee", true, 1080),
        ("swing-shellac", false, 760),
        ("swing-speakeasy", false, 760),
        ("swing-playbill", false, 720),
        ("swing-dancecard", false, 560),
        ("kawaii-magical", true, 1080),
        ("kawaii-sticker", false, 760),
        ("kawaii-profile", false, 720),
        ("anison-endroll", false, 1080),
        ("anison-karaoke", true, 1080),
        ("anison-oshinagaki", false, 760),
        ("anison-penlight", false, 960),
        ("anison-voiceroll", false, 1000),
        ("citypop-16color", false, 960),
        ("citypop-carstereo", false, 1080),
        ("citypop-fmguide", false, 860),
        ("citypop-highway", true, 1080),
        ("citypop-obi", false, 1080),
        ("citypop-poolside", false, 760),
        ("dnb-camo", false, 760),
        ("dnb-liquid", false, 1080),
        ("dnb-pirate", true, 1080),
        ("dnb-sampler", false, 900),
        ("dnb-soundsystem", true, 1080),
        ("dnb-tapepack", false, 1000),
        ("hard-hazard", false, 1080),
        ("hard-result", true, 1080),
        ("hard-stringart", false, 720),
        ("hard-tracker", true, 1080),
        ("hard-tracksuit", false, 1080),
        ("hard-y2k", false, 760),
        ("hiphop-bodega", false, 900),
        ("hiphop-cdr", false, 760),
        ("hiphop-nametag", false, 760),
        ("hiphop-rhymebook", false, 1080),
        ("hiphop-scoreboard", true, 1080),
        ("hiphop-subway", true, 1080),
        ("house-crate", false, 760),
        ("house-mirrorball", true, 1080),
        ("house-piano", false, 1080),
        ("house-soulstripe", false, 1080),
        ("house-whitelabel", true, 760),
        ("techno-blueprint", true, 1080),
        ("techno-concrete", false, 760),
        ("techno-departures", true, 1080),
        ("techno-grid", false, 1080),
        ("techno-scope", false, 860),
        ("techno-steps", false, 1080),
    ] {
        let data = p.app().get_preview(&json!({"template": name}));
        assert_eq!(data["ok"], true, "{data}");
        assert_eq!(data["template"], name);
        assert_eq!(data["resizable"], resizable, "{name}");
        assert_eq!(data["width"], width, "{name}");
        assert!(!data["columns"].as_array().unwrap().is_empty(), "{name}");
    }
}

#[test]
fn unknown_preview_template_falls_back_to_default() {
    let p = PreviewEnv::new();
    p.open();
    let data = p.app().get_preview(&json!({"template": "nothing-here"}));
    assert_eq!(data["template"], "default");
    let saved = fs::read_to_string(p.env.ud.join("settings.json"));
    // 存在しない名前は覚えない（設定ファイルを作っていないか、既定のまま）
    if let Ok(text) = saved {
        assert!(text.contains(r#""previewTemplate": "default""#), "{text}");
    }
}

#[test]
fn save_preview_image_writes_png() {
    let p = PreviewEnv::new();
    p.open();
    let target = p.env.root.join("shot");
    p.env.host.set_save_choice(Some(&target));
    p.set_open(true);
    let result = p.app().save_preview_image(&clip_args());
    assert_eq!(result["ok"], true, "{result}");
    let saved = PathBuf::from(str_of(&result, "path"));
    assert_eq!(saved.extension().unwrap(), "png");
    assert_eq!(fs::read(&saved).unwrap(), PNG_BYTES);
    assert_eq!(result["warnings"], json!([]));
    let calls = p.env.host.with(|st| st.save_calls.clone());
    assert!(calls[0].file_name.ends_with(".png"));
    assert_eq!(calls[0].window, WindowKind::Preview);
    assert_eq!(calls[0].type_label, "PNG 画像");
    let captures = p.env.host.with(|st| st.captures.clone());
    assert_eq!(
        captures,
        [(
            Clip {
                x: 16.0,
                y: 90.0,
                width: 1080.0,
                height: 400.0
            },
            Scale {
                output: 2.0,
                pixel_ratio: 1.0
            }
        )]
    );
}

#[test]
fn freeze_preview_passes_flag_to_host() {
    let p = PreviewEnv::new();
    let app = p.app();
    assert_eq!(
        app.dispatch(WindowKind::Preview, "freeze_preview", &[json!(true)]),
        Some(json!({"ok": true}))
    );
    assert_eq!(
        app.dispatch(WindowKind::Preview, "freeze_preview", &[json!(false)]),
        Some(json!({"ok": true}))
    );
    assert_eq!(app.freeze_preview(&json!("yes"))["reason"], "bad_request");
    assert_eq!(app.freeze_preview(&Value::Null)["reason"], "bad_request");
    // メインの画面からは呼べない
    assert!(app
        .dispatch(WindowKind::Main, "freeze_preview", &[json!(true)])
        .is_none());
    assert_eq!(p.env.host.with(|st| st.freezes.clone()), vec![true, false]);
}

#[test]
fn save_preview_image_validates_clip() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    assert_eq!(app.save_preview_image(&clip_args())["reason"], "no_preview");
    p.set_open(true);
    let reason = |options: Value| app.save_preview_image(&options)["reason"].clone();
    let clip = |patch: Value, scale: Value| {
        let mut base = clip_args()["clip"].clone();
        for (key, value) in patch.as_object().unwrap() {
            base[key] = value.clone();
        }
        json!({"clip": base, "scale": scale})
    };
    assert_eq!(reason(json!("x")), "bad_request");
    assert_eq!(
        reason(json!({"clip": clip_args()["clip"].clone(), "scale": 3})),
        "bad_request"
    );
    assert_eq!(
        reason(json!({"clip": clip_args()["clip"].clone(), "scale": 0})),
        "bad_request"
    );
    assert_eq!(
        reason(json!({"clip": clip_args()["clip"].clone(), "scale": "2"})),
        "bad_request"
    );
    assert_eq!(
        reason(json!({"clip": clip_args()["clip"].clone(), "scale": false})),
        "bad_request"
    );
    assert_eq!(
        reason(json!({"clip": clip_args()["clip"].clone()})),
        "bad_request"
    );
    assert_eq!(reason(json!({"clip": [], "scale": 1})), "bad_request");
    assert_eq!(
        reason(clip(json!({"width": null}), json!(1))),
        "bad_request"
    );
    assert_eq!(reason(clip(json!({"x": true}), json!(1))), "bad_request");
    assert_eq!(reason(clip(json!({"x": "1"}), json!(1))), "bad_request");
    assert_eq!(reason(clip(json!({"y": -1}), json!(1))), "bad_request");
    assert_eq!(reason(clip(json!({"width": 0.5}), json!(1))), "bad_request");
    assert_eq!(reason(clip(json!({"height": 0}), json!(1))), "bad_request");
    assert_eq!(
        reason(clip(json!({"height": 20000}), json!(2))),
        "too_large"
    );
    assert_eq!(reason(clip(json!({"width": 4001}), json!(2))), "too_large");
    assert!(p.env.host.with(|st| st.captures.is_empty()));
    // 上限ちょうどは通る（撮影までは進み、保存先の取り消しで終わる）
    assert_eq!(
        reason(clip(json!({"width": 4000, "height": 16000}), json!(2))),
        "cancelled"
    );
    assert_eq!(reason(clip_args()), "cancelled");
    p.env.host.with(|st| st.fail_capture = true);
    assert_eq!(reason(clip_args()), "capture_failed");
}

#[test]
fn clip_scale_accepts_what_python_accepts() {
    // Python の `scale in (1, 2)`：2.0 も 1.0 も True（= 1）も通る
    let p = PreviewEnv::new();
    p.open();
    p.set_open(true);
    let clip = clip_args()["clip"].clone();
    for (scale, expected) in [
        (json!(1), 1.0),
        (json!(2), 2.0),
        (json!(2.0), 2.0),
        (json!(1.0), 1.0),
        (json!(true), 1.0),
    ] {
        let result = p
            .app()
            .copy_preview_image(&json!({"clip": clip.clone(), "scale": scale}));
        assert_eq!(result["ok"], true, "{scale}: {result}");
        let last = p.env.host.with(|st| st.captures.last().copied()).unwrap();
        assert_eq!(last.1.output, expected, "{scale}");
    }
    for scale in [json!(2.5), json!(1.5), json!(-1), json!(3), json!(null)] {
        let result = p
            .app()
            .copy_preview_image(&json!({"clip": clip.clone(), "scale": scale}));
        assert_eq!(result["reason"], "bad_request", "{scale}");
    }
}

#[test]
fn clip_pixel_ratio_is_only_a_hint() {
    // 表示の拡大率は撮る回数を減らすためだけの値。読めなければ 1 とみなし、断らない
    let p = PreviewEnv::new();
    p.open();
    p.set_open(true);
    for (ratio, expected) in [
        (json!(1.5), 1.5),
        (json!(1), 1.0),
        (json!(0), 1.0),
        (json!(-2), 1.0),
        (json!(1e9), 1.0),
        (json!("1.5"), 1.0),
        (json!(null), 1.0),
    ] {
        let mut args = clip_args();
        args["pixelRatio"] = ratio.clone();
        let result = p.app().copy_preview_image(&args);
        assert_eq!(result["ok"], true, "{ratio}: {result}");
        let last = p.env.host.with(|st| st.captures.last().copied()).unwrap();
        assert_eq!(last.1.pixel_ratio, expected, "{ratio}");
    }
}

#[test]
fn social_composer_only_sends_the_edited_text_and_leaves_the_clipboard_alone() {
    let p = PreviewEnv::new();
    p.open();
    p.set_open(true);
    let app = p.app();
    let text = "架空の夜 🎧 + 100% &url=https://example.invalid/\n#Mixliner #セットリスト";
    let options = json!({"service":"x", "text":text});
    p.env.host.with(|s| {
        s.fail_copy_image = true;
        s.fail_open_url = true;
    });
    assert_eq!(app.open_share_composer(&options)["reason"], "share_failed");
    p.env.host.with(|s| s.fail_open_url = false);
    assert_eq!(app.open_share_composer(&options), json!({"ok": true}));
    let link = p.env.host.with(|s| {
        assert!(s.captures.is_empty());
        assert!(s.copied_images.is_empty());
        assert!(s.copied.is_empty());
        assert_eq!(s.composers.len(), 1);
        s.composers[0].clone()
    });
    assert!(link.starts_with("https://x.com/intent/tweet?text="));
    let url = tauri::Url::parse(&link).unwrap();
    assert_eq!(
        url.query_pairs().collect::<Vec<_>>(),
        [("text".into(), text.into())]
    );
    assert!(url.fragment().is_none());

    assert_eq!(app.copy_preview_image(&clip_args())["reason"], "clipboard");
    p.env.host.with(|s| s.fail_copy_image = false);
    assert_eq!(app.copy_preview_image(&clip_args())["ok"], true);
    p.env.host.with(|s| {
        assert_eq!(s.composers, [link]);
        assert_eq!(s.copied_images, [PNG_BYTES.to_vec()]);
    });
}

#[test]
fn social_text_can_be_copied_without_opening_a_browser_or_capturing_an_image() {
    let env = Env::new();
    let text = "  架空の夜 🎧\n\n#Mixliner #セットリスト";
    for window in [WindowKind::Preview, WindowKind::Ranking] {
        let result = env.app.dispatch(window, "copy_share_text", &[json!(text)]);
        assert_eq!(result, Some(json!({"ok": true})));
    }
    for window in [WindowKind::Main, WindowKind::Templates] {
        for name in ["copy_share_text", "open_share_composer"] {
            assert!(env.app.dispatch(window, name, &[]).is_none());
        }
    }
    env.host.with(|s| {
        assert_eq!(s.copied, [text, text]);
        assert!(s.copied_images.is_empty());
        assert!(s.capture_windows.is_empty());
        assert!(s.composers.is_empty());
    });
}

#[test]
fn invalid_social_drafts_do_not_change_the_clipboard_or_open_a_link() {
    let env = Env::new();
    for share in [
        Value::Null,
        json!({"service":"x"}),
        json!({"service":"https://example.invalid/", "text":"test"}),
        json!({"service":"bluesky", "text":123}),
        json!({"service":"x", "text":"a\0b"}),
    ] {
        assert_eq!(env.app.open_share_composer(&share)["reason"], "bad_request");
    }
    let long = json!({"service":"x", "text":"長".repeat(4000)});
    assert_eq!(
        env.app.open_share_composer(&long)["reason"],
        "share_too_long"
    );
    for value in [Value::Null, json!("  "), json!(123), json!("a\0b")] {
        assert_eq!(env.app.copy_share_text(&value)["reason"], "bad_request");
    }
    assert_eq!(
        env.app.copy_share_text(&json!("長".repeat(11000)))["reason"],
        "share_too_long"
    );
    env.host.with(|s| {
        assert!(s.copied.is_empty());
        assert!(s.copied_images.is_empty());
        assert!(s.composers.is_empty());
    });
}

#[test]
fn copy_preview_image_and_save_html() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let target = p.env.root.join("setlist.html");
    p.env.host.set_save_choice(Some(&target));
    p.set_open(true);
    assert_eq!(app.copy_preview_image(&clip_args())["ok"], true);
    assert_eq!(
        p.env.host.with(|st| st.copied_images.clone()),
        [PNG_BYTES.to_vec()]
    );
    app.get_preview(&json!({"template": "rekordbox", "hiddenColumns": []}));
    let layout = json!({
        "widths": {"title": 500, "bpm": true, "<x>": 40}, "tableWidth": 1900, "bodyWidth": 1910
    });
    let result = app.save_preview_html(&json!({"layout": layout}));
    assert_eq!(result["ok"], true, "{result}");
    let text = fs::read_to_string(&target).unwrap();
    assert!(!text.contains("data-mixliner-hidden"));
    assert!(text.contains("data:image/png;base64,"));
    // 画面で計算した列幅をそのまま固める。不正な値は捨てる
    assert!(text.contains(r#"th[data-col="title"]{width:500px"#));
    assert!(text.contains("table{width:1900px!important}"));
    assert!(text.contains("body{width:1910px!important}"));
    assert!(!text.contains(r#"data-col="bpm"]{width"#));
    // layout がなければ固定しない
    let plain = app.save_preview_html(&json!({}));
    assert_eq!(plain["ok"], true, "{plain}");
    assert!(!fs::read_to_string(&target)
        .unwrap()
        .contains("table{width:1900px"));
}

/// 画面には、アートワークを 1 回だけ渡す。HTML には目印を入れ、目印を戻すと data URI を埋めた HTML と同じになる
#[test]
fn preview_sends_each_artwork_once() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let whole = app.get_preview(&json!({"template": "rekordbox", "hiddenColumns": []}));
    assert_eq!(whole["artwork"], json!([]));
    let first = app.get_preview(&json!({"artworkKnown": 0}));
    let uris: Vec<&str> = first["artwork"]
        .as_array()
        .unwrap()
        .iter()
        .map(|uri| uri.as_str().unwrap())
        .collect();
    assert!(!uris.is_empty());
    let mut html = str_of(&first, "html").to_string();
    assert!(!html.contains("data:image/"));
    for (index, uri) in uris.iter().enumerate() {
        assert!(uri.starts_with("data:image/"));
        html = html.replace(&format!("mixliner-artwork:{index};"), uri);
    }
    assert!(!html.contains("mixliner-artwork:"));
    // 書き出した時刻は呼ぶたびに変わるので、曲の行だけを比べる
    let rows = |html: &str| {
        let body = &html[html.find("<tbody").unwrap()..html.find("</tbody>").unwrap()];
        body.to_string()
    };
    assert_eq!(rows(&html), rows(str_of(&whole, "html")));
    // 受け取り済みなら送らない。目印は同じ番号のまま
    let again = app.get_preview(&json!({"artworkKnown": uris.len()}));
    assert_eq!(again["artwork"], json!([]));
    assert!(str_of(&again, "html").contains("mixliner-artwork:0;"));
}

#[test]
fn preview_actions_need_the_preview_window() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    p.env.host.set_save_choice(Some(&p.env.root.join("x")));
    // ウィンドウが閉じていると、保存先を尋ねない
    assert_eq!(app.save_preview_html(&json!({}))["reason"], "cancelled");
    assert!(p.env.host.with(|st| st.save_calls.is_empty()));
    assert_eq!(app.copy_preview_image(&clip_args())["reason"], "no_preview");
    // プレビューを開いていなければ no_preview
    let fresh = Env::new();
    assert_eq!(
        fresh.app.save_preview_html(&json!({}))["reason"],
        "no_preview"
    );
}

#[test]
fn copy_mixcloud_cue_uses_dj_name() {
    let env = Env::new();
    env.app.set_settings(&json!({"djName": "Tokage"}));
    let tracks = first_session_tracks(&env.app);
    let result = env.app.copy_export(
        &json!("mixcloud_cue"),
        &ids_json(&ids_of(&tracks)),
        &json!({}),
    );
    assert_eq!(result["ok"], true, "{result}");
    let text = env.host.last_copied();
    assert_eq!(text.lines().nth(3).unwrap(), r#"PERFORMER "Tokage""#);
    assert!(text.contains("\tTRACK 01 AUDIO"));
    assert!(!text.contains('\r'));
}

/// JSON をコピーして読む
fn copy_json(env: &Env, ids: &[String], options: Value) -> Value {
    let result = env
        .app
        .copy_export(&json!("json"), &ids_json(ids), &options);
    assert_eq!(result["ok"], true, "{result}");
    serde_json::from_str(&env.host.last_copied()).unwrap()
}

#[test]
fn copy_json_end_utc_uses_next_track_in_list() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    assert!(tracks.len() >= 3, "架空の DB の曲が足りない");
    let ids = ids_of(&tracks);
    // 一覧のすべての曲の開始時刻
    let all = copy_json(&env, &ids, json!({}));
    let starts: Vec<Value> = all["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["start_utc"].clone())
        .collect();
    assert_eq!(starts.len(), ids.len());
    let last = ids.len() - 1;
    assert!(all["tracks"][last]["end_utc"].is_null());
    // 1、3 曲目を選ぶ。1 曲目の終わりは、選んでいない 2 曲目の開始
    let data = copy_json(&env, &[ids[0].clone(), ids[2].clone()], json!({}));
    assert_eq!(data["tracks"][0]["end_utc"], starts[1]);
    // 選んだ最後の曲でも、一覧に次の曲があればその開始
    let expected = starts.get(3).cloned().unwrap_or(Value::Null);
    assert_eq!(data["tracks"][1]["end_utc"], expected);
    let data = copy_json(&env, &[ids[0].clone()], json!({}));
    assert_eq!(data["tracks"][0]["end_utc"], starts[1]);
    // 一覧の最後の曲を選ぶと null
    let data = copy_json(&env, &[ids[last].clone()], json!({}));
    assert!(data["tracks"][0]["end_utc"].is_null());
    assert_eq!(data["tracks"][0]["start_utc"], starts[last]);
}

#[test]
fn copy_json_dj_name_from_options() {
    let env = Env::new();
    env.app.set_settings(&json!({"djName": "Tokage"}));
    let ids = ids_of(&first_session_tracks(&env.app));
    // djName が無ければ設定の DJ 名
    let data = copy_json(&env, &ids, json!({}));
    assert_eq!(data["meta"]["dj_name"], "Tokage");
    // options の djName が入る（前後の空白は除く）。設定は変わらない
    let data = copy_json(&env, &ids, json!({"djName": "  DJ \"B\"  "}));
    assert_eq!(data["meta"]["dj_name"], "DJ \"B\"");
    assert_eq!(env.app.get_settings()["settings"]["djName"], "Tokage");
    // 空、空白だけなら null
    let data = copy_json(&env, &ids, json!({"djName": ""}));
    assert!(data["meta"]["dj_name"].is_null());
    let data = copy_json(&env, &ids, json!({"djName": " \u{3000} "}));
    assert!(data["meta"]["dj_name"].is_null());
    // 200 文字まで
    let long = "あ".repeat(250);
    let data = copy_json(&env, &ids, json!({"djName": long}));
    assert_eq!(data["meta"]["dj_name"], "あ".repeat(200));
    assert_eq!(env.app.get_settings()["settings"]["djName"], "Tokage");
}

// ---- テンプレート ----

fn bundled_default() -> String {
    mixliner_lib::templates::bundled()
        .into_iter()
        .find(|(name, _)| *name == "default")
        .map(|(_, text)| text)
        .unwrap()
}

#[test]
fn templates_lists_every_valid_file_in_user_folder() {
    let env = Env::new();
    let folder = env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    let bundled = bundled_default();
    fs::write(folder.join("mine.html"), &bundled).unwrap();
    fs::write(folder.join("Upper.HTML"), &bundled).unwrap();
    fs::write(folder.join("broken.html"), "<p>no tracks block</p>").unwrap();
    fs::write(
        folder.join("two.html"),
        "<!--tracks-->a<!--/tracks--><!--tracks-->b<!--/tracks-->",
    )
    .unwrap();
    // cp932 の「曲」。UTF-8 として読めないので出さない
    fs::write(
        folder.join("sjis.html"),
        b"<!--tracks-->\x8b\xc8<!--/tracks-->",
    )
    .unwrap();
    fs::write(folder.join("notes.txt"), &bundled).unwrap();
    fs::create_dir(folder.join("dir.html")).unwrap();
    // 形式に合わない同名のファイルでは、同梱のものを隠さない
    fs::write(folder.join("rekordbox.html"), "broken").unwrap();

    let names: HashSet<String> = env.app.get_settings()["templates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap().to_string())
        .collect();
    for expected in [
        "default",
        "rekordbox",
        "emo-dark",
        "emo-light",
        "mine",
        "Upper",
    ] {
        assert!(names.contains(expected), "{expected}: {names:?}");
    }
    for unexpected in ["broken", "two", "sjis", "notes", "dir"] {
        assert!(!names.contains(unexpected), "{unexpected}");
    }

    // 直したファイルは再起動せずに一覧へ出る
    fs::write(folder.join("broken.html"), format!("{bundled}\n")).unwrap();
    assert!(env.app.get_settings()["templates"]
        .as_array()
        .unwrap()
        .contains(&json!("broken")));
}

#[test]
fn user_template_overrides_the_bundled_one_and_newlines_are_normalized() {
    let env = Env::new();
    let folder = env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    let marker = "<!-- USER-OVERRIDE -->";
    let text = bundled_default().replacen("<!--tracks-->", &format!("{marker}<!--tracks-->"), 1);
    // CRLF で置いても、出力は LF にそろう
    fs::write(folder.join("default.html"), text.replace('\n', "\r\n")).unwrap();
    let tracks = first_session_tracks(&env.app);
    let result = env
        .app
        .copy_export(&json!("html"), &ids_json(&ids_of(&tracks[..2])), &json!({}));
    assert_eq!(result["ok"], true, "{result}");
    let copied = env.host.last_copied();
    assert!(
        copied.contains(marker),
        "ユーザーのテンプレートが使われていない"
    );
    assert!(!copied.contains('\r'));
    // 使うテンプレートの名前が一覧にないときは default に落ちる
    env.app.set_settings(&json!({"htmlTemplate": "not-there"}));
    let result = env
        .app
        .copy_export(&json!("html"), &ids_json(&ids_of(&tracks[..2])), &json!({}));
    assert_eq!(result["ok"], true, "{result}");
}

#[test]
fn oversized_template_is_not_listed() {
    let env = Env::new();
    let folder = env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    let big = format!("{}{}", bundled_default(), " ".repeat(1024 * 1024));
    fs::write(folder.join("big.html"), big).unwrap();
    let names = env.app.get_settings()["templates"].clone();
    assert!(!names.as_array().unwrap().contains(&json!("big")));
}

#[test]
fn open_templates_folder_creates_it() {
    let env = Env::new();
    assert_eq!(env.app.open_templates_folder(), json!({"ok": true}));
    assert_eq!(
        env.host.with(|st| st.opened_folders.clone()),
        [s(&env.ud.join("templates"))]
    );
    assert!(env.ud.join("templates").is_dir());
    env.host.with(|st| st.fail_open_folder = true);
    assert_eq!(
        env.app.open_templates_folder(),
        json!({"ok": false, "reason": "open_failed"})
    );
    // フォルダを作れないときも open_failed（userData の場所がファイルになっている）
    let blocked = Env::new();
    fs::write(&blocked.ud, b"a file").unwrap();
    assert_eq!(
        blocked.app.open_templates_folder(),
        json!({"ok": false, "reason": "open_failed"})
    );
    // 呼べるのはテンプレートの管理の窓だけ
    let env = Env::new();
    for (window, expected) in [
        (WindowKind::Templates, Some(json!({"ok": true}))),
        (WindowKind::Preview, None),
        (WindowKind::Main, None),
    ] {
        assert_eq!(
            env.app.dispatch(window, "open_templates_folder", &[]),
            expected
        );
    }
}

// ---- テンプレートの管理 ----

/// AI の答えの見立て（説明の文とコードブロックつき）
fn answer(mark: &str) -> String {
    format!(
        "直しました。\n\n```html\n<!DOCTYPE html>\n<html><head>\
         <meta name=\"mixliner:width\" content=\"720\"></head>\n\
         <body>{mark}<!--tracks--><p>{{{{title}}}}</p><!--/tracks--></body></html>\n```\nどうぞ。"
    )
}

fn group_names(value: &Value, label: &str) -> Vec<String> {
    value["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["label"] == label)
        .map(|group| {
            group["names"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| name.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn template_answer_is_checked_saved_renamed_and_deleted() {
    let env = Env::new();
    let app = &env.app;
    let folder = env.ud.join("templates");
    let checked = app.check_template(&json!({"text": answer("A"), "base": "emo-dark"}));
    assert_eq!(checked["problem"], Value::Null, "{checked}");
    assert_eq!(checked["warnings"], json!([]));
    assert_eq!(checked["name"], "emo-dark-2");
    assert_eq!(checked["width"], 720);
    assert!(str_of(&checked, "html").contains("Opening Lights"));
    // 確かめるだけでは書かない
    assert!(!folder.exists());

    let saved = app.save_template(&json!({"text": answer("A"), "name": " emo-dark-2 "}));
    assert_eq!(saved, json!({"ok": true, "name": "emo-dark-2"}));
    let file = folder.join("emo-dark-2.html");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("<!DOCTYPE html>") && text.ends_with("</html>\n"));
    let listed = app.get_templates();
    assert_eq!(listed["groups"][0]["label"], "自分のテンプレート");
    assert_eq!(group_names(&listed, "自分のテンプレート"), ["emo-dark-2"]);
    assert!(group_names(&listed, "エモ").contains(&"emo-dark".to_string()));
    let shown = app.show_template(&json!("emo-dark-2"));
    assert_eq!(shown["own"], true);
    assert_eq!(shown["replacesBundled"], false);

    // 同じ名前（大文字小文字は区別しない）は、上書きを頼まれたときだけ書く
    let again = json!({"text": answer("B"), "name": "Emo-Dark-2"});
    assert_eq!(app.save_template(&again)["reason"], "exists");
    assert!(!fs::read_to_string(&file).unwrap().contains("<body>B"));
    let again = json!({"text": answer("B"), "name": "Emo-Dark-2", "overwrite": true});
    assert_eq!(
        app.save_template(&again),
        json!({"ok": true, "name": "emo-dark-2"})
    );
    assert!(fs::read_to_string(&file).unwrap().contains("<body>B"));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    let checked = app.check_template(&json!({"text": answer("A"), "base": "emo-dark-2"}));
    assert_eq!(checked["name"], "emo-dark-3");

    let renamed = app.rename_template(&json!({"name": "emo-dark-2", "to": "夏の夜"}));
    assert_eq!(renamed, json!({"ok": true, "name": "夏の夜"}));
    assert!(!file.exists() && folder.join("夏の夜.html").exists());
    assert_eq!(app.delete_template(&json!("夏の夜")), json!({"ok": true}));
    assert!(!folder.join("夏の夜.html").exists());
    assert_eq!(
        app.delete_template(&json!("夏の夜"))["reason"],
        "template_missing"
    );
}

#[test]
fn template_names_and_answers_that_cannot_be_used_are_refused() {
    let env = Env::new();
    let app = &env.app;
    let save = |name: &str| app.save_template(&json!({"text": answer("A"), "name": name}));
    for name in ["", "..", "../x", r"..\x", "a/b", "C:x", "CON", "nul.x"] {
        assert_eq!(save(name)["reason"], "bad_name", "{name}");
    }
    for name in ["default", "Emo-Dark"] {
        assert_eq!(save(name)["reason"], "bundled_name", "{name}");
    }
    for text in ["", "わかりました", "<html></html>"] {
        let value = app.save_template(&json!({"text": text, "name": "x"}));
        assert_eq!(value["reason"], "bad_template", "{text}");
        let checked = app.check_template(&json!({"text": text, "base": "default"}));
        assert!(checked["problem"].is_string(), "{checked}");
        assert_eq!(checked["html"], "");
    }
    assert_eq!(
        app.save_template(&json!({"name": "x"}))["reason"],
        "bad_request"
    );
    assert!(!env.ud.join("templates").exists());

    // 同梱のものは、名前を変えたり消したりできない
    assert_eq!(
        app.rename_template(&json!({"name": "default", "to": "x"}))["reason"],
        "template_missing"
    );
    assert_eq!(
        app.delete_template(&json!("default"))["reason"],
        "template_missing"
    );
    assert_eq!(
        app.delete_template(&json!("../settings"))["reason"],
        "template_missing"
    );
    // 名前の変更でも、使えない名前と重なる名前は断る
    assert_eq!(save("a")["ok"], true);
    assert_eq!(save("b")["ok"], true);
    for (to, reason) in [
        ("B", "exists"),
        ("CON", "bad_name"),
        ("default", "bundled_name"),
    ] {
        let value = app.rename_template(&json!({"name": "a", "to": to}));
        assert_eq!(value["reason"], reason, "{to}");
    }
    // 大文字小文字だけの変更はできる
    assert_eq!(
        app.rename_template(&json!({"name": "a", "to": "A"}))["name"],
        "A"
    );
    assert_eq!(
        group_names(&app.get_templates(), "自分のテンプレート"),
        ["A", "b"]
    );
}

#[test]
fn renaming_and_deleting_templates_updates_the_settings() {
    let p = PreviewEnv::new();
    let app = p.app();
    let ids = p.ids();
    assert_eq!(app.open_preview(&ids, &json!({}))["ok"], true);
    app.save_template(&json!({"text": bundled_default(), "name": "mine"}));
    // 保存したら、そのまま使えるように選ばれている
    assert_eq!(app.get_preview(&json!({}))["template"], "mine");
    let shown = app.get_preview(&json!({"template": "mine", "hiddenColumns": ["bpm"]}));
    assert_eq!(shown["template"], "mine");
    assert_eq!(app.templates_changed()["changed"], false);

    app.rename_template(&json!({"name": "mine", "to": "yours"}));
    assert_eq!(app.templates_changed()["changed"], true);
    let shown = app.get_preview(&json!({}));
    assert_eq!(shown["template"], "yours");
    assert_eq!(shown["warnings"], json!([]));
    assert_eq!(hidden_ids(&shown), HashSet::from(["bpm".to_string()]));
    assert_eq!(app.templates_changed()["changed"], false);
    // 保存したファイルにも入っている
    let saved = fs::read_to_string(p.env.ud.join("settings.json")).unwrap();
    assert!(
        saved.contains("yours") && !saved.contains("mine"),
        "{saved}"
    );

    // 上書きしたら、前の中身に合わせた列の選択は使わない
    app.save_template(&json!({"text": bundled_default(), "name": "yours", "overwrite": true}));
    let shown = app.get_preview(&json!({}));
    assert_ne!(hidden_ids(&shown), HashSet::from(["bpm".to_string()]));
    // フォルダから手で消した後に、同じ名前で取り込んだときも同じ
    app.get_preview(&json!({"template": "yours", "hiddenColumns": ["bpm"]}));
    fs::remove_file(p.env.ud.join("templates").join("yours.html")).unwrap();
    app.save_template(&json!({"text": bundled_default(), "name": "yours"}));
    let shown = app.get_preview(&json!({"template": "yours"}));
    assert_ne!(hidden_ids(&shown), HashSet::from(["bpm".to_string()]));

    app.delete_template(&json!("yours"));
    let shown = app.get_preview(&json!({}));
    assert_eq!(shown["template"], "default");
    assert_eq!(shown["warnings"], json!([]));

    // 同梱と同じ名前で置いたものを消したら、同梱のものに戻る
    fs::write(
        p.env.ud.join("templates").join("emo-dark.html"),
        bundled_default(),
    )
    .unwrap();
    app.get_preview(&json!({"template": "emo-dark"}));
    assert_eq!(
        app.show_template(&json!("emo-dark"))["replacesBundled"],
        true
    );
    app.delete_template(&json!("emo-dark"));
    assert_eq!(app.show_template(&json!("emo-dark"))["own"], false);
    assert_eq!(app.get_preview(&json!({}))["template"], "emo-dark");

    // 大文字小文字の違う名前なら両方が並ぶ。同梱のものを隠す名前には変えられない
    fs::write(
        p.env.ud.join("templates").join("Emo-Dark.html"),
        bundled_default(),
    )
    .unwrap();
    assert_eq!(
        app.show_template(&json!("Emo-Dark"))["replacesBundled"],
        false
    );
    assert_eq!(
        app.rename_template(&json!({"name": "Emo-Dark", "to": "emo-dark"}))["reason"],
        "bundled_name"
    );
}

#[test]
fn template_prompt_is_copied() {
    let env = Env::new();
    let app = &env.app;
    let options = json!({"name": "default", "request": "青くして"});
    assert_eq!(app.copy_template_prompt(&options), json!({"ok": true}));
    let prompt = env.host.last_copied();
    assert!(prompt.contains("青くして") && prompt.contains("<!--tracks-->"));
    // 答えの代わりに依頼文を貼ったら、元のテンプレートを答えと取り違えずに知らせる
    let checked = app.check_template(&json!({"text": prompt, "base": "default"}));
    assert!(checked["problem"].as_str().unwrap().contains("依頼文です"));
    assert_eq!(checked["fixable"], false);
    assert_eq!(checked["html"], "");
    // 会話の全体を貼ったときは、後ろの答えを読む
    let talk = format!("{prompt}\n{}", answer("A"));
    let checked = app.check_template(&json!({"text": talk, "base": "default"}));
    assert_eq!(checked["problem"], Value::Null);
    assert_eq!(checked["fixable"], false);

    for value in [
        app.copy_template_prompt(&json!({"name": "ない"})),
        app.edit_template_html(&json!({"name": "ない"})),
        app.edit_template_html(&json!({"name": "default", "own": true})),
        app.show_template(&json!("ない")),
    ] {
        assert_eq!(value["reason"], "template_missing");
    }

    let broken = answer("A").replace("</html>", "");
    assert_eq!(app.copy_fix_prompt(&json!(broken))["ok"], true);
    assert!(env.host.last_copied().contains("全体がそろっていません"));
    assert_eq!(app.copy_fix_prompt(&json!(answer("A")))["ok"], false);
}

#[test]
fn template_html_is_edited_as_a_copy_beside_the_guide() {
    let env = Env::new();
    let app = &env.app;
    let folder = env.ud.join("templates");
    // 同梱のものは、名前の重ならないコピーを作り、セトリ編集・画像化でも選ぶ
    let made = app.edit_template_html(&json!({"name": "default", "own": false}));
    assert_eq!(
        made,
        json!({"ok": true, "name": "default-2", "created": true, "opened": true})
    );
    let file = folder.join("default-2.html");
    let copied = fs::read_to_string(&file).unwrap();
    assert_eq!(copied, bundled_default().replace("\r\n", "\n"));
    assert_eq!(app.get_templates()["current"], "default-2");
    let guide = folder.join("書き方.txt");
    assert!(fs::read_to_string(&guide).unwrap().contains("{{title}}"));
    // 説明のファイルは、使えないファイルとして出さない
    assert_eq!(app.get_templates()["rejected"], json!([]));

    // 自分のものは、そのファイルを示すだけ
    fs::remove_file(&guide).unwrap();
    let own = json!({"name": "default-2", "own": true});
    assert_eq!(app.edit_template_html(&own)["created"], false);
    assert!(guide.exists());
    assert_eq!(
        env.host.with(|st| st.revealed_files.clone()),
        [s(&file), s(&file)]
    );

    // 直すと印が変わる。書き間違えて一覧から外れても、ファイルを示せる
    let stamp = app.get_templates()["stamp"].clone();
    assert_eq!(app.template_files_stamp()["stamp"], stamp);
    fs::write(&file, "<html>").unwrap();
    assert_ne!(app.template_files_stamp()["stamp"], stamp);
    assert_eq!(app.get_templates()["rejected"][0]["name"], "default-2.html");
    assert_eq!(app.edit_template_html(&own)["opened"], true);
    // 使えないファイルの名前は、コピーの名前に使わない
    let again = app.edit_template_html(&json!({"name": "default", "own": false}));
    assert_eq!(again["name"], "default-3");
    assert_eq!(fs::read_to_string(&file).unwrap(), "<html>");

    // フォルダを開けなくても、コピーはできている
    env.host.with(|st| st.fail_open_folder = true);
    let made = app.edit_template_html(&json!({"name": "emo-dark", "own": false}));
    assert_eq!(made["opened"], false);
    assert!(folder.join("emo-dark-2.html").exists());
}

#[test]
fn template_file_is_picked_and_every_sample_renders() {
    let env = Env::new();
    let app = &env.app;
    assert_eq!(app.pick_template_file()["reason"], "cancelled");
    let file = env.root.join("パーティー.html");
    fs::write(&file, answer("A")).unwrap();
    env.host.with(|st| st.open_choice = Some(s(&file)));
    let picked = app.pick_template_file();
    assert_eq!(picked["name"], "パーティー");
    assert_eq!(picked["text"], answer("A"));
    fs::write(&file, [0x82, 0xa0]).unwrap();
    assert_eq!(app.pick_template_file()["reason"], "not_utf8");
    fs::write(&file, " ".repeat(1024 * 1024 + 1)).unwrap();
    assert_eq!(app.pick_template_file()["reason"], "too_large");
    fs::remove_file(&file).unwrap();
    assert_eq!(app.pick_template_file()["reason"], "read_failed");

    let listed = app.get_templates();
    let names: Vec<Value> = listed["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["names"].as_array().unwrap().clone())
        .collect();
    assert!(names.len() >= 19);
    for name in names {
        let shown = app.show_template(&name);
        assert_eq!(shown["ok"], true, "{name}");
        assert_eq!(shown["own"], false, "{name}");
    }
}

#[test]
fn template_manager_opens_on_the_template_asked_for() {
    let env = Env::new();
    let app = &env.app;
    assert_eq!(app.manage_template(&json!("emo-dark"))["ok"], true);
    assert_eq!(app.get_templates()["focus"], "emo-dark");
    // 選ぶのは 1 回だけ
    assert_eq!(app.get_templates()["focus"], Value::Null);
    app.manage_template(&json!("ない"));
    assert_eq!(app.get_templates()["focus"], Value::Null);
    env.host.with(|s| s.open_templates_fails = true);
    assert_eq!(app.open_template_manager()["reason"], "open_failed");
    // 閉じたときに戻す先として、どのウィンドウから開いたかを渡す
    assert_eq!(
        env.host.with(|s| s.templates_from.clone()),
        [WindowKind::Preview, WindowKind::Preview, WindowKind::Main]
    );
}

// ---- 更新 ----

#[test]
fn update_is_downloaded_then_shown_and_applied() {
    let env = Env::new();
    // 新しい版がない（配布用のインストールでないときも同じ）
    env.app.check_update();
    assert_eq!(env.app.get_status()["update"], Value::Null);
    assert_eq!(env.host.with(|s| s.update_calls.clone()), ["find"]);
    assert_eq!(
        env.app.apply_update(),
        json!({"ok": false, "reason": "update_not_ready"})
    );
    assert_eq!(env.host.with(|s| s.update_calls.clone()), ["find"]);

    // 見つかったらダウンロードまで済ませ、準備ができたことを出す
    env.host.with(|s| {
        s.update_version = Some("0.4.0".to_string());
        s.update_calls.clear();
    });
    env.app.check_update();
    assert_eq!(
        env.app.get_status()["update"],
        json!({"version": "0.4.0", "ready": true})
    );
    assert_eq!(
        env.host.with(|s| s.update_calls.clone()),
        ["find", "download"]
    );
    assert_eq!(
        env.app.dispatch(WindowKind::Main, "apply_update", &[]),
        Some(json!({"ok": true}))
    );
    // 始められなかったときは理由だけを返す
    env.host.with(|s| s.fail_apply = true);
    assert_eq!(
        env.app.apply_update(),
        json!({"ok": false, "reason": "update_failed"})
    );
    // セトリ画像の窓からは呼べない
    assert_eq!(
        env.app.dispatch(WindowKind::Preview, "apply_update", &[]),
        None
    );
}

#[test]
fn newer_update_replaces_the_downloaded_one() {
    let env = Env::new();
    env.host
        .with(|s| s.update_version = Some("0.4.0".to_string()));
    env.app.check_update();
    // 同じ版は、ダウンロードし直さない
    env.host.with(|s| s.update_calls.clear());
    assert!(env.app.check_update());
    assert_eq!(env.host.with(|s| s.update_calls.clone()), ["find"]);
    // さらに新しい版は、ダウンロードが済むまで前の版を出したままにする
    env.host.with(|s| {
        s.update_version = Some("0.4.1".to_string());
        s.fail_download = true;
    });
    env.app.check_update();
    assert_eq!(
        env.app.get_status()["update"],
        json!({"version": "0.4.0", "ready": true})
    );
    env.host.with(|s| s.fail_download = false);
    env.app.check_update();
    assert_eq!(
        env.app.get_status()["update"],
        json!({"version": "0.4.1", "ready": true})
    );
}

#[test]
fn failed_update_download_is_not_shown() {
    let env = Env::new();
    env.host.with(|s| {
        s.update_version = Some("0.4.0".to_string());
        s.fail_download = true;
    });
    env.app.check_update();
    assert_eq!(env.app.get_status()["update"], Value::Null);
    assert_eq!(
        env.app.apply_update(),
        json!({"ok": false, "reason": "update_not_ready"})
    );
    assert_eq!(
        env.host.with(|s| s.update_calls.clone()),
        ["find", "download"]
    );
}

// ---- 直した内容を消す前の確認、終了、制作者のリンク ----

#[test]
fn unsaved_edits_are_confirmed_before_they_are_lost() {
    let p = PreviewEnv::new();
    p.open();
    p.set_open(true);
    let app = p.app();
    let discards = || p.env.host.with(|s| std::mem::take(&mut s.discards));

    // 直していなければ尋ねずに開き直す
    assert!(!app.has_unsaved_edits());
    assert_eq!(app.open_preview(&p.ids(), &json!({}))["ok"], true);
    assert!(discards().is_empty());

    // 直したら尋ね、やめたら内容を残す
    let edit = json!({"index": 0, "field": "title", "value": "直した曲名"});
    assert_eq!(app.edit_preview(&edit)["ok"], true);
    assert!(app.has_unsaved_edits());
    let serials = p.env.host.with(|s| s.preview_serials.len());
    assert_eq!(
        app.open_preview(&p.ids(), &json!({})),
        json!({"ok": false, "reason": "cancelled"})
    );
    assert_eq!(discards(), [(WindowKind::Main, Discard::ReopenPreview)]);
    assert_eq!(p.env.host.with(|s| s.preview_serials.len()), serials);
    assert!(app.has_unsaved_edits());

    // 更新して再起動するときも同じ
    p.env
        .host
        .with(|s| s.update_version = Some("0.4.0".to_string()));
    app.check_update();
    assert_eq!(app.apply_update()["reason"], "cancelled");
    assert_eq!(discards(), [(WindowKind::Main, Discard::Update)]);
    assert!(!p.env.host.with(|s| s.update_calls.contains(&"apply")));

    // ウィンドウを閉じた後は、残っていないのと同じ
    p.set_open(false);
    assert!(!app.has_unsaved_edits());
    p.set_open(true);

    // よければ開き直し、直した内容は消える
    p.env.host.with(|s| s.discard_choice = true);
    assert_eq!(app.open_preview(&p.ids(), &json!({}))["ok"], true);
    assert_eq!(discards().len(), 1);
    assert!(!app.has_unsaved_edits());
}

#[test]
fn typing_in_the_edit_table_counts_as_unsaved() {
    let p = PreviewEnv::new();
    let typing = |value: Value| {
        p.app()
            .dispatch(WindowKind::Preview, "set_preview_typing", &[value])
            .unwrap()
    };
    assert_eq!(typing(json!(true))["reason"], "no_preview");
    p.open();
    p.set_open(true);
    assert_eq!(typing(json!("yes"))["reason"], "bad_request");
    assert!(!p.app().has_unsaved_edits());
    assert_eq!(typing(json!(true)), json!({"ok": true}));
    assert!(p.app().has_unsaved_edits());
    assert_eq!(typing(json!(false)), json!({"ok": true}));
    assert!(!p.app().has_unsaved_edits());
    // 編集をすべて戻したら、残っていない
    p.app()
        .edit_preview(&json!({"index": 0, "field": "title", "value": "直した曲名"}));
    assert!(p.app().has_unsaved_edits());
    p.app().edit_preview(&json!({"reset": true}));
    assert!(!p.app().has_unsaved_edits());
}

#[test]
fn quit_closes_the_main_window() {
    let env = Env::new();
    assert_eq!(
        env.app.dispatch(WindowKind::Main, "quit", &[]),
        Some(json!({"ok": true}))
    );
    assert_eq!(env.host.with(|s| s.quits), 1);
    assert_eq!(env.app.dispatch(WindowKind::Preview, "quit", &[]), None);
}

#[test]
fn open_link_takes_only_a_kind() {
    let env = Env::new();
    let open = |kind: Value| {
        env.app
            .dispatch(WindowKind::Main, "open_link", &[kind])
            .unwrap()
    };
    for (kind, url) in mixliner_lib::app::LINKS {
        assert_eq!(open(json!(kind)), json!({"ok": true}));
        assert_eq!(env.host.with(|s| s.opened_urls.pop()), Some(*url));
    }
    // URL やパスをそのまま渡しても開かない
    for bad in [
        json!("https://tokage-lab.com/"),
        json!("C:\\Windows"),
        json!(""),
        json!(0),
        Value::Null,
    ] {
        assert_eq!(open(bad)["reason"], "bad_request");
    }
    assert!(env.host.with(|s| s.opened_urls.is_empty()));
    env.host.with(|s| s.fail_open_url = true);
    assert_eq!(open(json!("x"))["reason"], "link_failed");
}

// ---- ロック ----

#[test]
fn host_calls_do_not_hold_application_locks() {
    let p = PreviewEnv::new();
    let weak: Weak<Application> = Arc::downgrade(&p.env.app);
    let hook_calls = Arc::new(AtomicUsize::new(0));
    let counter = hook_calls.clone();
    let hook: Hook = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        if let Some(app) = weak.upgrade() {
            // ホストの中から、状態を使う関数と DB の読み取りを呼んでも固まらない
            app.get_settings();
            app.get_status();
            app.list_sessions();
            app.get_preview(&json!({}));
            app.update_preview_layout(&json!({}));
        }
    });
    *p.env.host.hook.lock().unwrap() = Some(hook);
    p.env.host.set_save_choice(Some(&p.env.root.join("locked")));
    p.set_open(true);
    let ids = p.ids();
    assert_eq!(
        p.app().copy_export(&json!("csv"), &ids, &json!({}))["ok"],
        true
    );
    assert_eq!(
        p.app().save_export(&json!("csv"), &ids, &json!({}))["ok"],
        true
    );
    assert_eq!(p.app().open_preview(&ids, &json!({}))["ok"], true);
    assert_eq!(p.app().save_preview_image(&clip_args())["ok"], true);
    assert_eq!(p.app().copy_preview_image(&clip_args())["ok"], true);
    assert_eq!(p.app().save_preview_html(&json!({}))["ok"], true);
    assert_eq!(p.app().open_templates_folder()["ok"], true);
    assert_eq!(p.app().manage_template(&json!("default"))["ok"], true);
    let prompt = json!({"name": "default"});
    assert_eq!(p.app().copy_template_prompt(&prompt)["ok"], true);
    assert_eq!(p.app().edit_template_html(&prompt)["ok"], true);
    assert_eq!(p.app().pick_template_file()["reason"], "cancelled");
    p.env
        .host
        .with(|s| s.update_version = Some("0.4.0".to_string()));
    p.app().check_update();
    assert_eq!(p.app().apply_update()["ok"], true);
    assert!(hook_calls.load(Ordering::SeqCst) >= 11);
}

#[test]
fn unreadable_settings_are_not_overwritten_by_auto_save() {
    let p = PreviewEnv::new();
    let path = p.env.ud.join("settings.json");
    // フォルダは読めない設定ファイルの代わり
    fs::create_dir_all(&path).unwrap();
    let app = p.env.restart();
    assert_eq!(
        app.get_status()["settingsNotice"],
        json!({"kind": "unreadable"})
    );
    first_session_tracks(&app);
    let opened = app.open_preview(&p.ids(), &json!({"template": "rekordbox"}));
    assert_eq!(opened["ok"], true, "{opened}");
    let result = app.update_preview_layout(&json!({"columnWidths": {"title": 420}}));
    assert_eq!(result["ok"], true, "{result}");
    // 自動の保存は何も書かない
    assert!(path.is_dir());
    // 設定の画面の保存は行う（書けるようになったら、以後の自動の保存も書く）
    fs::remove_dir_all(&path).unwrap();
    assert_eq!(app.set_settings(&json!({"djName": "a"}))["ok"], true);
    app.update_preview_layout(&json!({"columnWidths": {"title": 430}}));
    let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["djName"], "a");
    assert_eq!(saved["previewLayouts"]["default"]["widths"]["title"], 430);
}

#[test]
fn broken_settings_are_recovered_and_reported() {
    let p = PreviewEnv::new();
    let path = p.env.ud.join("settings.json");
    fs::create_dir_all(&p.env.ud).unwrap();
    fs::write(&path, b"{ broken").unwrap();
    let app = p.env.restart();
    let notice = app.get_status()["settingsNotice"].clone();
    assert_eq!(notice["kind"], "recovered");
    let backup = notice["backup"].as_str().unwrap();
    assert_eq!(fs::read(p.env.ud.join(backup)).unwrap(), b"{ broken");
    assert!(!path.exists());
}

// ---- テンプレートの名前、保存の成否、使えないテンプレート ----

fn read_saved_settings(ud: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(ud.join("settings.json")).unwrap()).unwrap()
}

#[test]
fn japanese_user_template_layout_is_saved_and_restored() {
    let p = PreviewEnv::new();
    let folder = p.env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("マイセトリ.html"), bundled_default()).unwrap();
    fs::write(folder.join("my set.v2.html"), bundled_default()).unwrap();
    p.open();
    let app = p.app();
    let data = app.get_preview(&json!({"template": "マイセトリ"}));
    assert_eq!(data["template"], "マイセトリ", "{data}");
    assert_eq!(data["saved"], true);
    let result = app.update_preview_layout(&json!({
        "columnWidths": {"title": 410}
    }));
    assert_eq!(result["saved"], true, "{result}");
    let data = app.get_preview(&json!({"template": "my set.v2", "hiddenColumns": ["album"]}));
    assert_eq!(data["template"], "my set.v2");
    assert_eq!(data["saved"], true);

    let saved = read_saved_settings(&p.env.ud);
    assert_eq!(saved["previewTemplate"], "my set.v2");
    assert_eq!(
        saved["previewLayouts"]["マイセトリ"],
        json!({"hidden": null, "widths": {"title": 410}})
    );
    assert_eq!(
        saved["previewLayouts"]["my set.v2"]["hidden"],
        json!(["album"])
    );

    // 作り直したアプリでも残る
    let again = p.env.restart();
    first_session_tracks(&again);
    again.open_preview(&p.ids(), &json!({}));
    let restored = again.get_preview(&json!({}));
    assert_eq!(restored["template"], "my set.v2");
    assert_eq!(hidden_ids(&restored), set_of(&["album"]));
    let restored = again.get_preview(&json!({"template": "マイセトリ"}));
    assert_eq!(restored["columnWidths"], json!({"title": 410}));
}

/// 指定した名前のテンプレートの設定で上限まで埋まった設定ファイルを置く
fn write_full_layouts(ud: &Path, names: &[String]) {
    fs::create_dir_all(ud).unwrap();
    let mut layouts = serde_json::Map::new();
    for name in names {
        layouts.insert(
            name.clone(),
            json!({"hidden": null, "widths": {}, "keyNotation": "alphanumeric"}),
        );
    }
    let text = serde_json::to_string(&json!({ "previewLayouts": layouts })).unwrap();
    fs::write(ud.join("settings.json"), text).unwrap();
}

#[test]
fn layout_limit_drops_layouts_of_missing_templates_first() {
    let p = PreviewEnv::new();
    let gone: Vec<String> = (0..50).map(|i| format!("gone{i}")).collect();
    write_full_layouts(&p.env.ud, &gone);
    let app = p.env.restart();
    first_session_tracks(&app);
    assert_eq!(app.open_preview(&p.ids(), &json!({}))["ok"], true);
    app.get_preview(&json!({"template": "rekordbox"}));
    let result = app.update_preview_layout(&json!({"columnWidths": {"title": 420}}));
    assert_eq!(result["saved"], true, "{result}");
    let saved = read_saved_settings(&p.env.ud);
    let layouts = saved["previewLayouts"].as_object().unwrap();
    assert_eq!(layouts.len(), 50);
    assert_eq!(layouts["rekordbox"]["widths"], json!({"title": 420}));
    // 古いものから 1 件だけ捨てる
    assert!(!layouts.contains_key("gone0"));
    assert!(layouts.contains_key("gone1"));
    assert!(layouts.contains_key("gone49"));
}

#[test]
fn layout_limit_keeps_existing_templates_and_reports_not_saved() {
    let p = PreviewEnv::new();
    let folder = p.env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    let names: Vec<String> = (0..50).map(|i| format!("t{i}")).collect();
    for name in &names {
        fs::write(folder.join(format!("{name}.html")), bundled_default()).unwrap();
    }
    write_full_layouts(&p.env.ud, &names);
    let app = p.env.restart();
    first_session_tracks(&app);
    assert_eq!(app.open_preview(&p.ids(), &json!({}))["ok"], true);
    app.get_preview(&json!({"template": "rekordbox"}));
    // 今あるテンプレートの分は捨てないので、新しいものは入らず、保存できなかったと返す
    let result = app.update_preview_layout(&json!({"columnWidths": {"title": 420}}));
    assert_eq!(result["ok"], true);
    assert_eq!(result["saved"], false, "{result}");
    let saved = read_saved_settings(&p.env.ud);
    let layouts = saved["previewLayouts"].as_object().unwrap();
    assert_eq!(layouts.len(), 50);
    assert!(!layouts.contains_key("rekordbox"));
    assert!(names.iter().all(|name| layouts.contains_key(name)));
}

#[test]
fn unreadable_settings_report_not_saved() {
    let p = PreviewEnv::new();
    let path = p.env.ud.join("settings.json");
    // フォルダは読めない設定ファイルの代わり
    fs::create_dir_all(&path).unwrap();
    let app = p.env.restart();
    first_session_tracks(&app);
    assert_eq!(app.open_preview(&p.ids(), &json!({}))["ok"], true);
    // 何も保存しない呼び出しは true
    assert_eq!(app.get_preview(&json!({}))["saved"], true);
    // テンプレートの選択は書かない
    let data = app.get_preview(&json!({"template": "rekordbox"}));
    assert_eq!(data["ok"], true);
    assert_eq!(data["saved"], false, "{data}");
    let result = app.update_preview_layout(&json!({"columnWidths": {"title": 420}}));
    assert_eq!(result["ok"], true);
    assert_eq!(result["saved"], false, "{result}");
    assert!(path.is_dir());
}

#[test]
fn missing_template_falls_back_with_a_warning() {
    let env = Env::new();
    let tracks = first_session_tracks(&env.app);
    let ids = ids_json(&ids_of(&tracks[..2]));
    let result = env.app.copy_export(&json!("html"), &ids, &json!({}));
    assert_eq!(result["warnings"], json!([]), "{result}");
    let expected_text = env.host.last_copied();
    env.app.set_settings(&json!({"htmlTemplate": "not-there"}));
    let result = env.app.copy_export(&json!("html"), &ids, &json!({}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        result["warnings"],
        json!(["テンプレート「not-there」が見つからないため、default で書き出しました。"])
    );
    // 出力そのものは default のもの（先頭の行が同じ）
    assert_eq!(
        env.host.last_copied().lines().next(),
        expected_text.lines().next()
    );

    // セトリ画像も、保存済みのテンプレートが無ければ default にして知らせる
    let p = PreviewEnv::new();
    fs::create_dir_all(&p.env.ud).unwrap();
    fs::write(
        p.env.ud.join("settings.json"),
        r#"{"previewTemplate": "消したテンプレート"}"#,
    )
    .unwrap();
    let app = p.env.restart();
    first_session_tracks(&app);
    assert_eq!(app.open_preview(&p.ids(), &json!({}))["ok"], true);
    let data = app.get_preview(&json!({}));
    assert_eq!(data["template"], "default");
    assert!(
        data["warnings"].as_array().unwrap().contains(&json!(
            "テンプレート「消したテンプレート」が見つからないため、default で表示しています。"
        )),
        "{data}"
    );
}

#[test]
fn rejected_user_templates_are_reported_with_reasons() {
    let p = PreviewEnv::new();
    let folder = p.env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    let bundled = bundled_default();
    fs::write(folder.join("good.html"), &bundled).unwrap();
    fs::write(folder.join("broken.html"), "<p>no tracks block</p>").unwrap();
    // cp932 の「曲」。UTF-8 として読めない
    fs::write(
        folder.join("sjis.html"),
        b"<!--tracks-->\x8b\xc8<!--/tracks-->",
    )
    .unwrap();
    let big = format!("{bundled}{}", " ".repeat(1024 * 1024));
    fs::write(folder.join("big.html"), big).unwrap();
    fs::write(folder.join(" lead.html"), &bundled).unwrap();
    let long = format!("{}.html", "a".repeat(65));
    fs::write(folder.join(&long), &bundled).unwrap();
    // フォルダは出さない
    fs::create_dir(folder.join("dir.html")).unwrap();

    let reasons = |value: &Value| -> Vec<(String, String)> {
        value["rejectedTemplates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    str_of(r, "name").to_string(),
                    str_of(r, "reason").to_string(),
                )
            })
            .collect()
    };
    let expected: Vec<(String, String)> = vec![
        (" lead.html".into(), "名前に使えない文字がある".into()),
        (long.clone(), "名前が長すぎる（64 文字まで）".into()),
        ("big.html".into(), "1 MiB を超えている".into()),
        (
            "broken.html".into(),
            "形式が違う：テンプレートには <!--tracks-->...<!--/tracks--> が 1 つだけ必要です"
                .into(),
        ),
        ("sjis.html".into(), "UTF-8 ではない".into()),
    ];
    let settings = p.app().get_settings();
    assert_eq!(reasons(&settings), expected);
    let names = settings["templates"].as_array().unwrap();
    assert!(names.contains(&json!("good")));
    assert!(!names.contains(&json!(" lead")));

    // 2 回目（覚えた結果）も同じ。セトリ画像の側にも出る
    p.open();
    let data = p.app().get_preview(&json!({}));
    assert_eq!(reasons(&data), expected);

    // 直したら一覧に移る
    fs::write(folder.join("broken.html"), format!("{bundled}\n")).unwrap();
    let after = reasons(&p.app().get_settings());
    assert!(!after.iter().any(|(name, _)| name == "broken.html"));
    assert_eq!(after.len(), 4);

    // 何もなければ空
    let env = Env::new();
    assert_eq!(env.app.get_settings()["rejectedTemplates"], json!([]));
}

// ---- セトリ編集・画像化の編集、年月の一覧、キー表記の設定 ----

fn edit_rows(result: &Value) -> Vec<Value> {
    assert_eq!(result["ok"], true, "{result}");
    result["tracks"].as_array().unwrap().clone()
}

#[test]
fn preview_gallery_uses_sample_tracks_without_switching_templates() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    app.get_preview(&json!({"template": "default", "title": "本番用"}));
    app.edit_preview(&json!({"index": 0, "field": "title", "value": "編集後の曲名"}));
    let sample = app
        .dispatch(WindowKind::Preview, "show_template", &[json!("emo-dark")])
        .unwrap();
    assert_eq!(sample["ok"], true);
    assert_eq!(sample["name"], "emo-dark");
    let html = str_of(&sample, "html");
    assert!(html.contains("Sample Night"));
    assert!(!html.contains("編集後の曲名"));
    let after = app.get_preview(&json!({}));
    assert_eq!(after["template"], "default");
    assert_eq!(after["title"], "本番用");
    assert_eq!(after["canUndo"], true);
    assert!(str_of(&after, "html").contains("編集後の曲名"));
}

#[test]
fn preview_history_restores_text_lead_shifts_reset_and_exports() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let edit = |options: Value| app.edit_preview(&options);
    let original = app.get_preview(&json!({}));
    assert_eq!(original["canUndo"], false);
    assert_eq!(original["canRedo"], false);
    let text = edit(json!({"index": 1, "field": "title", "value": "修正曲"}));
    let lead = edit(json!({"index": 0, "offset": "0:10"}));
    let shift = edit(json!({"index": 2, "offset": "-30"}));
    assert_eq!(shift["tracks"][3]["offset"], "19:40");
    let reset = edit(json!({"reset": true}));
    assert_eq!(reset["tracks"], original["tracks"]);
    assert_eq!(reset["edited"], false);
    assert_eq!(reset["canUndo"], true);
    assert_eq!(reset["canRedo"], false);
    let copy = || {
        assert_eq!(app.copy_preview_export(&json!("youtube"))["ok"], true);
        p.env.host.last_copied()
    };
    let unedited = copy();
    for previous in [&shift, &lead, &text, &original] {
        let result = edit(json!({"undo": true}));
        assert_eq!(edit_rows(&result), edit_rows(previous));
        assert_eq!(result["canUndo"], previous["canUndo"]);
        assert_eq!(result["canRedo"], true);
        if previous == &shift {
            let exported = copy();
            assert!(exported.starts_with("0:00 Intro\n0:10 "));
            assert!(exported.contains("修正曲"));
            assert!(exported.contains("19:40 "));
        }
    }
    assert_eq!(copy(), unedited);
    assert_eq!(edit(json!({"undo": true}))["canUndo"], false);
    for next in [&text, &lead, &shift, &reset] {
        assert_eq!(edit_rows(&edit(json!({"redo": true}))), edit_rows(next));
    }
    assert_eq!(app.get_preview(&json!({}))["canRedo"], false);
    assert_eq!(copy(), unedited);
}

#[test]
fn preview_history_only_branches_on_a_changed_value() {
    let p = PreviewEnv::new();
    p.open();
    let edit = |options: Value| p.app().edit_preview(&options);
    let text = json!({"index": 0, "field": "title", "value": "変更"});
    edit(text.clone());
    edit(json!({"index": 1, "offset": "+10"}));
    edit(json!({"undo": true}));
    assert_eq!(
        edit(json!({"undo": true, "redo": true}))["reason"],
        "bad_request"
    );
    assert_eq!(
        edit(json!({"index": 1, "field": "bpm", "value": "a"}))["reason"],
        "bad_value"
    );
    assert_eq!(edit(text)["canRedo"], true);
    let changed = edit(json!({"index": 1, "offset": "+20"}));
    assert_eq!(changed["canRedo"], false);
    assert_eq!(edit_rows(&edit(json!({"redo": true}))), edit_rows(&changed));
    edit(json!({"undo": true}));
    assert_eq!(edit(json!({"undo": true}))["edited"], false);
}

#[test]
fn preview_history_keeps_the_last_hundred_operations() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    for n in 1..=101 {
        let result =
            app.edit_preview(&json!({"index": 0, "field": "title", "value": n.to_string()}));
        assert_eq!(result["canUndo"], true);
    }
    for _ in 0..100 {
        app.edit_preview(&json!({"undo": true}));
    }
    let data = app.get_preview(&json!({}));
    assert_eq!(data["tracks"][0]["values"]["title"], "1");
    assert_eq!(data["canUndo"], false);
    assert_eq!(data["canRedo"], true);
}

#[test]
fn preview_text_edit_reaches_image_and_exports() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let rows = edit_rows(&app.get_preview(&json!({})));
    assert_eq!(rows.len(), p.tracks.len());
    assert_eq!(rows[0]["isBase"], true);
    assert_eq!(rows[0]["offset"], "0:00");
    let original_title = rows[0]["values"]["title"].as_str().unwrap().to_string();

    let rows = edit_rows(
        &app.edit_preview(&json!({"index": 0, "field": "title", "value": "  直した曲名  "})),
    );
    assert_eq!(rows[0]["values"]["title"], "直した曲名");
    assert_eq!(rows[0]["edited"], json!(["title"]));
    let data = app.get_preview(&json!({}));
    assert_eq!(data["edited"], true);
    assert!(str_of(&data, "html").contains("直した曲名"));
    // テキストの形式にも反映される（DB は変えない）
    assert_eq!(app.copy_preview_export(&json!("mixcloud_cue"))["ok"], true);
    assert!(p.env.host.last_copied().contains("直した曲名"));
    // 元の値に戻すと、編集の印が消える
    let rows = edit_rows(
        &app.edit_preview(&json!({"index": 0, "field": "title", "value": original_title})),
    );
    assert_eq!(rows[0]["edited"], json!([]));
    // 不正な項目、範囲外、数でない BPM
    let reason = |options: Value| app.edit_preview(&options)["reason"].clone();
    assert_eq!(
        reason(json!({"index": 0, "field": "rowid", "value": "x"})),
        "bad_request"
    );
    assert_eq!(
        reason(json!({"index": 99, "field": "title", "value": "x"})),
        "bad_request"
    );
    assert_eq!(
        reason(json!({"index": 0, "field": "bpm", "value": "fast"})),
        "bad_value"
    );
    assert_eq!(reason(json!("x")), "bad_request");
    // 一覧を読み直しても DB の曲名は元のまま
    let listed = first_session_tracks(app);
    assert_eq!(listed[0]["title"], original_title);
}

#[test]
fn preview_offset_edit_shifts_following_tracks() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let before = edit_rows(&app.get_preview(&json!({})));
    let offsets = |rows: &[Value]| -> Vec<String> {
        rows.iter()
            .map(|row| row["offset"].as_str().unwrap().to_string())
            .collect()
    };
    // 3 曲目（15:00）を 12:00 にすると、後ろの曲もすべて 3 分早まる
    assert_eq!(before[2]["offset"], "15:00");
    let after = edit_rows(&app.edit_preview(&json!({"index": 2, "offset": "12:00"})));
    assert_eq!(after[2]["offset"], "12:00");
    assert_eq!(after[3]["offset"], "17:00");
    assert_eq!(after[1]["offset"], before[1]["offset"]);
    assert_eq!(after[3]["shifted"], true);
    assert_eq!(after[1]["shifted"], false);
    let last = after.len() - 1;
    assert_ne!(after[last]["offset"], before[last]["offset"]);

    // 書き出しにも反映される。JSON の end_utc は次の曲の編集後の開始時刻
    assert_eq!(app.copy_preview_export(&json!("json"))["ok"], true);
    let exported: Value = serde_json::from_str(&p.env.host.last_copied()).unwrap();
    let tracks = exported["tracks"].as_array().unwrap();
    assert_eq!(tracks[1]["end_utc"], tracks[2]["start_utc"]);
    assert_eq!(app.copy_preview_export(&json!("youtube"))["ok"], true);
    assert!(p.env.host.last_copied().contains("12:00 "));

    // 前の曲より前、0:00 より前、読めない経過は断る
    let reason = |options: Value| app.edit_preview(&options)["reason"].clone();
    assert_eq!(reason(json!({"index": 2, "offset": "4:00"})), "bad_offset");
    assert_eq!(reason(json!({"index": 0, "offset": "-0:10"})), "bad_offset");
    assert_eq!(reason(json!({"index": 2, "offset": "1:2"})), "bad_offset");
    assert_eq!(reason(json!({"index": 2, "offset": 720})), "bad_offset");

    // すべて戻す
    let reset = edit_rows(&app.edit_preview(&json!({"reset": true})));
    assert_eq!(offsets(&reset), offsets(&before));
    assert_eq!(app.get_preview(&json!({}))["edited"], false);
}

#[test]
fn preview_first_track_can_start_after_zero() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    let before = edit_rows(&app.get_preview(&json!({})));
    assert_eq!(before[0]["offsetEditable"], true);
    // 1 曲目を 0:10 にすると、後ろの曲の経過も 10 秒遅れる。開始時刻は変わらない
    let after = edit_rows(&app.edit_preview(&json!({"index": 0, "offset": "0:10"})));
    assert_eq!(after[0]["offset"], "0:10");
    assert_eq!(after[2]["offset"], "15:10");
    for (row, old) in after.iter().zip(&before) {
        assert_eq!(row["clock"], old["clock"]);
        assert_eq!(row["offsetChanged"], true);
        assert_eq!(row["shifted"], false);
    }
    let data = app.get_preview(&json!({}));
    assert_eq!(data["edited"], true);
    assert!(str_of(&data, "html").contains("15:10"));

    // どの形式の経過にも入る
    let copied = |format: &str| {
        assert_eq!(app.copy_preview_export(&json!(format))["ok"], true);
        p.env.host.last_copied()
    };
    // YouTube と CUE は 0:00 から始める決まりなので、0:00 の行を足す
    assert!(copied("youtube").starts_with("0:00 Intro\n0:10 "));
    assert!(copied("mixcloud_cue").contains("INDEX 00 00:00:00\n\t\tINDEX 01 00:10:00"));
    let exported: Value = serde_json::from_str(&copied("json")).unwrap();
    assert_eq!(exported["tracks"][0]["offset_sec"], 10.0);

    // 0:00 に戻すと、編集が無くなる
    let back = edit_rows(&app.edit_preview(&json!({"index": 0, "offset": "0:00"})));
    assert_eq!(back, before);
    assert_eq!(app.get_preview(&json!({}))["edited"], false);
}

#[test]
fn preview_edits_are_dropped_when_reopened() {
    let p = PreviewEnv::new();
    p.open();
    let app = p.app();
    app.edit_preview(&json!({"index": 1, "field": "artist", "value": "別名"}));
    assert_eq!(app.get_preview(&json!({}))["edited"], true);
    p.open();
    let data = app.get_preview(&json!({}));
    assert_eq!(data["edited"], false);
    assert_eq!(data["canUndo"], false);
    assert_eq!(data["canRedo"], false);
    assert_ne!(data["tracks"][1]["values"]["artist"], "別名");
}

#[test]
fn preview_text_exports_and_dj_name() {
    let p = PreviewEnv::new();
    assert_eq!(
        p.app().copy_preview_export(&json!("csv"))["reason"],
        "no_preview"
    );
    p.open();
    p.set_open(true);
    let app = p.app();
    let data = app.get_preview(&json!({}));
    let formats: Vec<&str> = data["formats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|format| format["id"].as_str().unwrap())
        .collect();
    assert_eq!(formats, ["youtube", "mixcloud_cue", "csv", "json"]);
    // HTML は save_preview_html で書き出す
    assert_eq!(
        app.copy_preview_export(&json!("html"))["reason"],
        "bad_format"
    );
    assert_eq!(
        app.copy_preview_export(&json!("nope"))["reason"],
        "bad_format"
    );
    // DJ 名はこの画面で決めたものを使う
    let data = app.get_preview(&json!({"djName": "  DJ Preview  "}));
    assert_eq!(data["djName"], "DJ Preview");
    app.copy_preview_export(&json!("json"));
    let exported: Value = serde_json::from_str(&p.env.host.last_copied()).unwrap();
    assert_eq!(exported["meta"]["dj_name"], "DJ Preview");
    // 保存
    let out = p.env.root.join("out.cue");
    p.env.host.set_save_choice(Some(&out));
    let saved = app.save_preview_export(&json!("mixcloud_cue"));
    assert_eq!(saved["ok"], true, "{saved}");
    assert!(fs::read_to_string(&out).unwrap().contains("TRACK 01"));
}

#[test]
fn month_query_uses_start_time() {
    let env = Env::new();
    let ids = |result: Value| -> Vec<String> {
        assert_eq!(result["ok"], true, "{result}");
        result["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| str_of(t, "id").to_string())
            .collect()
    };
    // hist-01 は 2026-10-31 15:00 UTC に記録され、開始（15 秒前）は日本時間の 10/31 23:59:45
    let october = ids(env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-10"})));
    assert_eq!(october, ["hist-01"]);
    let november = ids(env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-11"})));
    assert!(!november.contains(&"hist-01".to_string()));
    assert!(november.contains(&"hist-02".to_string()));
    assert!(november.contains(&"hist2-01".to_string()));
    assert!(ids(env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-09"})))
    .is_empty());
    for bad in [
        json!("2026-13"),
        json!("2026-1"),
        json!("x"),
        json!(null),
        json!(202611),
    ] {
        assert_eq!(
            env.app.list_tracks(&json!({"kind": "month", "month": bad}))["reason"],
            "bad_range",
            "{bad}"
        );
    }
}

#[test]
fn theme_setting_is_applied_when_it_changes() {
    let env = Env::new();
    let themes = || env.host.with(|s| s.themes.clone());
    assert_eq!(env.app.theme(), ThemeChoice::System);
    assert_eq!(env.app.get_status()["theme"], "system");
    env.app.set_settings(&json!({"djName": "DJ"}));
    // メニューからはテーマだけを渡す。ほかの設定は変わらない
    let result = env.app.set_settings(&json!({"theme": "dark"}));
    assert_eq!(result["settings"]["theme"], "dark");
    assert_eq!(result["settings"]["djName"], "DJ");
    assert_eq!(env.app.get_status()["theme"], "dark");
    assert_eq!(env.app.theme(), ThemeChoice::Dark);
    assert_eq!(themes(), [ThemeChoice::Dark]);
    // 同じ値、ほかの項目、知らない値では、ウィンドウに触れない
    env.app.set_settings(&json!({"theme": "dark"}));
    env.app.set_settings(&json!({"djName": "x"}));
    env.app.set_settings(&json!({"theme": "blue"}));
    assert_eq!(themes(), [ThemeChoice::Dark]);
    env.app.set_settings(&json!({"theme": "system"}));
    assert_eq!(themes(), [ThemeChoice::Dark, ThemeChoice::System]);
}

#[test]
fn key_notation_setting_applies_to_list_and_setlist() {
    let p = PreviewEnv::new();
    let app = p.app();
    let key_of = |title: &str| -> Value {
        first_session_tracks(app)
            .into_iter()
            .find(|t| t["title"] == title)
            .unwrap()["key"]
            .clone()
    };
    let long_title = "Fixture Track With A Very Long Title (Original Mix)";
    // 既定は数字（DB の値は Em）
    assert_eq!(
        app.get_settings()["settings"]["keyNotation"],
        "alphanumeric"
    );
    assert_eq!(key_of(long_title), "9A");
    let result = app.set_settings(&json!({"keyNotation": "classic"}));
    assert_eq!(result["settings"]["keyNotation"], "classic");
    assert_eq!(key_of(long_title), "Em");
    // セトリにも効く
    p.open();
    let html = app.get_preview(&json!({"template": "rekordbox"}));
    assert!(str_of(&html, "html").contains(">Em<") || str_of(&html, "html").contains("Em</"));
    // 不正な値は変えない
    app.set_settings(&json!({"keyNotation": "raw"}));
    assert_eq!(app.get_settings()["settings"]["keyNotation"], "classic");
    let saved: Value =
        serde_json::from_str(&fs::read_to_string(p.env.ud.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["keyNotation"], "classic");
}

#[test]
fn shift_inputs() {
    assert_eq!(parse_shift("+0:30"), Some(30));
    assert_eq!(parse_shift(" -15 "), Some(-15));
    assert_eq!(parse_shift("＋1:00"), Some(60));
    assert_eq!(parse_shift("−0:05"), Some(-5));
    assert_eq!(parse_shift("+1:02:03"), Some(3723));
    for bad in [
        "", "0:30", "30", "+", "+0", "+0:00", "+1:60", "+a", "+12345", "++5",
    ] {
        assert_eq!(parse_shift(bad), None, "{bad:?}");
    }
}

#[test]
fn elapsed_and_month_inputs() {
    assert_eq!(parse_elapsed("0:00"), Some(0));
    assert_eq!(parse_elapsed(" 12:05 "), Some(725));
    assert_eq!(parse_elapsed("75:30"), Some(4530));
    assert_eq!(parse_elapsed("1:02:03"), Some(3723));
    for bad in [
        "",
        "5",
        "1:2",
        "1:60",
        "1:5:00",
        "1:60:00",
        "a:00",
        "-1:00",
        "1:00:00:00",
        "１:00",
    ] {
        assert_eq!(parse_elapsed(bad), None, "{bad:?}");
    }
    let (start, end) = parse_month(&json!("2026-12"), "Asia/Tokyo").unwrap();
    assert_eq!(start.to_rfc3339(), "2026-11-30T15:00:00+00:00");
    assert_eq!(end.to_rfc3339(), "2026-12-31T15:00:00+00:00");
    for bad in [
        json!("2026-00"),
        json!("2026-13"),
        json!("26-11"),
        json!("2026/11"),
        json!(null),
    ] {
        assert!(parse_month(&bad, "Asia/Tokyo").is_none(), "{bad}");
    }
}

// ---- データ一式の書き出し ----

fn read_bundle(folder: &Path) -> Value {
    let text = fs::read_to_string(folder.join(mixliner_lib::app::BUNDLE_DATA_FILE)).unwrap();
    assert!(text.ends_with('\n'));
    serde_json::from_str(&text).unwrap()
}

#[test]
fn export_bundle_writes_month_with_artwork() {
    let env = Env::new();
    let out = env.root.join("out");
    fs::create_dir(&out).unwrap();
    env.host.with(|state| state.folder_choice = Some(s(&out)));
    let query = json!({"kind": "month", "month": "2026-11"});
    let listed = env.app.list_tracks(&query);
    let listed_ids = ids_of(listed["tracks"].as_array().unwrap());
    let result = env.app.export_bundle(&query);
    assert_eq!(result["ok"], true, "{result}");
    let folder = PathBuf::from(str_of(&result, "path"));
    assert_eq!(folder, out.join("mixliner-data_2026-11"));
    let data = read_bundle(&folder);
    assert_eq!(data["format"], mixliner_lib::app::BUNDLE_FORMAT);
    assert_eq!(data["format_version"], mixliner_lib::app::BUNDLE_VERSION);
    assert_eq!(data["meta"]["played_time_sec"], 15);
    assert_eq!(data["meta"]["time_zone"], "Asia/Tokyo");
    assert_eq!(
        data["meta"]["scope"],
        json!({"kind": "month", "month": "2026-11"})
    );
    let tracks = data["tracks"].as_array().unwrap();
    // 一覧と同じ曲が、同じ順で入る
    let bundle_ids: Vec<String> = tracks
        .iter()
        .map(|t| str_of(t, "song_history_id").to_string())
        .collect();
    assert_eq!(bundle_ids, listed_ids);
    assert_eq!(result["count"], tracks.len());
    // 曲が入っている履歴だけが sessions に入る
    let session_ids: HashSet<Option<&str>> = data["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["history_id"].as_str())
        .collect();
    let track_sessions: HashSet<Option<&str>> =
        tracks.iter().map(|t| t["history_id"].as_str()).collect();
    assert_eq!(session_ids, track_sessions);
    // アートワークは、同じ画像を 1 つのファイルにして artwork/ に置く
    let with_art: Vec<&str> = tracks
        .iter()
        .filter_map(|t| t["artwork"].as_str())
        .collect();
    assert!(!with_art.is_empty());
    let unique: HashSet<&str> = with_art.iter().copied().collect();
    assert_eq!(result["artworkCount"], unique.len());
    for relative in &unique {
        assert!(
            relative.starts_with("artwork/") && relative.ends_with(".png"),
            "{relative}"
        );
        assert!(folder.join(relative).is_file(), "{relative}");
    }
    assert_eq!(
        file_names(&folder.join(mixliner_lib::app::BUNDLE_ARTWORK_DIR)).len(),
        unique.len()
    );
    // share の外や、無い画像は入れずに知らせる
    assert_eq!(result["warnings"].as_array().unwrap().len(), 1, "{result}");
    // 鍵と、元の画像のパスは書かない
    let text = fs::read_to_string(folder.join(mixliner_lib::app::BUNDLE_DATA_FILE)).unwrap();
    assert!(!text.contains("PIONEER") && !text.contains("image_path"));
    // 次の保存先の初期のフォルダは、選んだフォルダ
    let second = env.app.export_bundle(&query);
    assert_eq!(
        env.host.with(|s| s.folder_calls.clone()),
        ["".to_string(), s(&out)]
    );
    // 同じ名前があれば番号を付ける（上書きしない）
    assert_eq!(
        PathBuf::from(str_of(&second, "path")),
        out.join("mixliner-data_2026-11_2")
    );
}

#[test]
fn export_bundle_writes_session_and_keeps_listed_tracks() {
    let env = Env::new();
    let out = env.root.join("out");
    fs::create_dir(&out).unwrap();
    env.host.with(|state| state.folder_choice = Some(s(&out)));
    let tracks = first_session_tracks(&env.app);
    let listed_ids = ids_of(&tracks);
    let sessions = env.app.list_sessions();
    for session in sessions["sessions"].as_array().unwrap() {
        let result = env
            .app
            .export_bundle(&json!({"kind": "session", "key": session["key"]}));
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["count"], session["count"]);
        let folder = PathBuf::from(str_of(&result, "path"));
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("mixliner-data_20"), "{name}");
        let data = read_bundle(&folder);
        assert_eq!(data["meta"]["scope"]["kind"], "session");
        assert_eq!(data["sessions"].as_array().unwrap().len(), 1);
        let first = &data["tracks"][0];
        for key in [
            "rowid",
            "created_at_utc",
            "start_utc",
            "title",
            "label",
            "bpm",
            "length_seconds",
            "rating",
            "comment",
            "my_tags",
            "date_added",
            "encrypted_fields",
            "artwork",
        ] {
            assert!(first.get(key).is_some(), "{key}");
        }
    }
    // 書き出しは、一覧に出している曲（選択の元）を変えない
    let copied = env
        .app
        .copy_export(&json!("csv"), &ids_json(&listed_ids), &json!({}));
    assert_eq!(copied["ok"], true, "{copied}");
}

#[test]
fn export_bundle_failures() {
    let env = Env::new();
    let out = env.root.join("out");
    fs::create_dir(&out).unwrap();
    let month = json!({"kind": "month", "month": "2026-11"});
    // フォルダを選ばなければ何も作らない
    assert_eq!(env.app.export_bundle(&month)["reason"], "cancelled");
    assert!(file_names(&out).is_empty());
    env.host.with(|state| state.folder_choice = Some(s(&out)));
    // 曲の無い月は、フォルダを尋ねる前に断る
    let before = env.host.with(|s| s.folder_calls.len());
    assert_eq!(
        env.app
            .export_bundle(&json!({"kind": "month", "month": "2026-09"}))["reason"],
        "no_tracks"
    );
    assert_eq!(env.host.with(|s| s.folder_calls.len()), before);
    for bad in [
        json!(null),
        json!({"kind": "range", "from": "2026-11-01T00:00", "to": "2026-11-02T00:00"}),
        json!({"kind": "session"}),
        json!({"kind": "x"}),
    ] {
        assert_eq!(
            env.app.export_bundle(&bad)["reason"],
            "bad_request",
            "{bad}"
        );
    }
    assert_eq!(
        env.app
            .export_bundle(&json!({"kind": "month", "month": "x"}))["reason"],
        "bad_range"
    );
    // 無いフォルダには書けない
    env.host
        .with(|state| state.folder_choice = Some(s(&out.join("missing"))));
    assert_eq!(env.app.export_bundle(&month)["reason"], "write_failed");
    assert!(file_names(&out).is_empty());
    // メインの画面からだけ呼べる
    assert!(env
        .app
        .dispatch(
            WindowKind::Preview,
            "export_bundle",
            std::slice::from_ref(&month)
        )
        .is_none());
}

// ---- データ一式の読み込み ----

/// 月を書き出して、そのフォルダを返す
fn export_month(env: &Env, month: &str) -> PathBuf {
    let out = env.root.join("out");
    fs::create_dir_all(&out).unwrap();
    env.host.with(|state| state.folder_choice = Some(s(&out)));
    let result = env
        .app
        .export_bundle(&json!({"kind": "month", "month": month}));
    assert_eq!(result["ok"], true, "{result}");
    PathBuf::from(str_of(&result, "path"))
}

fn import(env: &Env, folder: &Path) -> Value {
    env.host.with(|state| state.folder_choice = Some(s(folder)));
    env.app.import_bundle()
}

/// 一覧の行から、比べる項目だけを取り出す
fn listed_rows(result: &Value) -> Vec<Value> {
    result["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            json!([
                t["id"],
                t["startMs"],
                t["clock"],
                t["title"],
                t["artist"],
                t["bpm"],
                t["key"],
                t["gapSec"],
                t["lengthSec"]
            ])
        })
        .collect()
}

#[test]
fn imported_bundle_lists_the_same_sessions_and_tracks() {
    let env = Env::new();
    let month = json!({"kind": "month", "month": "2026-11"});
    let from_db = env.app.list_tracks(&month);
    let db_sessions = env.app.list_sessions();
    let folder = export_month(&env, "2026-11");

    let result = import(&env, &folder);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["name"], "mixliner-data_2026-11");
    assert_eq!(result["month"], "2026-11");
    assert_eq!(result["count"], from_db["tracks"].as_array().unwrap().len());
    let status = env.app.get_status();
    assert_eq!(status["bundle"]["name"], "mixliner-data_2026-11");
    assert_eq!(status["playedTime"]["seconds"], 15);
    // フォルダのパスは画面に渡さない
    let bundle_text = status["bundle"].to_string();
    assert!(!bundle_text.contains(":\\\\"), "{bundle_text}");

    // 履歴は、書き出した月に曲がある履歴だけ。中身は DB と同じ
    let sessions = env.app.list_sessions();
    assert_eq!(sessions["ok"], true, "{sessions}");
    let imported_keys: Vec<&Value> = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| &session["key"])
        .collect();
    assert!(!imported_keys.is_empty());
    for session in sessions["sessions"].as_array().unwrap() {
        let original = db_sessions["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["key"] == session["key"])
            .unwrap_or_else(|| panic!("{session}"));
        assert_eq!(session["label"], original["label"]);
        // 曲は読み込んだものだけを数える
        let listed = env
            .app
            .list_tracks(&json!({"kind": "session", "key": session["key"]}));
        assert_eq!(
            session["count"],
            listed["tracks"].as_array().unwrap().len(),
            "{session}"
        );
    }
    // 月の一覧は DB と同じ（時刻、間隔、表示の値）
    let from_bundle = env.app.list_tracks(&month);
    assert_eq!(from_bundle["ok"], true, "{from_bundle}");
    assert_eq!(listed_rows(&from_bundle), listed_rows(&from_db));
    // 範囲の外の月は空
    let other = env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-09"}));
    assert_eq!(other["tracks"], json!([]));

    // 戻ると DB の一覧
    assert_eq!(env.app.open_history(&Value::Null)["ok"], true);
    assert_eq!(env.app.get_status()["bundle"], Value::Null);
    assert_eq!(env.app.list_sessions(), db_sessions);
}

#[test]
fn imported_bundle_keeps_played_time_and_exports_with_artwork() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    let original = read_bundle(&folder);
    assert_eq!(import(&env, &folder)["ok"], true);
    let month = json!({"kind": "month", "month": "2026-11"});
    let before = env.app.list_tracks(&month);
    // この PC の再生時間設定を変えても、読み込んだデータの開始時刻は変わらない
    env.app.set_settings(&json!({"playedTimeOverride": 0}));
    assert_eq!(env.app.get_status()["playedTime"]["seconds"], 15);
    let after = env.app.list_tracks(&month);
    assert_eq!(listed_rows(&after), listed_rows(&before));
    let ids = ids_of(after["tracks"].as_array().unwrap());

    // CSV は書き出したときの再生時間設定で作る
    let copied = env
        .app
        .copy_export(&json!("csv"), &ids_json(&ids), &json!({}));
    assert_eq!(copied["ok"], true, "{copied}");
    let records = csv_records(&env.host.last_copied());
    assert_eq!(records.len(), ids.len());
    assert!(
        records.iter().all(|r| r["played_time_sec"] == "15"),
        "{records:?}"
    );

    // HTML セトリも、書き出したときの再生時間設定
    let out = env.root.join("html");
    fs::create_dir(&out).unwrap();
    env.host.set_save_choice(Some(&out.join("s.html")));
    let saved = env
        .app
        .save_export(&json!("html"), &ids_json(&ids), &json!({}));
    assert_eq!(saved["ok"], true, "{saved}");
    let html = fs::read_to_string(out.join("s.html")).unwrap();
    assert!(html.contains(r#"name="mixliner:played-time" content="15""#));

    // セトリ編集・画像化も、読み込んだデータの値で出す。アートワークは読み込んだフォルダの画像
    assert_eq!(
        env.app.open_preview(&ids_json(&ids), &json!({}))["ok"],
        true
    );
    env.host.with(|state| state.preview_open = true);
    let preview = env
        .app
        .get_preview(&json!({"template": "rekordbox", "hiddenColumns": []}));
    assert_eq!(preview["ok"], true, "{preview}");
    assert!(str_of(&preview, "html").contains("data:image/png;base64,"));
    let first_row = &preview["tracks"][0];
    let first_listed = &after["tracks"][0];
    assert_eq!(first_row["clock"], first_listed["clock"], "{first_row}");

    // 読み込んだデータから、もう一度書き出せる（曲の項目は同じ）
    let again = env.app.export_bundle(&month);
    assert_eq!(again["ok"], true, "{again}");
    let copy = read_bundle(&PathBuf::from(str_of(&again, "path")));
    assert_eq!(copy["tracks"], original["tracks"]);
    // 追加日は書き出し→取り込み→書き出しで残る
    let dates: Vec<&str> = copy["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["date_added"].as_str())
        .collect();
    assert!(dates.contains(&"2026-10-30"), "{dates:?}");
    assert_eq!(copy["meta"]["played_time_sec"], 15);
    assert_eq!(again["artworkCount"], original_artwork_count(&original));

    // 読み込みをやめても、開いているセトリ編集・画像化は読み込んだデータのまま
    env.app.open_history(&Value::Null);
    let preview = env.app.get_preview(&json!({}));
    assert_eq!(preview["tracks"][0]["clock"], first_listed["clock"]);
    // 一覧を読み直すまでは、選択の元も読み込んだデータのまま
    let copied = env
        .app
        .copy_export(&json!("csv"), &ids_json(&ids), &json!({}));
    assert_eq!(copied["ok"], true, "{copied}");
    let records = csv_records(&env.host.last_copied());
    assert!(records.iter().all(|r| r["played_time_sec"] == "15"));
}

fn original_artwork_count(data: &Value) -> usize {
    data["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["artwork"].as_str())
        .collect::<HashSet<_>>()
        .len()
}

#[test]
fn imported_bundle_uses_its_dj_name() {
    let env = Env::new();
    env.app.set_settings(&json!({"djName": "Club PC"}));
    let folder = export_month(&env, "2026-11");
    env.app.set_settings(&json!({"djName": ""}));
    assert_eq!(import(&env, &folder)["ok"], true);
    assert_eq!(env.app.get_status()["bundle"]["djName"], "Club PC");
    let listed = env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-11"}));
    let ids = ids_of(listed["tracks"].as_array().unwrap());
    // djName を渡さなければ、書き出したときの DJ 名
    let copied = env
        .app
        .copy_export(&json!("json"), &ids_json(&ids), &json!({}));
    assert_eq!(copied["ok"], true, "{copied}");
    let data: Value = serde_json::from_str(&env.host.last_copied()).unwrap();
    assert_eq!(data["meta"]["dj_name"], "Club PC");
    // 渡せばその名前
    env.app
        .copy_export(&json!("json"), &ids_json(&ids), &json!({"djName": "Home"}));
    let data: Value = serde_json::from_str(&env.host.last_copied()).unwrap();
    assert_eq!(data["meta"]["dj_name"], "Home");
}

/// 前の名前（rekordbox Setlist Recorder）で書き出したデータ一式も取り込める
#[test]
fn bundle_exported_under_the_old_name_can_be_imported() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    let path = folder.join("data.json");
    let mut data: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let count = data["tracks"].as_array().unwrap().len();
    data["format"] = json!("rekordbox-setlist-recorder-data");
    data["meta"]["tool"] = json!("rekordbox-setlist-recorder");
    fs::write(&path, data.to_string()).unwrap();
    assert_eq!(import(&env, &folder)["ok"], true);
    let listed = env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-11"}));
    assert_eq!(listed["tracks"].as_array().unwrap().len(), count);
}

#[test]
fn import_bundle_failures_keep_the_db_view() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    let text = fs::read_to_string(folder.join(mixliner_lib::app::BUNDLE_DATA_FILE)).unwrap();
    let db_sessions = env.app.list_sessions();
    // 選ばなければ何もしない
    env.host.with(|state| state.folder_choice = None);
    assert_eq!(env.app.import_bundle()["reason"], "cancelled");
    // data.json の無いフォルダ（書き出したフォルダの親を選んだ）
    assert_eq!(
        import(&env, &env.root.join("out"))["reason"],
        "bundle_missing"
    );

    let write_case = |name: &str, body: &str| -> PathBuf {
        let dir = env.root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(mixliner_lib::app::BUNDLE_DATA_FILE), body).unwrap();
        dir
    };
    let mut data: Value = serde_json::from_str(&text).unwrap();
    let cases: Vec<(&str, String, &str)> = vec![
        ("broken", "{".to_string(), "bundle_invalid"),
        (
            "other",
            json!({"format": "x", "format_version": 1}).to_string(),
            "bundle_invalid",
        ),
        (
            "newer",
            {
                let mut d = data.clone();
                d["format_version"] = json!(mixliner_lib::app::BUNDLE_VERSION + 1);
                d.to_string()
            },
            "bundle_too_new",
        ),
        (
            "no-played",
            {
                let mut d = data.clone();
                d["meta"]["played_time_sec"] = json!("15");
                d.to_string()
            },
            "bundle_invalid",
        ),
        (
            "empty",
            {
                let mut d = data.clone();
                d["tracks"] = json!([]);
                d.to_string()
            },
            "no_tracks",
        ),
    ];
    for (name, body, reason) in &cases {
        let dir = write_case(name, body);
        assert_eq!(import(&env, &dir)["reason"], *reason, "{name}");
    }
    let invalid = env.root.join("sjis");
    fs::create_dir_all(&invalid).unwrap();
    fs::write(
        invalid.join(mixliner_lib::app::BUNDLE_DATA_FILE),
        [0x82, 0xa0],
    )
    .unwrap();
    assert_eq!(import(&env, &invalid)["reason"], "bundle_invalid");
    // 失敗しても DB の一覧のまま
    assert_eq!(env.app.get_status()["bundle"], Value::Null);
    assert_eq!(env.app.list_sessions(), db_sessions);

    // ID か時刻の読めない曲、重なる ID は除いて知らせる
    let tracks = data["tracks"].as_array_mut().unwrap();
    let count = tracks.len();
    let duplicate = tracks[0].clone();
    tracks[1]["created_at_utc"] = json!("yesterday");
    tracks[2]["song_history_id"] = json!(null);
    tracks.push(duplicate);
    // 型の違う項目は「無い」とみなす
    tracks[3]["bpm"] = json!("fast");
    tracks[3]["my_tags"] = json!("x");
    let dir = write_case("partial", &data.to_string());
    let result = import(&env, &dir);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["count"], count - 2);
    assert!(
        result["warnings"][0].as_str().unwrap().contains("3 曲"),
        "{result}"
    );
    // メインの画面からだけ呼べる
    for name in ["import_bundle", "open_history"] {
        assert!(env.app.dispatch(WindowKind::Preview, name, &[]).is_none());
    }
}

#[test]
fn imported_artwork_stays_inside_the_folder() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    let mut data = read_bundle(&folder);
    // フォルダの外を指す画像は読まない
    fs::write(env.root.join("outside.png"), PNG_BYTES).unwrap();
    for track in data["tracks"].as_array_mut().unwrap() {
        track["artwork"] = json!("../outside.png");
    }
    fs::write(
        folder.join(mixliner_lib::app::BUNDLE_DATA_FILE),
        data.to_string(),
    )
    .unwrap();
    assert_eq!(import(&env, &folder)["ok"], true);
    let listed = env
        .app
        .list_tracks(&json!({"kind": "month", "month": "2026-11"}));
    let ids = ids_of(listed["tracks"].as_array().unwrap());
    assert_eq!(
        env.app.open_preview(&ids_json(&ids), &json!({}))["ok"],
        true
    );
    env.host.with(|state| state.preview_open = true);
    let preview = env
        .app
        .get_preview(&json!({"template": "rekordbox", "hiddenColumns": []}));
    assert_eq!(preview["ok"], true, "{preview}");
    assert!(!str_of(&preview, "html").contains("data:image/png;base64,"));
}

// ---- 取り込んだデータ（userData/library） ----

fn library_ids(app: &Application) -> Vec<String> {
    let listed = app.list_library();
    assert_eq!(listed["ok"], true, "{listed}");
    listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| str_of(entry, "id").to_string())
        .collect()
}

#[test]
fn imported_bundle_is_kept_after_restart_and_source_removal() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    let original = fs::read(folder.join(mixliner_lib::app::BUNDLE_DATA_FILE)).unwrap();
    assert!(library_ids(&env.app).is_empty());
    let result = import(&env, &folder);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["existed"], false);
    let id = str_of(&result, "id").to_string();
    assert_eq!(id, "mixliner-data_2026-11");
    // data.json はそのまま、アートワークは曲が使うものだけを写す
    let stored = env.ud.join(mixliner_lib::app::LIBRARY_DIR).join(&id);
    assert_eq!(
        fs::read(stored.join(mixliner_lib::app::BUNDLE_DATA_FILE)).unwrap(),
        original
    );
    assert_eq!(
        file_names(&stored.join(mixliner_lib::app::BUNDLE_ARTWORK_DIR)),
        file_names(&folder.join(mixliner_lib::app::BUNDLE_ARTWORK_DIR))
    );
    let listed = env.app.list_library();
    let entry = &listed["entries"][0];
    assert_eq!(entry["id"], id.as_str());
    assert_eq!(entry["count"], result["count"]);
    assert_eq!(entry["month"], "2026-11");
    assert!(entry["importedAtMs"].as_i64().unwrap() > 0);
    // 一覧にはパスを出さない
    assert!(!listed.to_string().contains(":\\\\"), "{listed}");

    // 元のフォルダを消し、アプリを起動し直しても開ける
    fs::remove_dir_all(&folder).unwrap();
    let app = env.restart();
    assert_eq!(app.get_status()["bundle"], Value::Null);
    assert_eq!(library_ids(&app), std::slice::from_ref(&id));
    let opened = app.open_library(&json!(id));
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(opened["month"], "2026-11");
    assert_eq!(app.get_status()["bundle"]["id"], id.as_str());
    let listed = app.list_tracks(&json!({"kind": "month", "month": "2026-11"}));
    let ids = ids_of(listed["tracks"].as_array().unwrap());
    assert_eq!(ids.len(), result["count"].as_u64().unwrap() as usize);
    // アートワークは取り込んだフォルダから読む
    env.host.with(|state| state.preview_open = true);
    assert_eq!(app.open_preview(&ids_json(&ids), &json!({}))["ok"], true);
    let preview = app.get_preview(&json!({"template": "rekordbox", "hiddenColumns": []}));
    assert!(str_of(&preview, "html").contains("data:image/png;base64,"));
}

#[test]
fn same_bundle_is_not_imported_twice() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    let first = import(&env, &folder);
    assert_eq!(first["existed"], false);
    // 同じ中身なら、別の場所からでも写さずに、取り込み済みのものを開く
    let copy = env.root.join("copy").join("renamed");
    fs::create_dir_all(copy.join(mixliner_lib::app::BUNDLE_ARTWORK_DIR)).unwrap();
    fs::copy(
        folder.join(mixliner_lib::app::BUNDLE_DATA_FILE),
        copy.join(mixliner_lib::app::BUNDLE_DATA_FILE),
    )
    .unwrap();
    env.app.open_history(&Value::Null);
    let second = import(&env, &copy);
    assert_eq!(second["ok"], true, "{second}");
    assert_eq!(second["existed"], true);
    assert_eq!(second["id"], first["id"]);
    assert_eq!(env.app.get_status()["bundle"]["id"], first["id"]);
    assert_eq!(library_ids(&env.app).len(), 1);
    // 中身が違えば、同じ名前でも番号を付けて別に取り込む
    env.app.open_history(&Value::Null);
    let other = env
        .app
        .export_bundle(&json!({"kind": "month", "month": "2026-10"}));
    assert_eq!(other["ok"], true, "{other}");
    let renamed = env.root.join("out2").join("mixliner-data_2026-11");
    fs::create_dir_all(renamed.parent().unwrap()).unwrap();
    fs::rename(str_of(&other, "path"), &renamed).unwrap();
    let third = import(&env, &renamed);
    assert_eq!(third["ok"], true, "{third}");
    assert_eq!(third["id"], "mixliner-data_2026-11_2");
    assert_eq!(library_ids(&env.app).len(), 2);
}

#[test]
fn interrupted_import_leaves_nothing_listed_and_is_cleaned_up() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    // 前の取り込みが途中で終わったときの残り（data.json まで書いてあっても、名前を変える前なら一覧に出ない）
    let library = env.ud.join(mixliner_lib::app::LIBRARY_DIR);
    let partial = library.join(".importing-mixliner-data_2026-11");
    fs::create_dir_all(partial.join(mixliner_lib::app::BUNDLE_ARTWORK_DIR)).unwrap();
    fs::copy(
        folder.join(mixliner_lib::app::BUNDLE_DATA_FILE),
        partial.join(mixliner_lib::app::BUNDLE_DATA_FILE),
    )
    .unwrap();
    fs::write(
        partial
            .join(mixliner_lib::app::BUNDLE_ARTWORK_DIR)
            .join("x.jpg"),
        b"x",
    )
    .unwrap();
    assert!(library_ids(&env.app).is_empty());
    assert_eq!(env.app.get_status()["importing"], Value::Null);

    // 次の取り込みの前に消し、同じ名前で取り込む
    let imported = import(&env, &folder);
    assert_eq!(imported["ok"], true, "{imported}");
    assert_eq!(imported["existed"], false);
    assert_eq!(imported["id"], "mixliner-data_2026-11");
    assert!(!partial.exists());
    let names: Vec<String> = fs::read_dir(&library)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["mixliner-data_2026-11"]);
    // 写したアートワークは、元のフォルダと同じ数
    let data: Value = serde_json::from_slice(
        &fs::read(folder.join(mixliner_lib::app::BUNDLE_DATA_FILE)).unwrap(),
    )
    .unwrap();
    let copied = fs::read_dir(
        library
            .join("mixliner-data_2026-11")
            .join(mixliner_lib::app::BUNDLE_ARTWORK_DIR),
    )
    .unwrap()
    .count();
    assert!(copied > 0);
    assert_eq!(copied, original_artwork_count(&data));
    // 終えたら進み具合は消える
    assert_eq!(env.app.get_status()["importing"], Value::Null);
}

#[test]
fn delete_library_removes_the_folder_and_returns_to_the_db() {
    let env = Env::new();
    let db_sessions = env.app.list_sessions();
    let folder = export_month(&env, "2026-11");
    let id = str_of(&import(&env, &folder), "id").to_string();
    // 出している取り込んだデータを消すと、DB の一覧に戻る
    let deleted = env.app.delete_library(&json!(id));
    assert_eq!(deleted, json!({"ok": true, "switched": true}));
    assert!(!env
        .ud
        .join(mixliner_lib::app::LIBRARY_DIR)
        .join(&id)
        .exists());
    assert!(library_ids(&env.app).is_empty());
    assert_eq!(env.app.get_status()["bundle"], Value::Null);
    assert_eq!(env.app.list_sessions(), db_sessions);
    // 知らない ID、library の外を指す ID は断る
    for bad in [
        json!(id),
        json!(".."),
        json!("../ud"),
        json!(null),
        json!(1),
    ] {
        assert_eq!(
            env.app.open_library(&bad)["reason"],
            "library_missing",
            "{bad}"
        );
        assert_eq!(
            env.app.delete_library(&bad)["reason"],
            "library_missing",
            "{bad}"
        );
    }
    assert!(env.ud.exists());
    // 出していないものを消しても、出しているものは変えない
    let first = str_of(&import(&env, &folder), "id").to_string();
    env.app.open_history(&Value::Null);
    let other = env
        .app
        .export_bundle(&json!({"kind": "month", "month": "2026-10"}));
    let second = str_of(&import(&env, Path::new(str_of(&other, "path"))), "id").to_string();
    assert_eq!(
        env.app.delete_library(&json!(first)),
        json!({"ok": true, "switched": false})
    );
    assert_eq!(env.app.get_status()["bundle"]["id"], second.as_str());
    // メインの画面からだけ呼べる
    for name in ["list_library", "open_library", "delete_library"] {
        assert!(env.app.dispatch(WindowKind::Preview, name, &[]).is_none());
    }
}

#[test]
fn broken_library_folders_are_not_listed() {
    let env = Env::new();
    let library = env.ud.join(mixliner_lib::app::LIBRARY_DIR);
    // 途中で止まった取り込み（data.json が無い）、壊れた data.json、隠しフォルダは出さない
    fs::create_dir_all(library.join("partial")).unwrap();
    fs::create_dir_all(library.join("broken")).unwrap();
    fs::write(
        library
            .join("broken")
            .join(mixliner_lib::app::BUNDLE_DATA_FILE),
        "{",
    )
    .unwrap();
    let folder = export_month(&env, "2026-11");
    fs::create_dir_all(library.join(".hidden")).unwrap();
    fs::copy(
        folder.join(mixliner_lib::app::BUNDLE_DATA_FILE),
        library
            .join(".hidden")
            .join(mixliner_lib::app::BUNDLE_DATA_FILE),
    )
    .unwrap();
    assert!(library_ids(&env.app).is_empty());
    assert_eq!(
        env.app.open_library(&json!("broken"))["reason"],
        "library_missing"
    );
}

#[test]
fn preview_templates_are_grouped_by_the_meta() {
    let p = PreviewEnv::new();
    p.open();
    let folder = p.env.ud.join("templates");
    fs::create_dir_all(&folder).unwrap();
    let body = "<!--tracks-->{{title}}<!--/tracks-->";
    let grouped = |group: &str| format!("<meta name=\"mixliner:group\" content=\"{group}\">{body}");
    fs::write(folder.join("mine.html"), body).unwrap();
    fs::write(folder.join("party.html"), grouped("Party")).unwrap();
    fs::write(folder.join("swing-mine.html"), grouped("Electro Swing")).unwrap();
    // 同梱のものと同じ名前で、見出しを書いていない
    fs::write(folder.join("flyer.html"), body).unwrap();

    let data = p.app().get_preview(&json!({}));
    assert_eq!(data["ok"], true, "{data}");
    let groups: Vec<(String, Vec<String>)> = data["templateGroups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            let names = group["names"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| name.as_str().unwrap().to_string())
                .collect();
            (group["label"].as_str().unwrap().to_string(), names)
        })
        .collect();
    // 自分のもの、自分で書いた独自の見出し、同梱のもの（決めた順）の順
    let labels: Vec<&str> = groups.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "自分のテンプレート",
            "Party",
            "基本",
            "印刷物",
            "エモ",
            "Electro Swing",
            "Kawaii Future",
            "ハウス / ディスコ",
            "テクノ",
            "ドラムンベース / ジャングル",
            "ヒップホップ / R&B",
            "シティポップ / フューチャーファンク",
            "ハードコア / トランス",
            "アニソン / ボカロ"
        ]
    );
    let names_of = |label: &str| -> Vec<&str> {
        let (_, names) = groups.iter().find(|(l, _)| l == label).unwrap();
        names.iter().map(String::as_str).collect()
    };
    assert_eq!(
        names_of("基本"),
        ["default", "harmonic", "playlist", "rekordbox"]
    );
    assert_eq!(names_of("印刷物"), ["cassette", "liner", "receipt"]);
    assert_eq!(names_of("エモ"), ["emo-dark", "emo-light"]);
    assert_eq!(
        names_of("Electro Swing"),
        [
            "swing-dancecard",
            "swing-deco",
            "swing-marquee",
            "swing-playbill",
            "swing-shellac",
            "swing-speakeasy"
        ]
    );
    assert_eq!(
        names_of("Kawaii Future"),
        ["kawaii-magical", "kawaii-profile", "kawaii-sticker"]
    );
    assert_eq!(names_of("Party"), ["party"]);
    // 同梱と同じ見出しを書いたもの（swing-mine）も、自分のものにまとめる
    assert_eq!(
        names_of("自分のテンプレート"),
        ["flyer", "mine", "swing-mine"]
    );
    // どの名前も、ちょうど 1 つの見出しに入る
    let mut all: Vec<&str> = groups
        .iter()
        .flat_map(|(_, names)| names.iter().map(String::as_str))
        .collect();
    all.sort_unstable();
    let flat: Vec<&str> = data["templates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert_eq!(all, flat);
}

// ---- Rewind（1 年のまとめ、よく掛けた曲） ----

fn ranking_entries(result: &Value) -> Vec<Value> {
    result["entries"].as_array().unwrap().clone()
}

#[test]
fn open_ranking_passes_a_new_serial_and_reports_failure() {
    let env = Env::new();
    assert_eq!(env.app.open_ranking(), json!({"ok": true}));
    assert_eq!(env.app.open_ranking(), json!({"ok": true}));
    assert_eq!(env.host.with(|st| st.ranking_serials.clone()), vec![1, 2]);
    // セトリ編集・画像化の番号とは別
    assert!(env.host.with(|st| st.preview_serials.is_empty()));
    // メインだけから呼べる
    assert!(env
        .app
        .dispatch(WindowKind::Ranking, "open_ranking", &[])
        .is_none());
    assert!(env
        .app
        .dispatch(WindowKind::Preview, "open_ranking", &[])
        .is_none());
    assert_eq!(
        env.app.dispatch(WindowKind::Main, "open_ranking", &[]),
        Some(json!({"ok": true}))
    );
    env.host.with(|st| st.open_ranking_fails = true);
    assert_eq!(env.app.open_ranking()["reason"], "open_failed");
}

/// 年末年始に振り返る年。テストを走らせた日で変わる（年の決め方は crate::ranking の単体テスト）
fn season() -> Option<i32> {
    season_year(Utc::now(), "Asia/Tokyo")
}

#[test]
fn opening_rewind_in_the_season_is_remembered() {
    let env = Env::new();
    let status = |app: &Application| app.get_status()["rewind"].clone();
    let year = season();
    assert_eq!(status(&env.app), json!({"year": year, "seen": false}));
    // 開けなかったら、開いたことにしない
    env.host.with(|st| st.open_ranking_fails = true);
    env.app.open_ranking();
    assert_eq!(status(&env.app)["seen"], false);
    env.host.with(|st| st.open_ranking_fails = false);
    env.app.open_ranking();
    let seen = json!({"year": year, "seen": year.is_some()});
    assert_eq!(status(&env.app), seen);
    let saved = env.app.get_settings()["settings"]["rewindSeenYear"].clone();
    assert_eq!(saved, json!(year));
    // 起動し直しても覚えている
    assert_eq!(status(&env.restart()), seen);
}

#[test]
fn rewind_year_follows_the_saved_sources_instead_of_the_shown_history() {
    let env = Env::new();
    // rekordbox は 2025 年と 2026 年、Traktor は 2026 年だけ
    let rb = common::build_demo(&env.root.join("demo"));
    common::build_traktor(&env.root.join("ni"), "4.6.0", 10);
    let serato = common::build_serato(&env.root.join("serato"));
    let app = env.with_files(&rb, &serato, None);
    assert_eq!(app.get_status()["history"], "rekordbox");
    let years = |app: &Application| [2025, 2026].map(|year| app.has_rewind_year(year));
    let choose = |app: &Application, sources: Value| {
        let options = json!({"period": "recent", "sources": sources, "rememberSources": true});
        assert_eq!(app.get_ranking(&options)["saved"], true);
    };
    // 初めはすべて
    assert_eq!(years(&app), [true, true]);
    // 表示中の rekordbox に 2025 年の曲があっても、対象の Traktor に無ければ付けない
    choose(&app, json!(["traktor"]));
    assert_eq!(years(&app), [false, true]);
    // 表示中の Traktor に 2025 年の曲が無くても、対象の rekordbox にあれば付ける
    app.open_history(&json!("traktor"));
    assert_eq!(years(&app), [false, true]);
    choose(&app, json!(["rekordbox"]));
    assert_eq!(years(&app), [true, true]);

    let year = season().filter(|&year| app.has_rewind_year(year));
    assert_eq!(
        app.dispatch(WindowKind::Main, "get_rewind_year", &[]),
        Some(json!({"ok": true, "year": year}))
    );

    // 選んだソフトの 1 つが無くなると Rewind は集計できないので、残りに曲があっても付けない
    choose(&app, json!(["rekordbox", "traktor"]));
    assert_eq!(years(&app), [true, true]);
    fs::rename(env.root.join("ni"), env.root.join("moved")).unwrap();
    assert_eq!(years(&app), [false, false]);
}

#[test]
fn ranking_window_accepts_only_ranking_commands() {
    let env = Env::new();
    for name in RANKING_COMMANDS {
        assert!(!MAIN_COMMANDS.contains(name), "{name}");
        // 投稿文を扱う 2 つだけはセトリと共通。画像の撮影は別々の窓に限定する。
        let shared = matches!(*name, "open_share_composer" | "copy_share_text");
        assert_eq!(PREVIEW_COMMANDS.contains(name), shared, "{name}");
        assert!(
            env.app
                .dispatch(WindowKind::Main, name, &[json!({})])
                .is_none(),
            "{name} がメインから呼べる"
        );
        assert_eq!(
            env.app
                .dispatch(WindowKind::Preview, name, &[json!({})])
                .is_some(),
            shared,
            "{name} のセトリ編集からの呼び出し"
        );
    }
    for name in ["get_status", "list_tracks", "get_preview", "open_preview"] {
        assert!(
            env.app
                .dispatch(WindowKind::Ranking, name, &[json!({})])
                .is_none(),
            "{name}"
        );
    }
    let result = env
        .app
        .dispatch(
            WindowKind::Ranking,
            "get_ranking",
            &[json!({"period": "2026"})],
        )
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
}

#[test]
fn get_ranking_counts_sets_in_a_year() {
    let env = Env::new();
    let result = env.app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["years"], json!([2026]));
    assert_eq!(result["period"], "2026");
    assert_eq!(result["heading"], "2026 年によく掛けた曲");
    assert_eq!(result["periodLabel"], "2026/01/01〜2026/12/31");
    assert_eq!(result["source"], "rekordbox の履歴");
    assert_eq!(result["scene"], "night");
    assert_eq!(result["heatmap"], "day");
    assert_eq!(result["count"], 10);
    assert_eq!(result["counts"], json!([10, 20, 30]));
    assert!(result["warnings"].as_array().unwrap().is_empty());
    assert!(result.get("templates").is_none());
    assert!(result.get("html").is_none());
    let art = &result["art"];
    assert_eq!(art["end"], "2026-12-31");
    assert_eq!(art["weeks"].as_array().unwrap().len(), 52);
    let matrix = art["matrix"].as_array().unwrap();
    assert_eq!(matrix.len(), 9);
    let mut known = 0;
    for row in matrix {
        let cells = row.as_array().unwrap();
        assert_eq!(cells.len(), 12);
        known += cells.iter().map(|n| n.as_u64().unwrap()).sum::<u64>();
    }
    assert_eq!(art["known"], known);
    assert!(known > 0);
    assert_eq!(art["axes"].as_array().unwrap().len(), 9);
    assert_eq!(art["cuts"][0], 1);

    let entries = ranking_entries(&result);
    assert_eq!(result["trackCount"], entries.len());
    // 3 セットが 2 曲（同順位）、2 セットが 1 曲、あとは 1 セット
    let top: Vec<(i64, i64)> = entries
        .iter()
        .take(3)
        .map(|e| (e["rank"].as_i64().unwrap(), e["sets"].as_i64().unwrap()))
        .collect();
    assert_eq!(top, vec![(1, 3), (1, 3), (3, 2)]);
    assert!(entries[3..].iter().all(|e| e["sets"] == 1));
    for entry in &entries {
        assert!(entry["plays"].as_i64().unwrap() >= entry["sets"].as_i64().unwrap());
        assert_eq!(str_of(entry, "lastDate").len(), 10);
    }
    // 3 位は 2 セットの「夜明けのプラットフォーム」。追加日は rekordbox の値のまま出す
    let third = &entries[2];
    assert_eq!(third["title"], "夜明けのプラットフォーム (Extended Mix)");
    assert_eq!(third["dateAdded"], "2026-10-30");
    assert_eq!(third["key"], "8A");
    assert_eq!(third["bpm"], 132);
    // 期間の前に追加した曲も出す。NEW の印は持たない。追加日の形が違う曲は null
    let old = entries
        .iter()
        .find(|e| e["dateAdded"] == "2025-12-17")
        .expect("2025-12-17 の曲");
    assert!(old.get("isNew").is_none());
    assert!(entries.iter().any(|e| e["dateAdded"].is_null()));
    // セット数は、期間内の履歴の数（DAY1、DAY2、HistoryID なし、DB にない HistoryID の 4 つ）
    assert_eq!(result["setCount"], 4);
    // 表示のキーの表記は設定に従う
    env.app.set_settings(&json!({"keyNotation": "classic"}));
    let classic = env.app.get_ranking(&json!({"period": 2026}));
    assert_eq!(ranking_entries(&classic)[2]["key"], "Am");
    assert_eq!(classic["art"], result["art"]);
}

#[test]
fn get_ranking_returns_the_rewind_of_the_year() {
    let env = Env::new();
    let result = env.app.get_ranking(&json!({"period": "2026"}));
    let rewind = &result["rewind"];
    assert_eq!(rewind["heading"], "Rewind 2026");
    assert_eq!(rewind["calendar"]["first"], "2026-01-01");
    // 今日より後は出さない
    assert!(str_of(&rewind["calendar"], "last") <= "2026-12-31");
    let days = rewind["calendar"]["days"].as_array().unwrap();
    assert!(!days.is_empty());
    let dates: Vec<&str> = days.iter().map(|d| str_of(d, "date")).collect();
    assert!(dates.windows(2).all(|pair| pair[0] < pair[1]), "{dates:?}");
    let djs: i64 = days.iter().map(|d| d["djs"].as_i64().unwrap()).sum();
    assert_eq!(rewind["djs"], djs);
    assert!(djs > 0, "{rewind}");
    for day in days {
        assert!((1..=4).contains(&day["level"].as_i64().unwrap()), "{day}");
        assert_eq!(day["djs"] == 0, day["level"] == 1, "{day}");
        assert!(day["songs"].as_i64().unwrap() > 0);
    }
    assert!(rewind["songs"].as_i64().unwrap() >= result["trackCount"].as_i64().unwrap());
    assert!(rewind["previous"].is_null());
    assert!(!rewind["artists"].as_array().unwrap().is_empty());
    // ジャンルは rekordbox の欄が当てにならないので出さない
    assert!(rewind.get("genres").is_none());
    assert!(rewind["records"]["longest"]["time"].is_string());
    assert_eq!(rewind["records"]["month"]["year"], 2026);
    assert_eq!(rewind["career"]["djs"], rewind["djs"]);
    assert_eq!(rewind["career"]["years"].as_array().unwrap().len(), 1);

    // 履歴の無い年は、活動歴だけが残る
    let empty = env.app.get_ranking(&json!({"period": "2024"}));
    assert_eq!(empty["rewind"]["djs"], 0);
    assert_eq!(empty["rewind"]["calendar"]["days"], json!([]));
    assert_eq!(empty["rewind"]["calendar"]["last"], "2024-12-31");
    assert!(empty["rewind"]["records"]["longest"].is_null());
    assert_eq!(empty["rewind"]["career"], rewind["career"]);
    let recent = env.app.get_ranking(&json!({}));
    assert_eq!(recent["rewind"]["heading"], "Rewind 直近 1 年");
}

#[test]
fn open_ranking_day_shows_a_history_of_the_calendar() {
    let env = Env::new();
    assert_eq!(
        env.app.open_ranking_day(&json!("orphan"))["reason"],
        "no_ranking"
    );
    let result = env.app.get_ranking(&json!({"period": "2026"}));
    let days = result["rewind"]["calendar"]["days"].as_array().unwrap();
    let keys: Vec<String> = days.iter().map(|d| str_of(d, "key").to_string()).collect();
    for key in &keys {
        assert_eq!(env.app.open_ranking_day(&json!(key)), json!({"ok": true}));
    }
    assert_eq!(env.host.with(|st| st.shown_sessions.clone()), keys);
    // カレンダーに無い履歴、形の違うものは受けない
    for bad in [json!("h:nothing"), json!("DAY1"), json!(1), json!(null)] {
        assert_eq!(env.app.open_ranking_day(&bad)["reason"], "bad_request");
    }
    // 開くのは、メインの一覧にある履歴
    let listed = env.app.list_sessions();
    let listed: Vec<&str> = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| str_of(s, "key"))
        .collect();
    assert!(keys.iter().all(|key| listed.contains(&key.as_str())));
    env.host.with(|st| st.show_session_fails = true);
    assert_eq!(
        env.app.open_ranking_day(&json!(keys[0]))["reason"],
        "open_failed"
    );
}

#[test]
fn open_ranking_day_stops_when_the_main_window_shows_other_data() {
    let env = Env::new();
    let first_key = |result: &Value| result["rewind"]["calendar"]["days"][0]["key"].clone();
    let from_db = first_key(&env.app.get_ranking(&json!({"period": "2026"})));
    let folder = export_month(&env, "2026-11");
    assert_eq!(import(&env, &folder)["ok"], true);
    assert_eq!(
        env.app.open_ranking_day(&from_db)["reason"],
        "source_changed"
    );
    let imported = first_key(&env.app.get_ranking(&json!({"period": "2026"})));
    assert_eq!(env.app.open_ranking_day(&imported)["ok"], true);
    assert_eq!(env.app.open_history(&Value::Null)["ok"], true);
    assert_eq!(
        env.app.open_ranking_day(&imported)["reason"],
        "source_changed"
    );
    assert_eq!(env.host.with(|st| st.shown_sessions.len()), 1);
}

#[test]
fn get_ranking_period_options_and_empty_years() {
    let env = Env::new();
    // 履歴のない年は空。年の一覧は変わらない
    let empty = env.app.get_ranking(&json!({"period": "2024"}));
    assert_eq!(empty["ok"], true, "{empty}");
    assert_eq!(empty["period"], "2024");
    assert_eq!(empty["years"], json!([2026]));
    assert_eq!(empty["trackCount"], 0);
    assert_eq!(empty["setCount"], 0);
    assert_eq!(empty["entries"], json!([]));
    assert_eq!(empty["art"]["known"], 0);
    assert_eq!(empty["art"]["weeks"], json!(vec![0; 52]));
    // 読めない値は直近 1 年
    for options in [
        json!({}),
        json!(null),
        json!({"period": "recent"}),
        json!({"period": "20x6"}),
        json!({"period": "99999"}),
        json!({"period": 12}),
        json!({"period": true}),
    ] {
        let result = env.app.get_ranking(&options);
        assert_eq!(result["ok"], true, "{options}: {result}");
        assert_eq!(result["period"], "recent", "{options}");
        assert_eq!(result["heading"], "直近 1 年によく掛けた曲");
        assert_eq!(result["years"], json!([2026]));
        assert!(result["entries"].is_array());
    }
}

#[test]
fn get_ranking_chooses_the_first_period_by_the_season() {
    let env = Env::new();
    // 架空の DB の履歴は 2026 年だけ。年末年始でも、その年の履歴が無ければ直近 1 年
    let result = env.app.get_ranking(&json!({"period": "auto"}));
    assert_eq!(result["ok"], true, "{result}");
    let expected = if season() == Some(2026) {
        "2026"
    } else {
        "recent"
    };
    assert_eq!(result["period"], expected);
    let chosen = env.app.get_ranking(&json!({"period": expected}));
    assert_eq!(result["entries"], chosen["entries"]);
    assert_eq!(result["rewind"]["heading"], chosen["rewind"]["heading"]);
    // 履歴がどれも昔のものなら、いつ開いても直近 1 年
    let db = rusqlite::Connection::open(&env.db).unwrap();
    run_sql(
        &db,
        "UPDATE djmdSongHistory SET created_at = '2001' || substr(created_at, 5)",
    );
    drop(db);
    let old = env.app.get_ranking(&json!({"period": "auto"}));
    assert_eq!(old["period"], "recent", "{old}");
    assert_eq!(old["years"], json!([2001]));
}

#[test]
fn get_ranking_fails_when_the_db_is_missing() {
    let env = Env::new();
    fs::remove_file(&env.db).unwrap();
    let result = env.app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(result["ok"], false, "{result}");
    assert!(result["reason"].is_string());
}

#[test]
fn rewind_can_fill_in_a_missing_dj_name_without_changing_other_settings() {
    let env = Env::new();
    let name = json!({"djName": "　DJ 夕凪  "});
    assert_eq!(env.app.update_ranking_layout(&name)["reason"], "no_ranking");
    let first = env.app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(first["fromBundle"], false);
    assert_eq!(first["art"]["dj"], "");
    for bad in [
        json!({"djName": "　 "}),
        json!({"djName": 5}),
        json!({"djName": "DJ", "scene": "noon"}),
    ] {
        assert_eq!(env.app.update_ranking_layout(&bad)["reason"], "bad_request");
    }
    assert_eq!(env.app.get_settings()["settings"]["djName"], "");
    let saved = env.app.update_ranking_layout(&name);
    assert_eq!(
        saved,
        json!({"ok": true, "djName": "DJ 夕凪", "saved": true})
    );
    let next = env.restart().get_ranking(&json!({"period": "2026"}));
    assert_eq!(next["art"]["dj"], "DJ 夕凪");
    assert_eq!(next["scene"], first["scene"]);
    assert_eq!(next["entries"], first["entries"]);
}

#[test]
fn rewind_does_not_overwrite_a_name_entered_in_the_main_window() {
    let env = Env::new();
    env.app.get_ranking(&json!({"period": "2026"}));
    env.app.set_settings(&json!({"djName": "メインで設定"}));
    let result = env
        .app
        .update_ranking_layout(&json!({"djName": "別の名前"}));
    assert_eq!(result["reason"], "dj_name_changed");
    assert_eq!(
        env.restart().get_settings()["settings"]["djName"],
        "メインで設定"
    );
}

#[test]
fn update_ranking_layout_preserves_the_set_and_saves_the_scene() {
    let env = Env::new();
    // まだ集計がない
    assert_eq!(
        env.app.update_ranking_layout(&json!({"count": 20}))["reason"],
        "no_ranking"
    );
    let first = env.app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(first["scene"], "night");
    assert_eq!(first["heatmap"], "day");
    assert_eq!(first["djs"], false);
    let result = env
        .app
        .update_ranking_layout(&json!({"scene": "dusk", "count":20, "heatmap":"week", "djs":true}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["scene"], "dusk");
    assert_eq!(result["count"], 20);
    assert_eq!(result["heatmap"], "week");
    assert_eq!(result["djs"], true);
    assert_eq!(result["saved"], true);
    let settings = env.restart().get_settings();
    assert_eq!(settings["settings"]["rewindBackground"], "dusk");
    assert_eq!(settings["settings"]["rankingCount"], 20);
    assert_eq!(settings["settings"]["rewindHeatmap"], "week");
    assert_eq!(settings["settings"]["rewindDjs"], true);
    let next = env.app.get_ranking(&json!({"period":"2026"}));
    assert_eq!(next["art"], first["art"]);
    assert_eq!(next["rewind"]["djs"], first["rewind"]["djs"]);
    assert_eq!(next["djs"], true);
    assert_eq!(next["scene"], "dusk");
    assert_eq!(next["count"], 20);
    let only_count = env.app.update_ranking_layout(&json!({"count":10}));
    assert_eq!(only_count["scene"], "dusk");
    assert_eq!(only_count["heatmap"], "week");
    assert_eq!(only_count["djs"], true);
    assert_eq!(only_count["count"], 10);
    for bad in [
        json!({"scene":"../bad"}),
        json!({"scene":"layers"}),
        json!({"scene":3}),
        json!({"scene":"noon","count":99}),
        json!({"template":"record"}),
        json!({"count":15}),
        json!({"count":"10"}),
        json!({"count":10.5}),
        json!({"heatmap":"auto"}),
        json!({"heatmap":"month"}),
        json!({"heatmap":"off"}),
        json!({"heatmap":7}),
        json!({"djs":1}),
        json!({"djs":"true","scene":"noon"}),
        json!(null),
        json!([]),
    ] {
        assert_eq!(
            env.app.update_ranking_layout(&bad)["reason"],
            "bad_request",
            "{bad}"
        );
    }
    let settings = env.app.get_settings();
    assert_eq!(settings["settings"]["rewindBackground"], "dusk");
    assert_eq!(settings["settings"]["rankingCount"], 10);
    assert_eq!(settings["settings"]["rewindHeatmap"], "week");
    assert_eq!(settings["settings"]["rewindDjs"], true);
    let off = env.app.update_ranking_layout(&json!({"djs":false}));
    assert_eq!(off["djs"], false);
    let restored = env.restart().get_ranking(&json!({"period":"2026"}));
    assert_eq!(restored["djs"], false);
    assert_eq!(restored["rewind"], first["rewind"]);
}

#[test]
fn old_ranking_templates_keep_the_weekly_heatmap_and_dj_count() {
    let env = Env::new();
    fs::create_dir_all(&env.ud).unwrap();
    fs::write(env.ud.join("settings.json"),
        r#"{"rankingTemplate": "ticket", "rewindHeatmap":"week", "rewindDjs":true, "rankingCount": 30}"#,
    ).unwrap();
    let app = env.restart();
    let result = app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["scene"], "night");
    assert_eq!(result["heatmap"], "week");
    assert_eq!(result["djs"], true);
    assert_eq!(result["count"], 30);
    assert!(result.get("templates").is_none());
}

#[test]
fn every_rewind_background_shares_the_same_summary() {
    let env = Env::new();
    let first = env.app.get_ranking(&json!({"period":"2026"}));
    for scene in ["night", "noon", "dusk"] {
        for heatmap in ["day", "week"] {
            let result = env
                .app
                .update_ranking_layout(&json!({"scene":scene,"heatmap":heatmap}));
            assert_eq!(result["ok"], true, "{result}");
            let restored = env.restart().get_ranking(&json!({"period":"2026"}));
            assert_eq!(restored["scene"], scene);
            assert_eq!(restored["heatmap"], heatmap);
            assert_eq!(restored["art"], first["art"]);
            assert_eq!(restored["entries"], first["entries"]);
            assert_eq!(restored["rewind"], first["rewind"]);
        }
    }
}

#[test]
fn copy_ranking_text_copies_the_top_entries() {
    let env = Env::new();
    assert_eq!(env.app.copy_ranking_text()["reason"], "no_ranking");
    env.app.get_ranking(&json!({"period": "2026"}));
    let result = env.app.copy_ranking_text();
    assert_eq!(result["ok"], true, "{result}");
    let text = env.host.last_copied();
    assert!(text.starts_with("2026 年によく掛けた曲 Top "), "{text}");
    let lines = text.lines().count() as i64;
    assert_eq!(result["count"].as_i64().unwrap(), lines - 1);
    assert!(text.contains("1. "));
    assert!(text.contains("（3 セット）"), "{text}");
    // 期間の中で追加した曲（夜明けのプラットフォーム）にも印は付けない
    assert!(!text.contains("NEW"), "{text}");
    // 件数の設定に従う
    env.app.update_ranking_layout(&json!({"count": 20}));
    let full = env.app.copy_ranking_text();
    assert_eq!(full["ok"], true);
    assert_eq!(
        full["count"].as_i64().unwrap(),
        env.app.get_ranking(&json!({"period": "2026"}))["trackCount"]
            .as_i64()
            .unwrap()
            .min(20)
    );
    // ランキングのウィンドウからだけ呼べる
    assert!(env
        .app
        .dispatch(WindowKind::Main, "copy_ranking_text", &[])
        .is_none());
}

fn ranking_clip() -> Value {
    json!({"clip": {"x": 0, "y": 0, "width": 800, "height": 600}, "scale": 1})
}

#[test]
fn rewind_draft_and_individual_copies_work_independently() {
    let env = Env::new();
    env.app.get_ranking(&json!({"period":"2026"}));
    env.host.with(|s| {
        s.ranking_open = true;
        s.fail_capture = true;
    });
    let options = json!({"service":"bluesky","text":"#MixlinerRewind"});
    let result = env
        .app
        .dispatch(WindowKind::Ranking, "open_share_composer", &[options]);
    assert_eq!(result, Some(json!({"ok": true})));
    env.host.with(|s| {
        assert!(s.ranking_captures.is_empty());
        assert!(s.copied.is_empty());
        assert!(s.copied_images.is_empty());
    });
    assert_eq!(
        env.app.copy_ranking_image(&panorama(json!(2)))["reason"],
        "capture_failed"
    );
    env.host.with(|s| s.fail_capture = false);
    for part in [1, 2, 3, 0] {
        assert_eq!(
            env.app.copy_ranking_image(&panorama(json!(part)))["ok"],
            true
        );
    }
    env.host.with(|s| {
        assert_eq!(s.copied_images.len(), 4);
        assert_eq!(
            s.composers,
            ["https://bsky.app/intent/compose?text=%23MixlinerRewind"]
        );
        assert!(s.opened_urls.is_empty());
    });
}

#[test]
fn ranking_image_goes_through_the_ranking_window() {
    let env = Env::new();
    env.app.get_ranking(&json!({"period": "2026"}));
    // ウィンドウが開いていない
    assert_eq!(
        env.app.save_ranking_image(&ranking_clip())["reason"],
        "no_ranking"
    );
    assert_eq!(
        env.app.copy_ranking_image(&ranking_clip())["reason"],
        "no_ranking"
    );
    assert!(env.host.with(|st| st.capture_windows.is_empty()));
    env.host.with(|st| st.ranking_open = true);

    // コピー
    let copied = env.app.copy_ranking_image(&ranking_clip());
    assert_eq!(copied["ok"], true, "{copied}");
    assert_eq!(env.host.with(|st| st.copied_images.len()), 1);
    // 保存。ファイル名は年
    let target = env.root.join("rank.png");
    env.host.set_save_choice(Some(&target));
    let saved = env.app.save_ranking_image(&ranking_clip());
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(fs::read(&target).unwrap(), PNG_BYTES);
    let call = env.host.with(|st| st.save_calls.last().cloned()).unwrap();
    assert_eq!(call.window, WindowKind::Ranking);
    assert_eq!(call.file_name, "rewind_2026.png");
    assert_eq!(call.extension, "png");
    // ウィンドウの種類が撮影に渡る。セトリ側には入らない
    assert_eq!(
        env.host.with(|st| st.capture_windows.clone()),
        vec![WindowKind::Ranking, WindowKind::Ranking]
    );
    assert_eq!(env.host.with(|st| st.ranking_captures.len()), 2);
    assert!(env.host.with(|st| st.captures.is_empty()));

    // 直近 1 年のファイル名は今日の日付
    env.app.get_ranking(&json!({"period": "recent"}));
    env.app.save_ranking_image(&ranking_clip());
    let name = env
        .host
        .with(|st| st.save_calls.last().cloned())
        .unwrap()
        .file_name;
    assert!(
        name.starts_with("rewind_recent_") && name.ends_with(".png") && name.len() == 26,
        "{name}"
    );

    // 取り消し、撮影の失敗、検査（preview と同じ）
    env.host.set_save_choice(None);
    assert_eq!(
        env.app.save_ranking_image(&ranking_clip())["reason"],
        "cancelled"
    );
    for (options, reason) in [
        (
            json!({"clip": {"x": 0, "y": 0, "width": 800, "height": 600}, "scale": 3}),
            "bad_request",
        ),
        (
            json!({"clip": {"x": 0, "y": 0, "width": 0, "height": 600}, "scale": 1}),
            "bad_request",
        ),
        (
            json!({"clip": {"x": -1, "y": 0, "width": 8, "height": 6}, "scale": 1}),
            "bad_request",
        ),
        (json!({"scale": 1}), "bad_request"),
        (json!("x"), "bad_request"),
        (
            json!({"clip": {"x": 0, "y": 0, "width": 9000, "height": 600}, "scale": 1}),
            "too_large",
        ),
        (
            json!({"clip": {"x": 0, "y": 0, "width": 5000, "height": 600}, "scale": 2}),
            "too_large",
        ),
    ] {
        assert_eq!(
            env.app.copy_ranking_image(&options)["reason"],
            reason,
            "{options}"
        );
    }
    env.host.with(|st| st.fail_capture = true);
    assert_eq!(
        env.app.copy_ranking_image(&ranking_clip())["reason"],
        "capture_failed"
    );
}

fn panorama(part: Value) -> Value {
    json!({"part":part,"clip":{"x":4,"y":90,"width":3240,"height":1620},"scale":1, "pixelRatio":1.5})
}

#[test]
fn rewind_saves_three_crops_with_one_folder_choice_and_no_overwrite() {
    let env = Env::new();
    env.app.get_ranking(&json!({"period":"2026"}));
    let out = env.root.join("rewind");
    fs::create_dir_all(&out).unwrap();
    env.host.with(|st| {
        st.ranking_open = true;
        st.folder_choice = Some(s(&out));
    });
    let set = panorama(json!("set"));
    let first = env.app.save_ranking_image(&set);
    assert_eq!(first["ok"], true, "{first}");
    let folder = out.join("rewind_2026");
    assert_eq!(first["path"], s(&folder));
    assert_eq!(env.host.with(|st| st.folder_calls.len()), 1);
    assert_eq!(env.host.with(|st| st.save_calls.len()), 0);
    let shots = env.host.with(|st| st.ranking_captures.clone());
    assert_eq!(shots.len(), 3);
    for (i, (clip, scale)) in shots.iter().enumerate() {
        assert_eq!(clip.x, 4.0 + i as f64 * 1080.0);
        assert_eq!((clip.y, clip.width, clip.height), (90.0, 1080.0, 1620.0));
        assert_eq!((scale.output, scale.pixel_ratio), (1.0, 1.5));
        assert_eq!(
            fs::read(folder.join(format!("rewind_2026_{:02}.png", i + 1))).unwrap(),
            PNG_BYTES
        );
    }
    let original = folder.join("rewind_2026_01.png");
    fs::write(&original, "original").unwrap();
    let second = env.app.save_ranking_image(&set);
    assert_eq!(second["path"], s(&out.join("rewind_2026_2")));
    assert_eq!(fs::read(&original).unwrap(), b"original");
    assert_eq!(
        env.host.with(|st| st.folder_calls.last().cloned().unwrap()),
        s(&out)
    );
    env.host.set_save_choice(Some(&env.root.join("single.png")));
    assert_eq!(env.app.save_ranking_image(&panorama(json!(2)))["ok"], true);
    assert_eq!(
        env.host
            .with(|st| st.save_calls.last().unwrap().file_name.clone()),
        "rewind_2026_02.png"
    );
    assert_eq!(
        env.host.with(|st| *st.ranking_captures.last().unwrap()),
        shots[1]
    );
}

#[test]
fn rewind_set_cancellation_and_failures_leave_no_partial_output() {
    let env = Env::new();
    env.app.get_ranking(&json!({"period":"2026"}));
    let set = panorama(json!("set"));
    assert_eq!(env.app.save_ranking_image(&set)["reason"], "no_ranking");
    env.host.with(|st| st.ranking_open = true);
    assert_eq!(env.app.save_ranking_image(&set)["reason"], "cancelled");
    for bad in [json!(-1), json!(4), json!("2"), json!(true), json!(null)] {
        assert_eq!(
            env.app.save_ranking_image(&panorama(bad))["reason"],
            "bad_request"
        );
    }
    assert_eq!(env.app.copy_ranking_image(&set)["reason"], "bad_request");
    let mut doubled = set.clone();
    doubled["scale"] = json!(2);
    assert_eq!(
        env.app.save_ranking_image(&doubled)["reason"],
        "bad_request"
    );
    assert!(env.host.with(|st| st.ranking_captures.is_empty()));
    let out = env.root.join("rewind");
    fs::create_dir_all(&out).unwrap();
    env.host.with(|st| {
        st.fail_capture = true;
        st.folder_choice = Some(s(&out));
    });
    assert_eq!(env.app.save_ranking_image(&set)["reason"], "capture_failed");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    env.host.with(|st| {
        st.fail_capture = false;
        st.folder_choice = Some(s(&out.join("missing")));
    });
    assert_eq!(env.app.save_ranking_image(&set)["reason"], "write_failed");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}

#[test]
fn ranking_image_needs_a_ranking() {
    let env = Env::new();
    env.host.with(|st| st.ranking_open = true);
    assert_eq!(
        env.app.copy_ranking_image(&ranking_clip())["reason"],
        "no_ranking"
    );
    // セトリ編集・画像化が開いていても使えない
    env.host.with(|st| st.preview_open = true);
    assert_eq!(
        env.app.save_ranking_image(&ranking_clip())["reason"],
        "no_ranking"
    );
}

#[test]
fn freeze_ranking_passes_the_ranking_window_to_host() {
    let env = Env::new();
    for frozen in [true, false] {
        assert_eq!(
            env.app
                .dispatch(WindowKind::Ranking, "freeze_ranking", &[json!(frozen)]),
            Some(json!({"ok": true}))
        );
    }
    assert_eq!(
        env.app.freeze_ranking(&json!("yes"))["reason"],
        "bad_request"
    );
    assert_eq!(
        env.app.freeze_ranking(&Value::Null)["reason"],
        "bad_request"
    );
    assert_eq!(
        env.host.with(|st| st.ranking_freezes.clone()),
        vec![true, false]
    );
    assert!(env.host.with(|st| st.freezes.is_empty()));
}

#[test]
fn ranking_save_dialog_requires_an_open_ranking_window() {
    let env = Env::new();
    env.app.get_ranking(&json!({"period": "2026"}));
    env.host.set_save_choice(Some(&env.root.join("a.png")));
    env.host.with(|st| st.ranking_open = true);
    assert_eq!(env.app.save_ranking_image(&ranking_clip())["ok"], true);
    // 撮影のあとにウィンドウが閉じられたら、保存ダイアログも出さない
    env.host.with(|st| st.ranking_open = false);
    let before = env.host.with(|st| st.save_calls.len());
    assert_eq!(
        env.app.save_ranking_image(&ranking_clip())["reason"],
        "no_ranking"
    );
    assert_eq!(env.host.with(|st| st.save_calls.len()), before);
}

#[test]
fn get_ranking_counts_the_imported_data() {
    let env = Env::new();
    env.app.set_settings(&json!({"djName": "Club PC"}));
    let from_db = env.app.get_ranking(&json!({"period": "2026"}));
    let folder = export_month(&env, "2026-11");
    env.app.set_settings(&json!({"djName": ""}));
    assert_eq!(import(&env, &folder)["ok"], true);

    let result = env.app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["source"], "mixliner-data_2026-11");
    assert_eq!(result["years"], json!([2026]));
    // 取り込んだ曲だけで数える（DB にない HistoryID の行は取り込まれないので、DB より 1 行少ない）。
    // 取り込まれた曲の数え方は DB と同じ
    let entries = ranking_entries(&result);
    let db_entries = ranking_entries(&from_db);
    assert_eq!(entries.len(), db_entries.len());
    let by_title = |list: &[Value], title: &str| -> Value {
        list.iter()
            .find(|e| e["title"] == title)
            .unwrap_or_else(|| panic!("{title}"))
            .clone()
    };
    for title in [
        "Bassline Test Pattern",
        "夜明けのプラットフォーム (Extended Mix)",
    ] {
        assert_eq!(by_title(&entries, title), {
            let mut expected = by_title(&db_entries, title);
            expected["rank"] = by_title(&entries, title)["rank"].clone();
            expected
        });
    }
    assert_eq!(entries[0]["title"], "Bassline Test Pattern");
    assert_eq!(entries[0]["sets"], 3);
    // DJ 名は書き出したときの名前
    assert_eq!(result["art"]["dj"], "Club PC");
    assert_eq!(result["fromBundle"], true);
    assert_eq!(
        env.app.update_ranking_layout(&json!({"djName": "Club PC"}))["reason"],
        "bad_request"
    );
    assert_eq!(env.app.get_settings()["settings"]["djName"], "");
    // 範囲の外の年は空
    let other = env.app.get_ranking(&json!({"period": "2025"}));
    assert_eq!(other["trackCount"], 0);
    // 取り込んだデータの曲でも撮影できる
    env.host.with(|st| st.ranking_open = true);
    assert_eq!(env.app.copy_ranking_image(&ranking_clip())["ok"], true);

    // DB に戻すと DB の集計
    assert_eq!(env.app.open_history(&Value::Null)["ok"], true);
    let back = env.app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(back["source"], "rekordbox の履歴");
}

// ---- Serato の履歴 ----

impl Env {
    /// 架空の Serato の DB もある PC のアプリ
    fn with_serato(&self, rekordbox: &Path, serato: &Path) -> Arc<Application> {
        self.with_files(rekordbox, serato, None)
    }
    fn with_files(
        &self,
        rekordbox: &Path,
        serato: &Path,
        vdj: Option<PathBuf>,
    ) -> Arc<Application> {
        Arc::new(Application::new(AppOptions {
            user_data: self.ud.clone(),
            dev_db_path: Some(s(rekordbox)),
            dev_plain: true,
            traktor_root: Some(self.root.join("ni")),
            virtualdj_home: vdj.map(|v| (v, false)),
            serato_db_path: Some(serato.to_path_buf()),
            host: self.host.clone(),
            key_store: Some(Arc::new(MemoryStore::default())),
            env: Some(fake_env(&self.app_data)),
            default_time_zone: "Asia/Tokyo".to_string(),
        }))
    }
}

fn track_ids(app: &Application, query: &Value) -> Value {
    let listed = app.list_tracks(query);
    assert_eq!(listed["ok"], true, "{listed}");
    json!(listed["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|track| track["id"].clone())
        .collect::<Vec<_>>())
}

#[test]
fn serato_history_is_listed_and_remembered() {
    let env = Env::new();
    let dir = env.root.join("serato");
    let serato = common::build_serato(&dir);
    let before = fs::read(&serato).unwrap();
    let app = env.with_serato(&env.db, &serato);
    // rekordbox もあれば、最初は rekordbox
    let status = app.get_status();
    assert_eq!(status["history"], "rekordbox");
    assert!(status["serato"].is_object(), "{status}");
    let rekordbox = app.list_sessions();

    assert_eq!(app.open_history(&json!("serato"))["ok"], true);
    let sessions = app.list_sessions();
    let rows = sessions["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["key"], "h:serato:3");
    assert_eq!(rows[0]["label"], "2026/11/28");
    assert_eq!(rows[0]["date"], "2026-11-28（土）");
    // 日をまたぐ。選曲中に 3 秒だけ読み込んだ曲は数えない
    assert_eq!(rows[0]["timeRange"], "23:30–23:58");
    assert_eq!(rows[0]["count"], 8);
    let query = json!({"kind": "session", "key": "h:serato:3"});
    let listed = app.list_tracks(&query);
    assert_eq!(listed["tracks"].as_array().unwrap().len(), 8);
    assert_eq!(
        listed["playedTime"],
        json!({"seconds": 0, "source": "serato_load"})
    );
    assert_eq!(listed["tracks"][0]["clock"], "23:30:00");
    let month = app.list_tracks(&json!({"kind": "month", "month": "2026-10"}));
    assert_eq!(month["tracks"].as_array().unwrap().len(), 4);
    let status = app.get_status();
    assert_eq!(status["history"], "serato");
    assert!(status["serato"]["lastReadAt"].is_number(), "{status}");

    // 次の起動でも Serato。戻せば rekordbox
    let again = env.with_serato(&env.db, &serato);
    assert_eq!(again.get_status()["history"], "serato");
    assert_eq!(again.list_sessions(), sessions);
    assert_eq!(again.open_history(&json!("rekordbox"))["ok"], true);
    assert_eq!(again.list_sessions(), rekordbox);
    assert_eq!(
        env.with_serato(&env.db, &serato).get_status()["history"],
        "rekordbox"
    );
    for bad in [json!("Serato"), json!(1), json!({})] {
        assert_eq!(again.open_history(&bad)["reason"], "bad_request", "{bad}");
    }
    // Serato のフォルダには何も書かない
    assert_eq!(file_names(&dir), ["master.sqlite"]);
    assert_eq!(fs::read(&serato).unwrap(), before);
}

#[test]
fn serato_is_read_while_it_is_running() {
    let env = Env::new();
    let dir = env.root.join("serato");
    let (serato, writer) = common::build_serato_writer(&dir);
    let app = env.with_serato(&env.db, &serato);
    app.open_history(&json!("serato"));
    let query = json!({"kind": "session", "key": "h:serato:3"});
    assert_eq!(track_ids(&app, &query).as_array().unwrap().len(), 8);
    // 読み込んだばかりの曲（まだ入れ替えていない）も、読み直せば出る
    common::insert_serato_entry(&writer, 3, 7, 1_795_880_000, -1);
    let tracks = track_ids(&app, &query);
    assert_eq!(tracks.as_array().unwrap().len(), 9);
    assert_eq!(
        file_names(&dir),
        ["master.sqlite", "master.sqlite-shm", "master.sqlite-wal"]
    );
    // 終了すると -wal が消え、本体だけで同じ内容を読める
    drop(writer);
    assert_eq!(track_ids(&app, &query), tracks);
    assert_eq!(file_names(&dir), ["master.sqlite"]);
}

#[test]
fn first_history_depends_on_what_is_installed() {
    let env = Env::new();
    let serato = common::build_serato(&env.root.join("serato"));
    let missing = env.root.join("none").join("x.db");
    // Serato だけ
    let app = env.with_serato(&missing, &serato);
    assert_eq!(app.get_status()["history"], "serato");
    assert_eq!(app.list_sessions()["ok"], true);
    // 前回の選択がなくなれば、存在する履歴を開く
    app.open_history(&json!("rekordbox"));
    assert_eq!(app.list_sessions()["reason"], "db_missing");
    assert_eq!(
        env.with_serato(&missing, &serato).get_status()["history"],
        "serato"
    );
    // Serato を選んだ後で Serato が無くなれば、rekordbox に戻る
    app.open_history(&json!("serato"));
    fs::remove_file(&serato).unwrap();
    assert_eq!(app.list_sessions()["reason"], "serato_missing");
    assert_eq!(app.get_status()["serato"], Value::Null);
    let app = env.with_serato(&env.db, &serato);
    assert_eq!(app.get_status()["history"], "rekordbox");
    assert_eq!(
        app.open_history(&json!("serato"))["reason"],
        "serato_missing"
    );
    // どちらも無い
    let app = env.with_serato(&missing, &serato);
    assert_eq!(app.list_sessions()["reason"], "db_missing");
}

#[test]
fn broken_serato_db_does_not_mention_the_key() {
    let env = Env::new();
    let path = env.root.join("broken.sqlite");
    fs::write(&path, vec![b'x'; 4096]).unwrap();
    let app = env.with_serato(&env.db, &path);
    app.open_history(&json!("serato"));
    for _ in 0..4 {
        assert_eq!(app.list_sessions()["reason"], "io_error");
    }
    fs::remove_file(&path).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE other (id INTEGER)")
        .unwrap();
    assert_eq!(app.list_sessions()["reason"], "schema_error");
}

#[test]
fn serato_exports_tell_that_times_are_load_times() {
    let env = Env::new();
    let serato = common::build_serato(&env.root.join("serato"));
    let app = env.with_serato(&env.db, &serato);
    app.open_history(&json!("serato"));
    let ids = track_ids(&app, &json!({"kind": "session", "key": "h:serato:3"}));
    let noted = |result: &Value| result["warnings"].to_string().contains("読み込んだ時刻");
    for (format, expected) in [
        ("youtube", true),
        ("mixcloud_cue", true),
        ("csv", false),
        ("json", false),
        ("tracklist", false),
    ] {
        let result = app.copy_export(&json!(format), &ids, &Value::Null);
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(noted(&result), expected, "{format}");
    }
    app.copy_export(&json!("json"), &ids, &Value::Null);
    let data: Value = serde_json::from_str(&env.host.last_copied()).unwrap();
    assert_eq!(data["meta"]["played_time_source"], "serato_load");
    assert_eq!(data["meta"]["played_time_sec"], 0);
    // セトリ編集・画像化は、開いた後に rekordbox へ切り替えても、Serato の時刻のまま
    assert_eq!(app.open_preview(&ids, &Value::Null)["ok"], true);
    app.open_history(&json!("rekordbox"));
    assert_eq!(app.get_preview(&json!({}))["ok"], true);
    let result = app.copy_preview_export(&json!("youtube"));
    assert!(noted(&result), "{result}");
    // rekordbox の曲には付けない
    let ids = ids_json(&ids_of(&first_session_tracks(&app)));
    assert!(!noted(&app.copy_export(
        &json!("youtube"),
        &ids,
        &Value::Null
    )));
}

#[test]
fn serato_bundle_round_trip_keeps_the_source() {
    let env = Env::new();
    let serato = common::build_serato(&env.root.join("serato"));
    let app = env.with_serato(&env.db, &serato);
    app.open_history(&json!("serato"));
    let query = json!({"kind": "month", "month": "2026-10"});
    let shown = app.list_tracks(&query);
    let out = env.root.join("out");
    fs::create_dir_all(&out).unwrap();
    env.host.with(|state| state.folder_choice = Some(s(&out)));
    let written = app.export_bundle(&query);
    assert_eq!(written["ok"], true, "{written}");
    // 曲のファイルの場所は書き出さない
    let folder = PathBuf::from(str_of(&written, "path"));
    let text = fs::read_to_string(folder.join("data.json")).unwrap();
    assert!(!text.contains("Music/"), "{text}");
    env.host
        .with(|state| state.folder_choice = Some(s(&folder)));
    let imported = app.import_bundle();
    assert_eq!(imported["ok"], true, "{imported}");
    assert_eq!(app.list_tracks(&query), shown);
    let status = app.get_status();
    assert_eq!(status["bundle"]["count"], 4);
    // 閉じても、削除しても、Serato の履歴に戻る
    assert_eq!(status["history"], "serato");
    app.open_history(&Value::Null);
    assert_eq!(app.get_status()["bundle"], Value::Null);
    assert_eq!(app.list_tracks(&query), shown);
    app.open_library(&imported["id"]);
    assert_eq!(app.delete_library(&imported["id"])["switched"], true);
    assert_eq!(app.list_tracks(&query), shown);
}

#[test]
fn rewind_counts_serato_separately() {
    let env = Env::new();
    let serato = common::build_serato(&env.root.join("serato"));
    let app = env.with_serato(&env.db, &serato);
    app.open_history(&json!("serato"));
    let result = app.get_ranking(&json!({"period": "2026"}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["source"], "Serato の履歴");
    assert_eq!(result["fromBundle"], false);
    assert_eq!(result["years"], json!([2026, 2025]));
    assert_eq!(result["setCount"], 2);
    assert_eq!(result["playCount"], 12);
    // 2 回とも掛けた曲（DEMO_TRACKS の 1、3、5）は 1 つにまとまる
    assert_eq!(result["entries"][0]["sets"], 2);
    assert_eq!(result["trackCount"], 9);
    // 自分の履歴なので、DJ 名を設定に残せる
    let saved = app.update_ranking_layout(&json!({"djName": "DJ 見本"}));
    assert_eq!(saved["ok"], true, "{saved}");
    let day = json!("h:serato:3");
    assert_eq!(app.open_ranking_day(&day), json!({"ok": true}));
    app.open_history(&json!("rekordbox"));
    assert_eq!(app.open_ranking_day(&day)["reason"], "source_changed");
}

fn assert_file_history_roundtrip(
    env: &Env,
    app: &Application,
    query: &Value,
    source: &str,
    seconds: i64,
) {
    let shown = app.list_tracks(query);
    let ids = track_ids(app, query);
    assert_eq!(shown["playedTime"]["seconds"], seconds);
    assert_eq!(shown["playedTime"]["source"], source);
    assert_eq!(app.open_preview(&ids, &Value::Null)["ok"], true);
    let preview = app.get_preview(&json!({"template":"default"}));
    let html = str_of(&preview, "html");
    assert!(html.contains(&format!(
        r#"name="mixliner:played-time" content="{seconds}""#
    )));
    assert!(!html.contains("hidden-folder") && !html.contains("private-marker"));
    for format in ["csv", "json", "youtube", "mixcloud_cue", "tracklist"] {
        let exported = app.copy_export(&json!(format), &ids, &Value::Null);
        assert_eq!(exported["ok"], true, "{exported}");
        let text = env.host.last_copied();
        assert!(!text.contains("hidden-folder") && !text.contains("private-marker"));
        if format == "csv" {
            let records = csv_records(&text);
            assert_eq!(records.len(), shown["tracks"].as_array().unwrap().len());
            assert!(records
                .iter()
                .all(|r| r["played_time_sec"] == seconds.to_string()));
        }
        if format == "json" {
            let data: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(data["meta"]["played_time_sec"], seconds);
            assert_eq!(data["meta"]["played_time_source"], source);
        }
    }
    let out = env.root.join("out");
    fs::create_dir_all(&out).unwrap();
    env.host.with(|state| state.folder_choice = Some(s(&out)));
    let written = app.export_bundle(query);
    assert_eq!(written["ok"], true, "{written}");
    let folder = PathBuf::from(str_of(&written, "path"));
    let text = fs::read_to_string(folder.join("data.json")).unwrap();
    assert!(!text.contains("hidden-folder") && !text.contains("private-marker"));
    app.set_settings(&json!({"virtualdjDelay":77,"traktorDelay":66,"playedTimeOverride":123}));
    env.host
        .with(|state| state.folder_choice = Some(s(&folder)));
    assert_eq!(app.import_bundle()["ok"], true);
    assert_eq!(app.list_tracks(query), shown);
    assert_eq!(app.open_history(&Value::Null)["ok"], true);
}

#[test]
fn virtualdj_complete_history() {
    let env = Env::new();
    let dir = env.root.join("virtualdj");
    common::build_virtualdj(&dir);
    let app = env.with_files(&env.db, &env.root.join("missing"), Some(dir.clone()));
    assert_eq!(
        app.get_status()["histories"],
        json!(["rekordbox", "virtualdj"])
    );
    assert_eq!(app.open_history(&json!("virtualdj"))["ok"], true);
    assert_eq!(app.list_sessions()["sessions"][0]["count"], 10);
    assert_eq!(
        app.list_sessions()["monthCounts"],
        json!({"2026-10":1,"2026-11":9})
    );
    let query = json!({"kind":"session","key":app.list_sessions()["sessions"][0]["key"]});
    let shown = app.list_tracks(&query);
    let row = &shown["tracks"][0];
    assert_eq!(row["startMs"], 1793458770000i64);
    assert_eq!(row["title"], "星空 0 (Mix)");
    assert_eq!(row["artist"], "Day & Night");
    assert_eq!(row["album"], "空 & 海");
    assert_eq!(row["bpm"], 120.0);
    assert_eq!(row["key"], "8A");
    assert_eq!(row["lengthSec"], 245.5);
    for (m, n) in [("2026-10", 1), ("2026-11", 9)] {
        assert_eq!(
            app.list_tracks(&json!({"kind":"month","month":m}))["tracks"]
                .as_array()
                .unwrap()
                .len(),
            n
        );
    }
    let rewind = app.get_ranking(&json!({"period":"2026"}));
    assert_eq!(rewind["source"], "VirtualDJ の履歴");
    assert_eq!(rewind["playCount"], 10);
    assert_eq!(rewind["trackCount"], 9);
    assert_eq!(app.open_ranking_day(&query["key"])["ok"], true);
    let ids = track_ids(&app, &query);
    fs::write(
        dir.join("settings.xml"),
        "<s><historyDelay>2</historyDelay></s>",
    )
    .unwrap();
    assert_eq!(app.get_settings()["virtualdjSeconds"], 2);
    assert_eq!(app.get_status()["playedTime"]["seconds"], 45);
    assert_eq!(
        app.copy_export(&json!("json"), &ids, &Value::Null)["ok"],
        true
    );
    assert_eq!(
        serde_json::from_str::<Value>(&env.host.last_copied()).unwrap()["meta"]["played_time_sec"],
        45
    );
    assert_eq!(app.open_preview(&ids, &Value::Null)["ok"], true);
    app.open_history(&json!("rekordbox"));
    assert_eq!(
        app.open_ranking_day(&query["key"])["reason"],
        "source_changed"
    );
    assert_eq!(app.get_preview(&json!({}))["ok"], true);
    assert_eq!(app.copy_preview_export(&json!("json"))["ok"], true);
    assert_eq!(
        serde_json::from_str::<Value>(&env.host.last_copied()).unwrap()["meta"]["played_time_sec"],
        45
    );
    app.open_history(&json!("virtualdj"));
    assert_file_history_roundtrip(&env, &app, &query, "virtualdj_settings", 2);
    assert_eq!(
        app.list_tracks(&query)["playedTime"],
        json!({"seconds":77,"source":"virtualdj_manual"})
    );
    app.set_settings(&json!({"virtualdjDelay":null}));
    fs::remove_file(dir.join("settings.xml")).unwrap();
    assert_eq!(
        app.list_tracks(&query)["playedTime"],
        json!({"seconds":45,"source":"virtualdj_default"})
    );
    assert!(
        app.copy_export(&json!("csv"), &ids, &Value::Null)["warnings"]
            .to_string()
            .contains("初期値")
    );
}

#[test]
fn virtualdj_crosses_midnight_and_handles_partial_records() {
    let env = Env::new();
    let dir = env.root.join("vdj");
    let history = dir.join("History");
    fs::create_dir_all(&history).unwrap();
    fs::write(dir.join("database.xml"), "<broken>").unwrap();
    let line = |stamp: i64| {
        format!("#EXTVDJ:<lastplaytime>{stamp}</lastplaytime>\nZ:\\hidden-folder\\x.mp3\n")
    };
    let t = 1793458800;
    fs::write(history.join("2026-10-31.m3u"), line(t - 10)).unwrap();
    let day = history.join("2026-11-01.m3u");
    fs::write(
        &day,
        format!(
            "{}{}#EXTVDJ:<title>old</title>\nX:\\x\n#EXTVDJ:",
            line(t + 1789),
            line(t + 3589)
        ),
    )
    .unwrap();
    let app = env.with_files(
        &env.root.join("missing"),
        &env.root.join("missing"),
        Some(dir.clone()),
    );
    assert_eq!(app.get_status()["history"], "virtualdj");
    let result = app.list_sessions();
    assert_eq!(result["skipped"], 1);
    assert_eq!(result["sessions"][0]["count"], 1);
    assert_eq!(result["sessions"][1]["count"], 2);
    assert_eq!(result["sessions"].as_array().unwrap().len(), 2);
    fs::remove_file(&day).unwrap();
    assert_eq!(app.list_sessions()["sessions"].as_array().unwrap().len(), 1);
    fs::write(
        dir.join("settings.xml"),
        "<settings><historyDelay>0</historyDelay></settings>",
    )
    .unwrap();
    assert_eq!(app.get_status()["playedTime"]["seconds"], 0);
}

#[test]
fn traktor_protocol_keeps_duplicates_and_local_time() {
    let env = Env::new();
    let folder = common::build_traktor(&env.root.join("ni"), "4.6.0", 10);
    let missing = env.root.join("missing");
    let app = env.with_files(&missing, &missing, None);
    assert_eq!(app.get_status()["histories"], json!(["traktor"]));
    assert_eq!(app.get_status()["history"], "traktor");
    let sessions = app.list_sessions();
    assert_eq!(sessions["sessions"][0]["count"], 3, "{sessions}");
    assert_eq!(sessions["monthCounts"], json!({"2026-10":1,"2026-11":2}));
    let query = json!({"kind":"session","key":sessions["sessions"][0]["key"]});
    let tracks = app.list_tracks(&query);
    let rows = &tracks["tracks"];
    assert_eq!(rows[0]["clock"], "23:59:55");
    assert_eq!(rows[0]["startMs"], 1793458795000i64);
    assert_eq!(rows[0]["title"], "Protocol 0");
    assert_eq!(rows[0]["album"], "Sky");
    assert_eq!(rows[0]["artist"], "A & B");
    assert_eq!(rows[0]["key"], "8A");
    assert_eq!(rows[0]["lengthSec"], 345.25);
    assert_eq!(rows[0]["bpm"], 125.25);
    assert_eq!(rows[0]["title"], rows[2]["title"]);
    assert_ne!(rows[0]["id"], rows[2]["id"]);
    assert!(!tracks.to_string().contains("hidden-folder"));
    assert!(!app.get_settings().to_string().contains("private-marker"));
    app.set_settings(&json!({"displayTimeZone":"UTC"}));
    let utc = app.list_tracks(&query);
    assert_eq!(utc["tracks"][0]["startMs"], rows[0]["startMs"]);
    assert_eq!(utc["tracks"][0]["clock"], "14:59:55");
    let rewind = app.get_ranking(&json!({"period":"2026"}));
    assert_eq!(rewind["source"], "Traktor の履歴");
    assert_eq!(rewind["playCount"], 3);
    assert_eq!(rewind["trackCount"], 2);
    assert_file_history_roundtrip(&env, &app, &query, "traktor_settings", 10);
    assert_eq!(
        app.list_tracks(&query)["playedTime"],
        json!({"seconds":66,"source":"traktor_manual"})
    );
    app.set_settings(&json!({"traktorDelay":null}));
    fs::write(
        folder.join("Traktor Settings.tsi"),
        "<root><Entry Name=\"Transport.PlayedStateDelay\" Value=\"NaN\"/></root>",
    )
    .unwrap();
    assert_eq!(
        app.list_tracks(&query)["playedTime"],
        json!({"seconds":10,"source":"traktor_default"})
    );
}

#[test]
fn traktor_versions_never_merge() {
    let env = Env::new();
    let root = env.root.join("ni");
    let old = common::build_traktor(&root, "4.9.0", 5);
    common::build_traktor(&root, "3.11.1", 15);
    common::build_traktor(&root, "4.10.0", 8);
    fs::create_dir_all(root.join("Traktor 4.11.0/History")).unwrap();
    let vdj = env.root.join("vdj");
    common::build_virtualdj(&vdj);
    let serato = common::build_serato(&env.root.join("serato"));
    let app = env.with_files(&env.db, &serato, Some(vdj));
    assert_eq!(
        app.get_status()["histories"],
        json!(["rekordbox", "serato", "virtualdj", "traktor"])
    );
    assert_eq!(app.open_history(&json!("traktor"))["ok"], true);
    assert_eq!(
        app.get_settings()["traktorVersions"],
        json!(["4.10.0", "4.9.0"])
    );
    assert_eq!(app.get_settings()["traktorSeconds"], 8);
    let sessions = app.list_sessions();
    assert_eq!(sessions["sessions"].as_array().unwrap().len(), 1);
    let key = &sessions["sessions"][0]["key"];
    assert_eq!(app.get_ranking(&json!({"period":"2026"}))["playCount"], 3);
    assert_eq!(app.open_ranking_day(key)["ok"], true);
    app.set_settings(&json!({"traktorVersion":"4.9.0"}));
    assert_eq!(app.get_settings()["traktorSeconds"], 5);
    assert_eq!(app.open_ranking_day(key)["reason"], "source_changed");
    app.set_settings(&json!({"traktorVersion":"4.9.0/../4.10.0"}));
    assert_eq!(app.get_settings()["currentTraktor"], "4.9.0");
    fs::rename(old, root.join("archived")).unwrap();
    assert_eq!(app.get_settings()["currentTraktor"], "4.10.0");
    let restarted = env.with_files(&env.db, &serato, None);
    assert_eq!(restarted.get_status()["history"], "traktor");
    assert_eq!(restarted.get_settings()["traktorSeconds"], 8);
}

// ---- 複数の DJ ソフトを選んだ Rewind ----

#[test]
fn combined_rewind_counts_each_play_and_keeps_main_history_and_its_exports() {
    let env = Env::new();
    let rb = common::build_demo(&env.root.join("demo"));
    let serato = common::build_serato(&env.root.join("serato"));
    let vdj = env.root.join("vdj");
    common::build_virtualdj(&vdj);
    common::build_traktor(&env.root.join("ni"), "4.6.0", 10);
    let app = env.with_files(&rb, &serato, Some(vdj));
    let main = app.list_sessions();
    let query = json!({"kind":"session","key":main["sessions"][0]["key"]});
    let ids = track_ids(&app, &query);
    assert_eq!(
        app.copy_export(&json!("csv"), &ids, &Value::Null)["ok"],
        true
    );
    let csv = env.host.last_copied();

    let options = json!({"period":"2026","sources":["traktor","virtualdj","serato","rekordbox"]});
    let all = app.get_ranking(&options);
    assert_eq!(all["ok"], true, "{all}");
    assert_eq!(all["current"], "rekordbox");
    let initial = app.get_ranking(&json!({"period":"2026", "sources":"saved"}));
    assert_eq!(initial, all);
    assert_eq!(all["years"], json!([2026, 2025]));
    assert_eq!(all["histories"].as_array().unwrap().len(), 4);
    let detail = all["breakdown"].as_array().unwrap();
    let counts: Vec<_> = detail
        .iter()
        .map(|row| json!([row["source"], row["plays"], row["seconds"]]))
        .collect();
    assert_eq!(
        counts,
        vec![
            json!(["rekordbox", 49, 15]),
            json!(["serato", 12, 0]),
            json!(["virtualdj", 10, 45]),
            json!(["traktor", 3, 10])
        ]
    );
    assert_eq!(all["playCount"], 74);
    assert_eq!(all["trackCount"], 29);
    assert_eq!(all["entries"][0]["sets"], 7);
    assert_eq!(all["setCount"], 14);
    assert_eq!(all["rewind"]["songs"], 71);
    assert!(all["rewind"]["previous"].is_object());
    assert!(all["art"]["mins"].as_u64().unwrap() > 0);
    assert!(all["warnings"].as_array().unwrap().is_empty());
    assert!(!all.to_string().contains("hidden-folder"));
    assert!(!all.to_string().contains("private-marker"));
    assert_eq!(app.copy_ranking_text()["ok"], true);
    let text = env.host.last_copied();
    assert!(text.contains(str_of(&all["entries"][0], "title")));
    assert!(!text.contains("hidden-folder"));
    assert_eq!(app.get_status()["history"], "rekordbox");
    assert_eq!(
        app.copy_export(&json!("csv"), &ids, &Value::Null)["ok"],
        true
    );
    assert_eq!(csv, env.host.last_copied());

    // カレンダーに渡したキーだけを受け付け、元ソフトの一覧で使うキーに戻す。
    let days = all["rewind"]["calendar"]["days"].as_array().unwrap();
    let day = days.iter().find(|d| d["date"] == "2026-11-28").unwrap();
    assert_eq!(
        app.open_ranking_day(&json!("h:serato:3"))["reason"],
        "bad_request"
    );
    assert_eq!(app.open_ranking_day(&day["key"])["ok"], true);
    env.host.with(|s| {
        assert_eq!(s.shown_history.as_deref(), Some("serato"));
        assert_eq!(s.shown_sessions.last().unwrap(), "h:serato:3");
    });
    // 対象の指定を省くと従来と同じ。合計は設定にもメインの一覧にも書かない。
    assert_eq!(app.get_ranking(&json!({"period":"2026"}))["playCount"], 49);
    assert_eq!(app.list_sessions(), main);
}

#[test]
fn combined_rewind_keeps_individual_offsets_and_overlapping_sets() {
    let env = Env::new();
    let missing = env.root.join("missing");
    let folder = env.root.join("vdj");
    common::build_virtualdj(&folder);
    common::build_traktor(&env.root.join("ni"), "4.6.0", 10);
    common::build_traktor(&env.root.join("ni"), "4.5.0", 5);
    let app = env.with_files(&missing, &missing, Some(folder.clone()));
    let options = json!({"period":"2026","sources":["virtualdj","traktor"]});
    let combined = app.get_ranking(&options);
    assert_eq!(combined["playCount"], 13);
    assert_eq!(combined["setCount"], 2);
    assert_eq!(combined["trackCount"], 11);
    assert_eq!(combined["rewind"]["djs"], 1);
    assert_eq!(combined["art"]["mins"], 24);
    assert_eq!(
        combined["rewind"]["calendar"]["days"][0]["date"],
        "2026-10-31"
    );
    assert_eq!(combined["rewind"]["calendar"]["days"][0]["songs"], 11);
    let key = &combined["rewind"]["calendar"]["days"][0]["key"];
    assert_eq!(app.open_ranking_day(key)["ok"], true);
    assert_eq!(
        env.host.with(|s| s.shown_history.clone()).as_deref(),
        Some("virtualdj")
    );
    // 最初の曲の補正を変えると、Traktor の曲の方が先になる。
    app.set_settings(&json!({"virtualdjDelay":0}));
    let changed = app.get_ranking(&options);
    let key = &changed["rewind"]["calendar"]["days"][0]["key"];
    assert_eq!(app.open_ranking_day(key)["ok"], true);
    assert_eq!(
        env.host.with(|s| s.shown_history.clone()).as_deref(),
        Some("traktor")
    );
    app.set_settings(&json!({"traktorVersion":"4.5.0"}));
    assert_eq!(app.open_ranking_day(key)["reason"], "source_changed");

    // 2027/01/01 00:00:15 の記録。45 秒を引くと 2026 年、0 秒なら 2027 年。
    fs::write(
        folder.join("History/2027-01-01.m3u"),
        "#EXTVDJ:<lastplaytime>1798729215</lastplaytime><title>Edge</title>\nX:\\Demo\\edge.mp3\n",
    )
    .unwrap();
    let boundary = app.get_ranking(&options);
    assert_eq!(boundary["years"], json!([2027, 2026]));
    assert_eq!(boundary["playCount"], 13);
    app.set_settings(&json!({"virtualdjDelay":null}));
    let corrected = app.get_ranking(&options);
    assert_eq!(corrected["years"], json!([2026]));
    assert_eq!(corrected["playCount"], 14);
    assert_eq!(corrected["breakdown"][1]["seconds"], 5);
}

#[test]
fn combined_rewind_does_not_silently_drop_unreadable_or_duplicate_sources() {
    let env = Env::new();
    let folder = env.root.join("vdj");
    common::build_virtualdj(&folder);
    let missing = env.root.join("absent");
    let app = env.with_files(&env.db, &missing, Some(folder.clone()));
    let options = json!({"period":"2026","sources":["virtualdj","rekordbox"]});
    let ok = app.get_ranking(&options);
    let first = &ok["rewind"]["calendar"]["days"][0]["key"];
    for sources in [
        json!([]),
        json!(["rekordbox", "rekordbox"]),
        json!(["unknown"]),
        json!([1]),
        json!("all"),
        Value::Null,
    ] {
        assert_eq!(
            app.get_ranking(&json!({"sources":sources}))["reason"],
            "bad_request"
        );
    }
    assert_eq!(
        app.get_ranking(&json!({"sources":"invalid"}))["reason"],
        "bad_request"
    );
    let absent = app.get_ranking(&json!({"sources":["virtualdj","serato"]}));
    assert_eq!(absent["failedSource"], "Serato");
    assert_eq!(absent["reason"], "history_missing");
    fs::write(folder.join("History/2026-11-01.m3u"), [0xff, 0xff]).unwrap();
    let failed = app.get_ranking(&options);
    assert_eq!(failed["failedSource"], "VirtualDJ");
    assert_eq!(
        app.get_ranking(&json!({"period":"2026","sources":"saved"})),
        failed
    );
    assert_eq!(failed["reason"], "history_unreadable");
    assert!(failed.get("playCount").is_none());
    assert_eq!(app.open_ranking_day(first)["ok"], true);
    assert_eq!(
        app.get_ranking(&json!({"sources":["rekordbox"]}))["ok"],
        true
    );
    common::build_virtualdj(&folder);
    fs::remove_file(folder.join("settings.xml")).unwrap();
    fs::write(folder.join("History/2026-11-02.m3u"), [0xff, 0xff]).unwrap();
    let warnings = app.get_ranking(&options);
    assert_eq!(warnings["breakdown"][1]["skipped"], 1);
    assert_eq!(warnings["warnings"].as_array().unwrap().len(), 2);
    assert!(warnings["warnings"].to_string().contains("45 秒"));
}

#[test]
fn rewind_remembers_manual_selection_across_restarts_and_can_return_to_all_or_main() {
    let env = Env::new();
    let vdj = env.root.join("vdj");
    common::build_virtualdj(&vdj);
    let missing = env.root.join("absent");
    let reopen = || env.with_files(&env.db, &missing, Some(vdj.clone()));
    let initial = json!({"period":"2026", "sources":"saved"});
    let app = reopen();
    assert_eq!(
        app.get_ranking(&initial)["selectedSources"],
        json!(["rekordbox", "virtualdj"])
    );
    let vdj_only = json!({"period":"2026", "sources":["virtualdj"], "rememberSources":true});
    assert_eq!(app.get_ranking(&vdj_only)["saved"], true);
    assert_eq!(app.get_status()["history"], "rekordbox");
    // 期間変更・F5 と失敗した変更では選択を書き換えない。
    app.get_ranking(&json!({"period":"2025","sources":["rekordbox"],"refresh":true}));
    assert_eq!(
        app.get_ranking(&json!({"sources":["serato"], "rememberSources":true}))["ok"],
        false
    );
    drop(app);

    let unavailable = env
        .with_files(&env.db, &missing, None)
        .get_ranking(&initial);
    assert_eq!(unavailable["reason"], "history_missing");
    assert_eq!(unavailable["selectedSources"], json!(["virtualdj"]));
    let app = reopen();
    let restored = app.get_ranking(&initial);
    assert_eq!(restored["selectedSources"], json!(["virtualdj"]));
    assert_eq!(restored["playCount"], 10);
    assert_eq!(
        app.get_ranking(&json!({"period":"2026","rememberSources":true}))["saved"],
        true
    );
    drop(app);
    let app = reopen();
    assert_eq!(
        app.get_ranking(&initial)["breakdown"][0]["source"],
        "rekordbox"
    );
    assert_eq!(app.open_history(&json!("virtualdj"))["ok"], true);
    assert_eq!(
        app.get_ranking(&initial)["breakdown"][0]["source"],
        "virtualdj"
    );
    let all = json!({"period":"2026","sources":["virtualdj","rekordbox"],"rememberSources":true});
    assert_eq!(app.get_ranking(&all)["saved"], true);
    drop(app);
    common::build_traktor(&env.root.join("ni"), "4.6.0", 10);
    assert_eq!(
        reopen().get_ranking(&initial)["selectedSources"],
        json!(["rekordbox", "virtualdj", "traktor"])
    );
}

#[test]
fn combined_rewind_never_counts_an_import_alongside_its_original() {
    let env = Env::new();
    let folder = export_month(&env, "2026-11");
    assert_eq!(import(&env, &folder)["ok"], true);
    let result = env.app.get_ranking(&json!({"period":"2026"}));
    assert_eq!(result["fromBundle"], true);
    assert_eq!(result["histories"], json!([]));
    assert_eq!(
        env.app
            .get_ranking(&json!({"period":"2026", "sources":"saved"})),
        result
    );
    assert_eq!(result["breakdown"], json!([]));
    assert_eq!(
        env.app
            .set_settings(&json!({"rewindSources":["virtualdj"]}))["ok"],
        true
    );
    assert_eq!(
        env.app
            .get_ranking(&json!({"period":"2026","sources":"saved","rememberSources":true})),
        result
    );
    assert_eq!(
        env.app.get_settings()["settings"]["rewindSources"],
        json!(["virtualdj"])
    );
    assert_eq!(
        env.app.get_ranking(&json!({"sources":["rekordbox"]}))["reason"],
        "source_changed"
    );
}

#[test]
fn file_history_cache_is_disposable_and_does_not_keep_paths_or_other_settings() {
    let env = Env::new();
    let vdj = env.root.join("vdj");
    common::build_virtualdj(&vdj);
    common::build_traktor(&env.root.join("ni"), "4.6.0", 10);
    let missing = env.root.join("serato/master.sqlite");
    let open = || env.with_files(&env.db, &missing, Some(vdj.clone()));
    let file = env.ud.join("cache/history.sqlite3");
    let options = json!({"period":"2026","sources":["virtualdj","traktor"]});
    let app = open();
    assert!(!file.exists());
    let initial = app.get_ranking(&options);
    assert_eq!(initial["playCount"], 13);
    assert!(initial["entries"].to_string().contains("空 & 海"));
    drop(app);
    let bytes = fs::read(&file).unwrap();
    let data = String::from_utf8_lossy(&bytes);
    for marker in [
        "private-marker",
        "hidden-folder",
        "X:\\",
        ".mp3",
        "Transport.PlayedStateDelay",
    ] {
        assert!(!data.contains(marker));
    }
    for kind in [
        "virtualdj.history",
        "virtualdj.tags",
        "virtualdj.seconds",
        "traktor.history",
        "traktor.seconds",
    ] {
        assert!(data.contains(kind), "{kind}");
    }
    let app = open();
    let read = app.get_ranking(&options);
    assert_eq!(read["entries"], initial["entries"]);
    assert_eq!(read["breakdown"], initial["breakdown"]);
    assert_eq!(read["rewind"], initial["rewind"]);
    drop(app);

    // 補正前の記録は共通。変わった設定と曲情報だけ読み直せる。
    fs::write(
        vdj.join("settings.xml"),
        "<s><historyDelay>0</historyDelay></s>",
    )
    .unwrap();
    let database = vdj.join("database.xml");
    let xml = fs::read_to_string(&database).unwrap();
    fs::write(&database, xml.replace("空 &amp; 海", "New Album")).unwrap();
    let app = open();
    let updated = app.get_ranking(&options);
    assert_eq!(updated["breakdown"][0]["seconds"], 0);
    assert!(updated["entries"].to_string().contains("New Album"));
    assert_eq!(updated["playCount"], 13);
    // ファイルの更新時刻と大きさを保った修正でも、Rewind の F5 では再解析する。
    let settings = vdj.join("settings.xml");
    let modified = settings.metadata().unwrap().modified().unwrap();
    fs::write(&settings, "<s><historyDelay>8</historyDelay></s>").unwrap();
    fs::File::options()
        .write(true)
        .open(&settings)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::remove_file(&database).unwrap();
    let mut forced = options.clone();
    forced["refresh"] = json!(true);
    let result = app.get_ranking(&forced);
    assert_eq!(result["breakdown"][0]["seconds"], 8);
    assert!(!result["entries"].to_string().contains("New Album"));
    drop(app);
    assert_eq!(
        open().get_ranking(&options)["breakdown"],
        result["breakdown"]
    );

    fs::write(&file, b"broken").unwrap();
    assert_eq!(open().get_ranking(&options)["entries"], result["entries"]);
    assert_eq!(fs::read(&file).unwrap(), b"broken");
    fs::remove_file(&file).unwrap();
    assert_eq!(open().get_ranking(&options)["entries"], result["entries"]);
    assert!(file.is_file());
    fs::remove_file(vdj.join("History/2026-11-01.m3u")).unwrap();
    let absent = open().get_ranking(&options);
    assert_eq!(absent["failedSource"], "VirtualDJ");
    assert_eq!(absent["reason"], "history_missing");
}
