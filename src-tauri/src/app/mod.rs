//! 画面から呼ばれる処理。
//!
//! 想定内の失敗は `{"ok": false, "reason": ...}` で返す。鍵は戻り値に入れない。
//! ウィンドウと OS に関わる操作は `Host` を通す（Tauri に依存しないので、試験では偽物を渡す）。
//! 戻り値の JSON は v0.1.0（Python 版）の画面との境界と同じ形にそろえる（非有限は null、整数値の float は int）。
//!
//! ロック：状態の Mutex を持ったまま、`Host` の関数と DB の読み取りは呼ばない。

mod bundle;
mod combined;
mod edits;
mod imported;
mod input;
mod json;
mod library;
mod links;
mod preview;
mod ranking;
mod sample;
mod share;
mod template_manager;
mod templates;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use crate::artwork::ArtworkLoader;
use crate::capture::{CaptureError, Clip, Scale};
use crate::export::common::{ExportRequest, ExportResult};
use crate::export::{format_spec, render};
use crate::history::{
    list_plays, list_plays_in_range, list_sessions, list_tracks_in_range, list_tracks_in_session,
};
use crate::jscompat::py_strip;
use crate::json_file::write_file_atomic;
use crate::logs;
use crate::model::{PlayedTime, PlayedTimeSource, PlayedTrack, Session};
use crate::rb::key::key_sources::is_key_format;
use crate::rb::paths::{
    current_env, nt_dirname, read_playback_time, rekordbox_settings_path, resolve_db_path,
    share_dir_of, PlatformEnv,
};
use crate::rb::schema::HistoryError;
use crate::rewind::Play;
use crate::secure_store::{KeyStore, SecureStore};
use crate::serato;
use crate::settings::{
    clean_dj_name, load_settings_detailed, normalize, save_settings, HistorySource, Settings,
    SettingsIssue, ThemeChoice,
};
use crate::source::{DbSource, SourceError};
use crate::sync::lock;
use crate::traktor::Traktor;
use crate::update::{CHECK_INTERVAL, FIRST_CHECK_DELAY};
use crate::virtualdj::VirtualDj;

pub use bundle::{
    bundle_track_json, BUNDLE_ARTWORK_DIR, BUNDLE_DATA_FILE, BUNDLE_FORMAT, BUNDLE_VERSION,
};
use imported::ImportedBundle;
use input::has_extension;
pub use input::{
    parse_elapsed, parse_local_input, parse_month, parse_session_key, parse_shift, session_key,
};
pub use json::sanitize;
use json::{json_strings, played_time_json, rejected_json, session_json, track_json};
use library::LibraryCache;
pub use library::LIBRARY_DIR;
pub use links::LINKS;
use preview::PreviewState;
use ranking::RankingState;
pub use share::ShareLink;
use template_manager::TemplatesStamp;
use templates::{sorted_names, template_fallback_warning, TemplateChecks};

/// 選んだ曲を保存するときの種類の表示
const FILE_TYPE_LABELS: &[(&str, &str)] = &[
    ("html", "HTML"),
    ("csv", "CSV"),
    ("json", "JSON"),
    ("txt", "テキスト"),
    ("cue", "CUE"),
    ("png", "PNG 画像"),
];
const TOOL_VERSION: &str = crate::VERSION;
/// 配布用のビルドで scripts/build-release.mjs が渡したビルドの情報（JSON）。それ以外のビルドでは空
const BUILD_INFO: &str = env!("MIXLINER_BUILD_INFO");

/// ビルドの情報を、画面に渡す形（ビルド日時とコミット日時はミリ秒、コミットは 7 桁、未コミットの変更の有無）に
/// して返す。空や形の違うもの（npm run dev、テスト）は null（画面は「開発中」と出す）。
pub fn build_info_json(raw: &str) -> Value {
    let Ok(Value::Object(info)) = serde_json::from_str::<Value>(raw) else {
        return Value::Null;
    };
    let built_at = info.get("builtAt").and_then(Value::as_i64);
    let commit = info
        .get("commit")
        .and_then(Value::as_str)
        .filter(|c| c.len() >= 7 && c.chars().all(|ch| ch.is_ascii_hexdigit()));
    let (Some(built_at), Some(commit)) = (built_at, commit) else {
        return Value::Null;
    };
    json!({
        "builtAt": built_at,
        "commit": &commit[..7],
        "commitAt": info.get("commitAt").and_then(Value::as_i64),
        "dirty": info.get("dirty").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// メインの画面から呼べる関数
pub const MAIN_COMMANDS: &[&str] = &[
    "get_status",
    "list_sessions",
    "list_tracks",
    "copy_export",
    "save_export",
    "submit_key",
    "get_settings",
    "set_settings",
    "open_preview",
    "open_ranking",
    "get_rewind_year",
    "open_template_manager",
    "apply_update",
    "export_bundle",
    "import_bundle",
    "open_history",
    "list_library",
    "open_library",
    "delete_library",
    "open_link",
    "quit",
];

/// セトリ編集・画像化の画面から呼べる関数
pub const PREVIEW_COMMANDS: &[&str] = &[
    "get_preview",
    "show_template",
    "update_preview_layout",
    "edit_preview",
    "set_preview_typing",
    "copy_preview_export",
    "save_preview_export",
    "save_preview_image",
    "copy_preview_image",
    "open_share_composer",
    "copy_share_text",
    "freeze_preview",
    "save_preview_html",
    "manage_template",
    "templates_changed",
];

/// Rewind の画面から呼べる関数
pub const RANKING_COMMANDS: &[&str] = &[
    "get_ranking",
    "open_ranking_day",
    "update_ranking_layout",
    "copy_ranking_text",
    "save_ranking_image",
    "copy_ranking_image",
    "open_share_composer",
    "copy_share_text",
    "freeze_ranking",
];

/// テンプレートの管理の画面から呼べる関数
pub const TEMPLATES_COMMANDS: &[&str] = &[
    "get_templates",
    "show_template",
    "copy_template_prompt",
    "edit_template_html",
    "template_files_stamp",
    "pick_template_file",
    "check_template",
    "copy_fix_prompt",
    "save_template",
    "rename_template",
    "delete_template",
    "open_templates_folder",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Main,
    Preview,
    Ranking,
    Templates,
}

/// セトリ編集・画像化で直した内容が消える操作。消す前に確かめるときの文を決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discard {
    /// セトリ編集・画像化のウィンドウを閉じる
    ClosePreview,
    /// 別の曲で開き直す
    ReopenPreview,
    /// アプリを終了する（メインのウィンドウを閉じる）
    Quit,
    /// 更新して再起動する
    Update,
}

impl Discard {
    pub fn message(self) -> &'static str {
        match self {
            Discard::ClosePreview => {
                "直した内容が残っています。閉じると消えます。\n\n閉じますか？"
            }
            Discard::ReopenPreview => {
                "セトリ編集・画像化に、直した内容が残っています。開き直すと消えます。\n\n開き直しますか？"
            }
            Discard::Quit => {
                "セトリ編集・画像化に、直した内容が残っています。終了すると消えます。\n\n終了しますか？"
            }
            Discard::Update => {
                "セトリ編集・画像化に、直した内容が残っています。再起動すると消えます。\n\n更新して再起動しますか？"
            }
        }
    }
}

/// ウィンドウや OS に関わる操作。Tauri 側と、試験の偽物が実装する。
pub trait Host: Send + Sync {
    fn copy_text(&self, text: &str) -> std::io::Result<()>;
    /// 保存先を尋ねる。取り消されたら None。type_label は「CSV」など、extension は "csv" など
    fn ask_save_path(
        &self,
        window: WindowKind,
        directory: &str,
        file_name: &str,
        type_label: &str,
        extension: &str,
    ) -> Option<String>;
    /// 読むファイルを尋ねる。title はダイアログの見出し、type_label は extensions の種類の名前。取り消されたら None
    fn ask_open_file(
        &self,
        window: WindowKind,
        directory: &str,
        title: &str,
        type_label: &str,
        extensions: &[&str],
    ) -> Option<String>;
    /// フォルダを尋ねる。title はダイアログの見出し。取り消されたら None
    fn ask_folder(&self, window: WindowKind, directory: &str, title: &str) -> Option<String>;
    /// セトリ画像のウィンドウを開く（開いていれば読み直す）。serial は毎回増える番号（URL の ?v= に使う）
    fn open_preview(&self, serial: u64) -> bool;
    /// セトリ画像のウィンドウが開いているか
    fn preview_is_open(&self) -> bool;
    /// Rewind のウィンドウを開く（開いていれば読み直す）。serial は open_preview と同じ
    fn open_ranking(&self, serial: u64) -> bool;
    /// Rewind のウィンドウが開いているか
    fn ranking_is_open(&self) -> bool;
    /// メインを前に出し、その履歴を開かせる。key は session_key の形
    fn show_session(&self, key: &str, source: Option<&str>) -> bool;
    /// テンプレートの管理のウィンドウを開く。開いていれば、読み直さずに前に出す（書きかけの文を消さないため）。
    /// from は開いた元のウィンドウ（閉じたらそこへ戻す）
    fn open_templates(&self, from: WindowKind) -> bool;
    /// テンプレートの管理のウィンドウが開いているか
    fn templates_is_open(&self) -> bool;
    /// window（Preview か Ranking）の、clip の範囲を PNG で撮る
    fn capture(
        &self,
        window: WindowKind,
        clip: Clip,
        scale: Scale,
    ) -> Result<Vec<u8>, CaptureError>;
    /// window（Preview か Ranking）の見た目を、今のまま止める（true）、戻す（false）。
    /// 撮影の間、ウィンドウの中身が切り替わって見えないようにする
    fn freeze(&self, window: WindowKind, frozen: bool);
    fn copy_image(&self, png: &[u8]) -> std::io::Result<()>;
    fn open_folder(&self, path: &str) -> std::io::Result<()>;
    /// ファイルの入っているフォルダを開き、そのファイルを選んだ状態で見せる
    fn reveal_file(&self, path: &str) -> std::io::Result<()>;
    /// 既定のブラウザで開く。url は links.rs に固定したものだけ
    fn open_url(&self, url: &'static str) -> std::io::Result<()>;
    /// 投稿文だけを付けた X または Bluesky の投稿画面を開く。
    fn open_composer(&self, link: &ShareLink) -> std::io::Result<()>;
    /// 開いているすべてのウィンドウと、これから開くウィンドウのテーマを変える
    fn set_theme(&self, theme: ThemeChoice);
    /// 直した内容を消してよいか尋ねる。消してよければ true。すでに尋ねている間は false
    fn confirm_discard(&self, window: WindowKind, discard: Discard) -> bool;
    /// メインのウィンドウを閉じる（閉じるボタンと同じ。直した内容が残っていれば尋ねる）
    fn quit(&self);
    /// 新しい版を探す（通信する）。見つかったら版の文字列。
    /// 配布用のインストールでない、新しい版がない、失敗したときは None
    fn find_update(&self) -> Option<String>;
    /// find_update で見つけた版をダウンロードする（通信する）。済んだら true
    fn download_update(&self) -> bool;
    /// ダウンロードした版を入れて起動し直す（アプリを終える）。始められなければ false
    fn apply_update(&self) -> bool;
}

pub struct AppOptions {
    pub user_data: PathBuf,
    pub dev_db_path: Option<String>,
    pub dev_plain: bool,
    /// Serato の履歴の DB の場所。試験では架空の DB か None を渡す
    pub serato_db_path: Option<PathBuf>,
    /// ホームと、曲のドライブ直下の DB も探すか（テストでは false）
    pub virtualdj_home: Option<(PathBuf, bool)>,
    pub traktor_root: Option<PathBuf>,
    pub host: Arc<dyn Host>,
    /// None なら SecureStore(user_data/key.dpapi)
    pub key_store: Option<Arc<dyn KeyStore>>,
    /// None なら paths::current_env()。試験では架空の APPDATA を渡す（環境変数を書き換えない）
    pub env: Option<PlatformEnv>,
    /// 設定に時刻帯が保存されていないときの表示の時刻帯。試験では固定値を渡す
    pub default_time_zone: String,
}

/// 見つけた新しい版
#[derive(Clone)]
struct UpdateStatus {
    version: String,
    /// ダウンロードが済み、入れられる
    ready: bool,
}

/// 一覧に出す曲の出どころ
#[derive(Clone)]
enum Origin {
    /// rekordbox の DB（毎回読む）
    Db,
    /// Serato の DB（毎回読む）
    Serato,
    VirtualDj,
    /// view() で確定した版番号。切り替え時は空で、まだ版を決めていない。
    Traktor(String),
    /// 読み込んだデータ一式（メモリにだけ持つ）
    Bundle(Arc<ImportedBundle>),
}

impl Origin {
    fn source(&self) -> Option<HistorySource> {
        Some(match self {
            Origin::Db => HistorySource::Rekordbox,
            Origin::Serato => HistorySource::Serato,
            Origin::VirtualDj => HistorySource::VirtualDj,
            Origin::Traktor(_) => HistorySource::Traktor,
            Origin::Bundle(_) => return None,
        })
    }

    fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Origin::Traktor(a), Origin::Traktor(b)) => a == b,
            (Origin::VirtualDj, Origin::VirtualDj)
            | (Origin::Db, Origin::Db)
            | (Origin::Serato, Origin::Serato) => true,
            (Origin::Bundle(shown), Origin::Bundle(current)) => Arc::ptr_eq(shown, current),
            _ => false,
        }
    }
}

/// 1 つの Mutex でまとめて守る状態
struct State {
    settings: Settings,
    /// 履歴と曲の一覧をどこから読むか。履歴の切り替えとデータ一式の開閉で変える。
    view: Origin,
    /// 最後に一覧へ出した曲。出力はこの中から選ぶ
    tracks: HashMap<String, PlayedTrack>,
    /// tracks の出どころ（再生時間設定とアートワークの読み先を決める）。view を変えても、一覧を読み直すまでは変えない
    tracks_origin: Origin,
    tracks_played: Option<PlayedTime>,
    preview: Option<PreviewState>,
    preview_serial: u64,
    /// Rewind のウィンドウの内容（get_ranking が作る）
    ranking: Option<RankingState>,
    ranking_serial: u64,
    /// セトリ編集・画像化が最後に読んだときの、テンプレートのフォルダの様子（template_manager.rs）
    templates_seen: TemplatesStamp,
    /// テンプレートの管理のウィンドウで、次に選ぶ名前
    template_focus: Option<String>,
    last_save_dir: String,
    update: Option<UpdateStatus>,
}

/// 選んだ曲（一覧の順）、基準の曲の位置、タイトル
struct Selected {
    tracks: Vec<PlayedTrack>,
    base_index: usize,
    title: Option<String>,
    /// tracks の各曲の、一覧（選んでいない曲も含む）で次にある曲の created_at。最後の曲は None
    next_created_at: Vec<Option<DateTime<Utc>>>,
    /// options の djName（整えた値）。無ければ読み込んだデータの DJ 名。None なら設定の DJ 名を使う
    dj_name: Option<String>,
    /// tracks の出どころ
    origin: Origin,
    played: Option<PlayedTime>,
}

pub struct Application {
    user_data: PathBuf,
    settings_path: PathBuf,
    dev_db_path: Option<String>,
    dev_plain: bool,
    host: Arc<dyn Host>,
    key_store: Arc<dyn KeyStore>,
    env: PlatformEnv,
    state: Mutex<State>,
    source: Mutex<Arc<DbSource>>,
    /// Serato の DB。ファイルが無いこともある
    serato: Option<DbSource>,
    virtualdj: Option<VirtualDj>,
    traktor: Option<Traktor>,
    template_checks: Mutex<TemplateChecks>,
    /// false の間は、設定の画面の保存以外では settings.json を書かない（読めなかったとき）
    settings_writable: AtomicBool,
    settings_issue: Option<SettingsIssue>,
    /// settings.json を書く順番を守るための Mutex。state のロックを持ったまま書かないために別に持つ。
    /// 取る順番は settings_write、state の順（state を持ったまま取らない）
    settings_write: Mutex<()>,
    /// 取り込んだデータの要約の覚え（library.rs）
    library_cache: Mutex<LibraryCache>,
    /// 取り込みと削除を 1 つずつ行うための Mutex。取る順番は library_write、state の順
    library_write: Mutex<()>,
    /// 取り込みの進み具合（写したアートワークの数、全体の数）。取り込んでいる間だけ Some（library.rs）
    import_progress: Mutex<Option<(usize, usize)>>,
}

/// Rewind が 1 つの履歴から読んだ期間の曲と全期間の記録
struct HistoryPlays {
    tracks: Vec<PlayedTrack>,
    plays: Vec<Play>,
    skipped: usize,
}

/// 曲を読む範囲
enum TrackQuery {
    /// 履歴プレイリスト（None は HistoryID のない行）
    Session(Option<String>),
    /// created_at が [from, to) の曲
    Range(DateTime<Utc>, DateTime<Utc>),
    /// Range と同じ曲。DB からはマイタグを読まない（集計用）
    Plays(DateTime<Utc>, DateTime<Utc>),
}

impl TrackQuery {
    fn read(&self, db: &rusqlite::Connection) -> Result<Vec<PlayedTrack>, HistoryError> {
        match self {
            TrackQuery::Session(history_id) => list_tracks_in_session(db, history_id.as_deref()),
            TrackQuery::Range(from, to) => list_tracks_in_range(db, *from, *to),
            TrackQuery::Plays(from, to) => list_plays_in_range(db, *from, *to),
        }
    }

    /// Serato の DB から読む。条件は read と同じ
    fn read_serato(
        &self,
        db: &rusqlite::Connection,
        zone: &str,
    ) -> Result<Vec<PlayedTrack>, HistoryError> {
        match self {
            TrackQuery::Session(history_id) => {
                serato::list_tracks_in_session(db, history_id.as_deref(), zone)
            }
            TrackQuery::Range(from, to) | TrackQuery::Plays(from, to) => {
                serato::list_tracks_in_range(db, *from, *to, zone)
            }
        }
    }

    /// 読み込んだデータの曲（再生順）から選ぶ。条件は read と同じ
    fn pick(&self, tracks: &[PlayedTrack]) -> Vec<PlayedTrack> {
        tracks
            .iter()
            .filter(|track| match self {
                TrackQuery::Session(history_id) => {
                    track.history_id.as_deref().filter(|id| !id.is_empty()) == history_id.as_deref()
                }
                TrackQuery::Range(from, to) | TrackQuery::Plays(from, to) => {
                    *from <= track.created_at_utc && track.created_at_utc < *to
                }
            })
            .cloned()
            .collect()
    }
}

fn fail(reason: &str) -> Value {
    json!({"ok": false, "reason": reason})
}

/// 書き出したファイルを保存する。保存先のフォルダは選ばれたものなので、作らない。
fn write_output(path: &str, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    let target = Path::new(path);
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        }
    }
    write_file_atomic(target, data)
}

/// 設定を保存する。保存したら true、書かなかった（読めなかった設定のとき）か失敗したら false。
fn persist_settings(path: &Path, settings: &Settings, writable: &AtomicBool) -> bool {
    if !writable.load(Ordering::Relaxed) {
        logs::failure("settings.save_skipped", None);
        return false;
    }
    if save_settings(path, settings).is_err() {
        logs::failure("settings.save", Some("OSError"));
        return false;
    }
    true
}

fn create_source(
    settings: &Settings,
    dev_db_path: Option<&str>,
    dev_plain: bool,
    env: &PlatformEnv,
    key_store: &Arc<dyn KeyStore>,
) -> Arc<DbSource> {
    let override_path = dev_db_path
        .filter(|path| !path.is_empty())
        .or(settings.db_path_override.as_deref());
    let db_path = resolve_db_path(override_path, env);
    let key_sources = if dev_plain {
        Vec::new()
    } else {
        settings.key_sources.clone()
    };
    Arc::new(DbSource::with_env(
        db_path,
        dev_plain,
        Arc::clone(key_store),
        key_sources,
        env.clone(),
    ))
}

fn db_exists(source: &DbSource) -> bool {
    source
        .db_path()
        .is_some_and(|path| !path.is_empty() && Path::new(path).is_file())
}

/// 使える履歴のうち前回の選択を優先。何もないときは設定・取り込みの案内を出す。
fn available(
    rekordbox: &DbSource,
    serato: Option<&DbSource>,
    vdj: Option<&VirtualDj>,
    traktor: Option<&Traktor>,
) -> Vec<HistorySource> {
    let mut choices = Vec::new();
    if db_exists(rekordbox) {
        choices.push(HistorySource::Rekordbox);
    }
    if serato.is_some_and(db_exists) {
        choices.push(HistorySource::Serato);
    }
    if vdj.is_some_and(VirtualDj::available) {
        choices.push(HistorySource::VirtualDj);
    }
    if traktor.is_some_and(|t| !t.versions().is_empty()) {
        choices.push(HistorySource::Traktor);
    }
    choices
}

fn home(settings: &Settings, choices: &[HistorySource]) -> HistorySource {
    settings
        .history_source
        .filter(|s| choices.contains(s))
        .or_else(|| choices.first().copied())
        .unwrap_or(HistorySource::Rekordbox)
}

fn origin_of(source: HistorySource) -> Origin {
    match source {
        HistorySource::Rekordbox => Origin::Db,
        HistorySource::Serato => Origin::Serato,
        HistorySource::VirtualDj => Origin::VirtualDj,
        HistorySource::Traktor => Origin::Traktor(String::new()),
    }
}

/// ExportRequest の必須の項目を埋める。残りの項目は呼ぶ側で足す。
fn base_request<'a>(
    settings: &'a Settings,
    played: PlayedTime,
    tracks: &'a [PlayedTrack],
    base_index: usize,
    title: Option<&'a str>,
) -> ExportRequest<'a> {
    let mut request = ExportRequest::new(
        tracks,
        played,
        &settings.display_time_zone,
        Utc::now(),
        TOOL_VERSION,
    );
    request.base_index = base_index;
    request.title = title;
    request.dj_name = &settings.dj_name;
    request
}

impl Application {
    pub fn new(options: AppOptions) -> Self {
        let settings_path = options.user_data.join("settings.json");
        let loaded = load_settings_detailed(&settings_path, &options.default_time_zone);
        let settings = loaded.settings;
        let settings_writable = AtomicBool::new(loaded.issue != Some(SettingsIssue::Unreadable));
        let env = options.env.unwrap_or_else(current_env);
        let key_store: Arc<dyn KeyStore> = options
            .key_store
            .unwrap_or_else(|| Arc::new(SecureStore::new(options.user_data.join("key.dpapi"))));
        let source = create_source(
            &settings,
            options.dev_db_path.as_deref(),
            options.dev_plain,
            &env,
            &key_store,
        );
        // DJ ソフトの読み取り先と重なる保存先ではキャッシュを無効にする。
        let cache = crate::cache_db::CacheDb::for_app(
            &options.user_data,
            &[
                source.db_path().and_then(|p| Path::new(p).parent()),
                options.serato_db_path.as_deref().and_then(Path::parent),
                options
                    .virtualdj_home
                    .as_ref()
                    .map(|(path, _)| path.as_path()),
                options.traktor_root.as_deref(),
            ],
        );
        // 暗号化されていないので、鍵なしで開く
        let serato = options.serato_db_path.map(|path| {
            DbSource::with_env(
                Some(path.to_string_lossy().into_owned()),
                true,
                Arc::clone(&key_store),
                Vec::new(),
                env.clone(),
            )
        });
        let virtualdj = options
            .virtualdj_home
            .map(|home| VirtualDj::new(home, cache.clone()));
        let traktor = options
            .traktor_root
            .map(|root| Traktor::new(root, options.default_time_zone, cache));
        let origin = origin_of(home(
            &settings,
            &available(
                &source,
                serato.as_ref(),
                virtualdj.as_ref(),
                traktor.as_ref(),
            ),
        ));
        Application {
            user_data: options.user_data,
            settings_path,
            dev_db_path: options.dev_db_path,
            dev_plain: options.dev_plain,
            host: options.host,
            key_store,
            env,
            state: Mutex::new(State {
                settings,
                view: origin.clone(),
                tracks: HashMap::new(),
                tracks_origin: origin,
                tracks_played: None,
                preview: None,
                preview_serial: 0,
                ranking: None,
                ranking_serial: 0,
                templates_seen: Vec::new(),
                template_focus: None,
                last_save_dir: String::new(),
                update: None,
            }),
            source: Mutex::new(source),
            serato,
            virtualdj,
            traktor,
            template_checks: Mutex::new(HashMap::new()),
            settings_writable,
            settings_issue: loaded.issue,
            settings_write: Mutex::new(()),
            library_cache: Mutex::new(HashMap::new()),
            library_write: Mutex::new(()),
            import_progress: Mutex::new(None),
        }
    }

    /// 起動時に鍵の解決と、新しい版の確認を始める。どちらも通信で待つことがあるので別スレッドで行う。
    pub fn start(self: &Arc<Self>) {
        let source = self.source();
        let _ = std::thread::Builder::new()
            .name("key-prepare".to_string())
            .spawn(move || source.prepare());
        let app = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("update-check".to_string())
            .spawn(move || app.update_loop(FIRST_CHECK_DELAY, CHECK_INTERVAL));
    }

    /// 最初の確認まで first 待ち、その後は interval ごとに確かめる。ダウンロードまで済んだ後も続け、
    /// 起動したままの間にさらに新しい版が出たら、それに差し替える。
    pub fn update_loop(&self, first: Duration, interval: Duration) {
        std::thread::sleep(first);
        loop {
            self.check_update();
            std::thread::sleep(interval);
        }
    }

    /// 新しい版を 1 回探し、見つかったらダウンロードまで済ませる。結果は get_status の update に出す。
    /// 見つけた版の準備ができていれば true。失敗は画面に出さない（ログは Host の側で残す）。
    /// 準備のできた版があるときは、より新しい版のダウンロードが済むまで、それを出したままにする。
    pub fn check_update(&self) -> bool {
        let Some(version) = self.host.find_update() else {
            return false;
        };
        {
            let mut state = lock(&self.state);
            match state.update.as_ref() {
                Some(update) if update.ready && update.version == version => return true,
                Some(update) if update.ready => {}
                _ => {
                    state.update = Some(UpdateStatus {
                        version: version.clone(),
                        ready: false,
                    })
                }
            }
        }
        let downloaded = self.host.download_update();
        let mut state = lock(&self.state);
        if downloaded {
            state.update = Some(UpdateStatus {
                version,
                ready: true,
            });
        } else if !state.update.as_ref().is_some_and(|update| update.ready) {
            state.update = None;
        }
        downloaded
    }

    fn source(&self) -> Arc<DbSource> {
        Arc::clone(&lock(&self.source))
    }

    fn settings(&self) -> Settings {
        lock(&self.state).settings.clone()
    }

    /// 設定の画面のテーマ。起動のとき、ウィンドウを作る前に使う
    pub fn theme(&self) -> ThemeChoice {
        lock(&self.state).settings.theme
    }

    /// 名前で呼び分ける。知らない名前と、その窓に許可されていない名前は None。
    /// 省略された引数は Null として扱う。
    pub fn dispatch(&self, window: WindowKind, name: &str, args: &[Value]) -> Option<Value> {
        static NULL: Value = Value::Null;
        let arg = |index: usize| args.get(index).unwrap_or(&NULL);
        let allowed = match window {
            WindowKind::Main => MAIN_COMMANDS,
            WindowKind::Preview => PREVIEW_COMMANDS,
            WindowKind::Ranking => RANKING_COMMANDS,
            WindowKind::Templates => TEMPLATES_COMMANDS,
        };
        if !allowed.contains(&name) {
            return None;
        }
        let value = match name {
            "get_status" => self.get_status(),
            "list_sessions" => self.list_sessions_from_screen(arg(0)),
            "list_tracks" => self.list_tracks(arg(0)),
            "copy_export" => self.copy_export(arg(0), arg(1), arg(2)),
            "save_export" => self.save_export(arg(0), arg(1), arg(2)),
            "submit_key" => self.submit_key(arg(0)),
            "get_settings" => self.get_settings(),
            "set_settings" => self.set_settings(arg(0)),
            "open_preview" => self.open_preview(arg(0), arg(1)),
            "open_ranking" => self.open_ranking(),
            "get_rewind_year" => self.get_rewind_year(),
            "open_template_manager" => self.open_template_manager(),
            "manage_template" => self.manage_template(arg(0)),
            "templates_changed" => self.templates_changed(),
            "open_templates_folder" => self.open_templates_folder(),
            "apply_update" => self.apply_update(),
            "export_bundle" => self.export_bundle(arg(0)),
            "import_bundle" => self.import_bundle(),
            "open_history" => self.open_history(arg(0)),
            "list_library" => self.list_library(),
            "open_library" => self.open_library(arg(0)),
            "delete_library" => self.delete_library(arg(0)),
            "open_link" => self.open_link(arg(0)),
            "open_share_composer" => self.open_share_composer(arg(0)),
            "copy_share_text" => self.copy_share_text(arg(0)),
            "quit" => self.quit(),
            "get_preview" => self.get_preview(arg(0)),
            "update_preview_layout" => self.update_preview_layout(arg(0)),
            "save_preview_image" => self.save_preview_image(arg(0)),
            "copy_preview_image" => self.copy_preview_image(arg(0)),
            "freeze_preview" => self.freeze_preview(arg(0)),
            "save_preview_html" => self.save_preview_html(arg(0)),
            "edit_preview" => self.edit_preview(arg(0)),
            "set_preview_typing" => self.set_preview_typing(arg(0)),
            "copy_preview_export" => self.copy_preview_export(arg(0)),
            "save_preview_export" => self.save_preview_export(arg(0)),
            "get_ranking" => self.get_ranking(arg(0)),
            "open_ranking_day" => self.open_ranking_day(arg(0)),
            "update_ranking_layout" => self.update_ranking_layout(arg(0)),
            "copy_ranking_text" => self.copy_ranking_text(),
            "save_ranking_image" => self.save_ranking_image(arg(0)),
            "copy_ranking_image" => self.copy_ranking_image(arg(0)),
            "freeze_ranking" => self.freeze_ranking(arg(0)),
            "get_templates" => self.get_templates(),
            "show_template" => self.show_template(arg(0)),
            "copy_template_prompt" => self.copy_template_prompt(arg(0)),
            "edit_template_html" => self.edit_template_html(arg(0)),
            "template_files_stamp" => self.template_files_stamp(),
            "pick_template_file" => self.pick_template_file(),
            "check_template" => self.check_template(arg(0)),
            "copy_fix_prompt" => self.copy_fix_prompt(arg(0)),
            "save_template" => self.save_template(arg(0)),
            "rename_template" => self.rename_template(arg(0)),
            "delete_template" => self.delete_template(arg(0)),
            _ => return None,
        };
        Some(value)
    }

    /// アプリを終える。終わるのは、この応答を返した後のことがある。
    pub fn quit(&self) -> Value {
        self.host.quit();
        json!({"ok": true})
    }

    // ---- 再生時間設定 ----

    fn file_played_time(&self) -> Option<i64> {
        read_playback_time(&rekordbox_settings_path(&self.env))
    }

    fn played_time(&self, settings: &Settings) -> PlayedTime {
        if let Some(seconds) = settings.played_time_override {
            return PlayedTime {
                seconds,
                source: PlayedTimeSource::Manual,
            };
        }
        if let Some(seconds) = self.file_played_time() {
            return PlayedTime {
                seconds,
                source: PlayedTimeSource::SettingsFile,
            };
        }
        PlayedTime {
            seconds: 0,
            source: PlayedTimeSource::Fallback,
        }
    }

    // ---- 一覧の出どころ ----

    fn view(&self) -> Origin {
        let origin = lock(&self.state).view.clone();
        self.resolve_origin(origin)
    }

    fn resolve_origin(&self, origin: Origin) -> Origin {
        // 1 回の読み取りに使う版をここで決める。設定と履歴で別のフォルダを参照しない。
        if matches!(origin, Origin::Traktor(_)) {
            let preferred = self.settings().traktor_version;
            let current = self
                .traktor
                .as_ref()
                .and_then(|t| t.selected(preferred.as_deref()));
            return Origin::Traktor(current.unwrap_or_default());
        }
        origin
    }

    /// 取り込んだデータを閉じたときに戻る履歴。ファイルを見るので、ロックの外で呼ぶ
    fn home(&self) -> HistorySource {
        home(&self.settings(), &self.choices())
    }

    fn choices(&self) -> Vec<HistorySource> {
        available(
            &self.source(),
            self.serato.as_ref(),
            self.virtualdj.as_ref(),
            self.traktor.as_ref(),
        )
    }

    /// 指定した履歴に切り替え、次の起動のために覚える。null なら、取り込んだデータを閉じて
    /// 元の履歴に戻る。一覧に出している曲は、読み直すまで変えない
    pub fn open_history(&self, source: &Value) -> Value {
        if source.is_null() {
            let origin = origin_of(self.home());
            lock(&self.state).view = origin;
            return json!({"ok": true});
        }
        let Some(source) = source.as_str().and_then(HistorySource::parse) else {
            return fail("bad_request");
        };
        if source == HistorySource::Serato && !self.serato.as_ref().is_some_and(db_exists) {
            return fail("serato_missing");
        }
        if source == HistorySource::Traktor && !self.choices().contains(&source) {
            return fail("history_missing");
        }
        if source == HistorySource::VirtualDj
            && !self.virtualdj.as_ref().is_some_and(VirtualDj::available)
        {
            return fail("history_missing");
        }
        self.update_settings(|state| {
            state.view = origin_of(source);
            if state.settings.history_source == Some(source) {
                return None;
            }
            state.settings.history_source = Some(source);
            Some(())
        });
        json!({"ok": true})
    }

    /// Serato の DB を読む。画面が鍵や rekordbox の案内を出さないよう、理由を分ける
    fn read_serato<T>(
        &self,
        reader: impl Fn(&rusqlite::Connection) -> Result<T, HistoryError>,
    ) -> Result<T, &'static str> {
        let source = self.serato.as_ref().ok_or("serato_missing")?;
        source.read(reader).map_err(|err| match err.reason {
            "db_missing" => "serato_missing",
            // 暗号化されていないので、鍵の違いではなく、DB が壊れているか別のもの
            "key_error" => "io_error",
            reason => reason,
        })
    }

    /// 開始時刻を求める再生時間設定。読み込んだデータは、書き出したときの値を使う
    fn played_for(&self, origin: &Origin, settings: &Settings) -> PlayedTime {
        match origin {
            Origin::Db => self.played_time(settings),
            Origin::Serato => serato::PLAYED_TIME,
            Origin::VirtualDj => self
                .virtualdj
                .as_ref()
                .expect("選択済み")
                .played(settings.virtualdj_delay),
            Origin::Traktor(v) => self
                .traktor
                .as_ref()
                .expect("選択済み")
                .played(v, settings.traktor_delay),
            Origin::Bundle(bundle) => bundle.played,
        }
    }

    fn artwork_for(&self, origin: &Origin) -> ArtworkLoader {
        match origin {
            Origin::Db => self.artwork_loader(),
            // 音楽ファイルに埋め込まれたアートワークは読まない
            Origin::Serato | Origin::VirtualDj | Origin::Traktor(_) => ArtworkLoader::new(None),
            Origin::Bundle(bundle) => bundle.artwork_loader(),
        }
    }

    /// 手動の F5 は更新時刻とサイズが同じファイルも確認する。
    fn refresh_file_delay(&self, origin: &Origin) {
        match origin {
            Origin::Traktor(v) => {
                self.traktor.as_ref().expect("選択済み").seconds(v, true);
            }
            Origin::VirtualDj => {
                self.virtualdj.as_ref().expect("選択済み").seconds(true);
            }
            _ => {}
        }
    }

    fn file_rows(
        &self,
        origin: &Origin,
        force: bool,
    ) -> Result<Arc<crate::file_history::Rows>, &'static str> {
        match origin {
            Origin::VirtualDj => self
                .virtualdj
                .as_ref()
                .ok_or("history_missing")?
                .read(force),
            Origin::Traktor(v) => self
                .traktor
                .as_ref()
                .ok_or("history_missing")?
                .read(v, force),
            _ => Err("bad_request"),
        }
    }

    fn file_sessions(origin: &Origin, tracks: &[PlayedTrack]) -> Vec<Session> {
        let mut sessions = imported::sessions_of(tracks, &HashMap::new());
        let name = match origin {
            Origin::VirtualDj => "VirtualDJ",
            Origin::Traktor(_) => "Traktor",
            _ => unreachable!(),
        };
        for session in &mut sessions {
            session.name = Some(name.to_owned());
        }
        sessions
    }

    fn read_tracks(
        &self,
        origin: &Origin,
        wanted: &TrackQuery,
    ) -> Result<Vec<PlayedTrack>, &'static str> {
        match origin {
            Origin::Db => self
                .source()
                .read(|db| wanted.read(db))
                .map_err(|err| err.reason),
            Origin::Serato => {
                let zone = self.settings().display_time_zone;
                self.read_serato(|db| wanted.read_serato(db, &zone))
            }
            Origin::VirtualDj | Origin::Traktor(_) => {
                Ok(wanted.pick(&self.file_rows(origin, false)?.tracks))
            }
            Origin::Bundle(bundle) => Ok(wanted.pick(&bundle.tracks)),
        }
    }

    /// 曲と、履歴の一覧。DB からは 1 回の読み取りで読む
    fn read_tracks_and_sessions(
        &self,
        origin: &Origin,
        wanted: &TrackQuery,
    ) -> Result<(Vec<PlayedTrack>, Vec<Session>), &'static str> {
        match origin {
            Origin::Db => self
                .source()
                .read(|db| Ok((wanted.read(db)?, list_sessions(db)?)))
                .map_err(|err| err.reason),
            Origin::Serato => {
                let zone = self.settings().display_time_zone;
                self.read_serato(|db| {
                    Ok((wanted.read_serato(db, &zone)?, serato::list_sessions(db)?))
                })
            }
            Origin::VirtualDj | Origin::Traktor(_) => {
                let rows = self.file_rows(origin, false)?;
                Ok((
                    wanted.pick(&rows.tracks),
                    Self::file_sessions(origin, &rows.tracks),
                ))
            }
            Origin::Bundle(bundle) => Ok((wanted.pick(&bundle.tracks), bundle.sessions.clone())),
        }
    }

    /// wanted の曲と、全期間の再生の時刻。
    fn read_tracks_and_plays(
        &self,
        origin: &Origin,
        wanted: &TrackQuery,
        force: bool,
    ) -> Result<HistoryPlays, &'static str> {
        let mut skipped = 0;
        let (tracks, plays) = match origin {
            Origin::Db => self
                .source()
                .read(|db| Ok((wanted.read(db)?, list_plays(db)?)))
                .map_err(|err| err.reason),
            Origin::Serato => {
                let zone = self.settings().display_time_zone;
                self.read_serato(|db| Ok((wanted.read_serato(db, &zone)?, serato::list_plays(db)?)))
            }
            Origin::VirtualDj | Origin::Traktor(_) => {
                let rows = self.file_rows(origin, force)?;
                skipped = rows.skipped;
                Ok((
                    wanted.pick(&rows.tracks),
                    rows.tracks.iter().map(Play::from).collect(),
                ))
            }
            Origin::Bundle(bundle) => Ok((
                wanted.pick(&bundle.tracks),
                bundle.tracks.iter().map(Play::from).collect(),
            )),
        }?;
        Ok(HistoryPlays {
            tracks,
            plays,
            skipped,
        })
    }

    // ---- 画面から呼ばれる処理（メイン） ----

    pub fn get_status(&self) -> Value {
        let settings = self.settings();
        let view = self.view();
        // 表示中のファイル履歴は一覧と同じ補正値を出す。状態のポーリングで大きな設定 XML を読み直さない。
        let (update, listed) = {
            let state = lock(&self.state);
            let listed = state
                .tracks_played
                .filter(|_| state.tracks_origin.same_as(&view));
            (state.update.clone(), listed)
        };
        let played = listed.unwrap_or_else(|| self.played_for(&view, &settings));
        let choices = self.choices();
        sanitize(json!({
            "version": TOOL_VERSION,
            "build": build_info_json(BUILD_INFO),
            "theme": settings.theme.as_str(),
            // 左の一覧の下の「Rewind」の行の名前と色
            "rewind": Self::rewind_status(&settings),
            "source": self.source().status(),
            "key": {
                "stored": self.key_store.exists(),
                "encryptionAvailable": self.key_store.is_encryption_available(),
            },
            "playedTime": played_time_json(played),
            "timeZone": settings.display_time_zone,
            "settingsNotice": match &self.settings_issue {
                Some(SettingsIssue::Recovered { backup }) => {
                    json!({"kind": "recovered", "backup": backup})
                }
                Some(SettingsIssue::Unreadable) => json!({"kind": "unreadable"}),
                None => Value::Null,
            },
            "update": update.map_or(Value::Null, |update| {
                json!({"version": update.version, "ready": update.ready})
            }),
            // 読み込んだデータを出しているときだけ。フォルダのパスは出さない（名前だけ）
            "bundle": match &view {
                Origin::Db | Origin::Serato | Origin::VirtualDj | Origin::Traktor(_) => Value::Null,
                Origin::Bundle(bundle) => imported::status_json(bundle),
            },
            // 出している履歴。読み込んだデータを出しているときは、閉じたら戻る履歴
            "histories": choices.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
            "history": view.source().unwrap_or_else(|| home(&settings, &choices)).as_str(),
            // Serato の DB がこの PC にあるときだけ（画面は選ぶ欄に出す）
            "serato": self.serato.as_ref().filter(|source| db_exists(source)).map(|source| {
                json!({"lastReadAt": source.status()["lastReadAt"]})
            }),
            // データ一式を取り込んでいる間だけ（画面は進み具合を出す）
            "importing": lock(&self.import_progress).map_or(Value::Null, |(done, total)| {
                json!({"done": done, "total": total})
            }),
        }))
    }

    /// ダウンロード済みの新しい版を入れて起動し直す。成功したらアプリが終わる。
    pub fn apply_update(&self) -> Value {
        let ready = lock(&self.state)
            .update
            .as_ref()
            .is_some_and(|update| update.ready);
        if !ready {
            return fail("update_not_ready");
        }
        if !self.may_discard(WindowKind::Main, Discard::Update) {
            return fail("cancelled");
        }
        if !self.host.apply_update() {
            return fail("update_failed");
        }
        json!({"ok": true})
    }

    pub fn list_sessions(&self) -> Value {
        sanitize(self.list_sessions_impl(false))
    }

    /// 画面からの list_sessions。`{retryKey: true}`（F5 などの手での読み直し）なら、
    /// 鍵の取得が待ち（失敗のあと 10 分）の間でも、すぐ取り直す。
    pub fn list_sessions_from_screen(&self, options: &Value) -> Value {
        if options.get("retryKey").and_then(Value::as_bool) == Some(true) {
            self.source().retry_key_now();
            return sanitize(self.list_sessions_impl(true));
        }
        self.list_sessions()
    }

    fn list_sessions_impl(&self, force: bool) -> Value {
        let mut skipped = 0;
        let mut file_tracks = None;
        let view = self.view();
        let sessions = match &view {
            Origin::Db => match self.source().read(list_sessions) {
                Ok(sessions) => sessions,
                Err(SourceError { reason }) => return fail(reason),
            },
            Origin::Serato => match self.read_serato(serato::list_sessions) {
                Ok(sessions) => sessions,
                Err(reason) => return fail(reason),
            },
            Origin::VirtualDj | Origin::Traktor(_) => {
                if force {
                    self.refresh_file_delay(&view);
                }
                let rows = match self.file_rows(&view, force) {
                    Ok(rows) => rows,
                    Err(reason) => return fail(reason),
                };
                skipped = rows.skipped;
                let sessions = Self::file_sessions(&view, &rows.tracks);
                file_tracks = Some(rows);
                sessions
            }
            Origin::Bundle(bundle) => bundle.sessions.clone(),
        };
        let settings = self.settings();
        let played = self.played_for(&view, &settings);
        let rows: Vec<Value> = sessions
            .iter()
            .map(|session| session_json(session, played, &settings.display_time_zone))
            .collect();
        let mut result = json!({"ok": true, "sessions": rows});
        // 月をまたぐ演奏では、セットの開始月と曲ごとの開始月が異なる。
        let tracks = match &view {
            Origin::Bundle(bundle) => Some(bundle.tracks.as_slice()),
            _ => file_tracks.as_ref().map(|rows| rows.tracks.as_slice()),
        };
        if let Some(tracks) = tracks {
            let mut months = std::collections::BTreeMap::new();
            let zone = crate::timing::resolve_zone(&settings.display_time_zone);
            for track in tracks {
                let date = crate::timing::start_time(track.created_at_utc, played.seconds)
                    .with_timezone(&zone);
                *months
                    .entry(date.format("%Y-%m").to_string())
                    .or_insert(0usize) += 1;
            }
            result["monthCounts"] = json!(months);
        }
        if skipped > 0 {
            result["skipped"] = json!(skipped);
        }
        result
    }

    pub fn list_tracks(&self, query: &Value) -> Value {
        sanitize(self.list_tracks_impl(query))
    }

    fn list_tracks_impl(&self, query: &Value) -> Value {
        let Some(query) = query.as_object() else {
            return fail("bad_request");
        };
        let settings = self.settings();
        let zone = settings.display_time_zone.as_str();
        let view = self.view();
        let played = self.played_for(&view, &settings);
        let wanted = match self.track_query(query, &settings, played) {
            Ok(wanted) => wanted,
            Err(reason) => return fail(reason),
        };
        let tracks = match self.read_tracks(&view, &wanted) {
            Ok(tracks) => tracks,
            Err(reason) => return fail(reason),
        };
        {
            let mut state = lock(&self.state);
            state.tracks = tracks
                .iter()
                .map(|track| (track.song_history_id.clone(), track.clone()))
                .collect();
            state.tracks_played =
                matches!(view, Origin::VirtualDj | Origin::Traktor(_)).then_some(played);
            state.tracks_origin = view;
        }
        let mut rows = Vec::with_capacity(tracks.len());
        let mut previous: Option<&PlayedTrack> = None;
        for track in &tracks {
            rows.push(track_json(
                track,
                previous,
                played,
                zone,
                &settings.key_notation,
            ));
            previous = Some(track);
        }
        json!({"ok": true, "tracks": rows, "playedTime": played_time_json(played)})
    }

    /// list_tracks の query（kind が session、range、month）を、読む範囲にする。
    /// played は月の境目を開始時刻で決めるための再生時間設定。
    fn track_query(
        &self,
        query: &Map<String, Value>,
        settings: &Settings,
        played: PlayedTime,
    ) -> Result<TrackQuery, &'static str> {
        let zone = settings.display_time_zone.as_str();
        match query.get("kind").and_then(Value::as_str) {
            Some("session") => {
                let (valid, history_id) =
                    parse_session_key(query.get("key").unwrap_or(&Value::Null));
                if !valid {
                    return Err("bad_request");
                }
                Ok(TrackQuery::Session(history_id))
            }
            Some("range") => {
                let start = parse_local_input(query.get("from").unwrap_or(&Value::Null), zone);
                let end = parse_local_input(query.get("to").unwrap_or(&Value::Null), zone);
                let (Some(start), Some(end)) = (start, end) else {
                    return Err("bad_range");
                };
                if start >= end {
                    return Err("bad_range");
                }
                Ok(TrackQuery::Range(start, end))
            }
            Some("month") => {
                // 開始時刻（記録時刻 − 再生時間設定）がその月に入る曲。セッションの日付と同じ基準
                let (start, end) = parse_month(query.get("month").unwrap_or(&Value::Null), zone)
                    .ok_or("bad_range")?;
                let shift = chrono::TimeDelta::seconds(played.seconds);
                Ok(TrackQuery::Range(start + shift, end + shift))
            }
            _ => Err("bad_request"),
        }
    }

    pub fn copy_export(&self, format_id: &Value, ids: &Value, options: &Value) -> Value {
        let (result, count) = match self.build_export(format_id, ids, options) {
            Ok(built) => built,
            Err(reason) => return fail(reason),
        };
        if self.host.copy_text(&result.text).is_err() {
            logs::failure("copy", Some("OSError"));
            return fail("clipboard");
        }
        json!({"ok": true, "warnings": json_strings(&result.warnings), "count": count})
    }

    pub fn save_export(&self, format_id: &Value, ids: &Value, options: &Value) -> Value {
        let (result, count) = match self.build_export(format_id, ids, options) {
            Ok(built) => built,
            Err(reason) => return fail(reason),
        };
        // build_export が形式を確かめている
        let Some(spec) = format_id.as_str().and_then(format_spec) else {
            return fail("bad_format");
        };
        // 改行は出力側で決めたものをそのまま書く
        let path = match self.save_to_chosen_path(
            WindowKind::Main,
            &result.file_name,
            spec.extension,
            result.encode(),
            "save",
        ) {
            Ok(path) => path,
            Err(reason) => return fail(reason),
        };
        sanitize(json!({
            "ok": true,
            "path": path,
            "warnings": json_strings(&result.warnings),
            "count": count,
        }))
    }

    pub fn submit_key(&self, key: &Value) -> Value {
        // 書き出しの形式の不正（bad_format）とは別の理由にする（画面の文言を分けるため）
        let Some(key) = key.as_str().filter(|key| is_key_format(py_strip(key))) else {
            return fail("bad_key_format");
        };
        self.source().submit_key(key);
        json!({"ok": true})
    }

    /// ユーザーのテンプレートのフォルダを開く。なければ作る。
    pub fn open_templates_folder(&self) -> Value {
        let folder = self.user_templates_dir();
        let opened = fs::create_dir_all(&folder)
            .and_then(|()| self.host.open_folder(&folder.to_string_lossy()));
        if opened.is_err() {
            logs::failure("templates.open", Some("OSError"));
            return fail("open_failed");
        }
        json!({"ok": true})
    }

    pub fn get_settings(&self) -> Value {
        sanitize(Value::Object(self.settings_map()))
    }

    fn settings_map(&self) -> Map<String, Value> {
        let settings = self.settings();
        let mut map = Map::new();
        let view = self.view();
        if let (Origin::Traktor(v), Some(traktor)) = (&view, &self.traktor) {
            map.insert("traktorSeconds".into(), json!(traktor.seconds(v, false)));
            map.insert("traktorVersions".into(), json!(traktor.versions()));
            map.insert("currentTraktor".into(), json!(v));
        }
        if matches!(view, Origin::VirtualDj) {
            map.insert(
                "virtualdjSeconds".into(),
                json!(self.virtualdj.as_ref().and_then(|v| v.seconds(false))),
            );
        }
        map.insert("settings".to_string(), settings.to_json());
        map.insert(
            "filePlayedTime".to_string(),
            self.file_played_time().map_or(Value::Null, Value::from),
        );
        let scan = self.scan_templates();
        map.insert("templates".to_string(), json_strings(&sorted_names(&scan)));
        map.insert(
            "rejectedTemplates".to_string(),
            rejected_json(&scan.rejected),
        );
        map.insert(
            "dbPath".to_string(),
            self.source().db_path().map_or(Value::Null, Value::from),
        );
        map
    }

    pub fn set_settings(&self, patch: &Value) -> Value {
        if !patch.is_object() {
            return fail("bad_request");
        }
        let source_changed;
        let theme_changed;
        let updated;
        {
            // 書く順番を守る。複製、変更、保存の間に別の保存が入らないよう、最後まで持つ
            let _write = lock(&self.settings_write);
            {
                let state = lock(&self.state);
                updated = normalize(patch, &state.settings);
                source_changed = updated.db_path_override != state.settings.db_path_override
                    || updated.key_sources != state.settings.key_sources;
                theme_changed = updated.theme != state.settings.theme;
            }
            // state のロックの外で書く。失敗したらメモリは変えない
            if save_settings(&self.settings_path, &updated).is_err() {
                logs::failure("settings.save", Some("OSError"));
                return fail("write_failed");
            }
            lock(&self.state).settings = updated.clone();
            self.settings_writable.store(true, Ordering::Relaxed);
        }
        if source_changed {
            let source = create_source(
                &updated,
                self.dev_db_path.as_deref(),
                self.dev_plain,
                &self.env,
                &self.key_store,
            );
            *lock(&self.source) = source;
        }
        if theme_changed {
            // 続けて保存されたときに古い方で終わらないよう、今の値を渡す
            self.host.set_theme(self.theme());
        }
        let mut map = Map::new();
        map.insert("ok".to_string(), Value::Bool(true));
        map.extend(self.settings_map());
        sanitize(Value::Object(map))
    }

    // ---- 出力 ----

    /// 選んだ曲（一覧の順）、基準の曲の位置、タイトル。
    fn select(&self, ids: &Value, options: &Value) -> Result<Selected, &'static str> {
        let list = ids
            .as_array()
            .filter(|list| !list.is_empty())
            .ok_or("no_selection")?;
        let mut wanted: Vec<&str> = Vec::with_capacity(list.len());
        for item in list {
            wanted.push(item.as_str().ok_or("no_selection")?);
        }
        // ロックの中では値を取り出すだけにする
        let (mut tracks, mut listed, origin, played) = {
            let state = lock(&self.state);
            if wanted.iter().any(|id| !state.tracks.contains_key(*id)) {
                return Err("stale");
            }
            let unique: HashSet<&str> = wanted.iter().copied().collect();
            let tracks: Vec<PlayedTrack> = unique
                .into_iter()
                .filter_map(|id| state.tracks.get(id).cloned())
                .collect();
            let listed: Vec<(DateTime<Utc>, i64)> = state
                .tracks
                .values()
                .map(|track| (track.created_at_utc, track.rowid))
                .collect();
            (
                tracks,
                listed,
                state.tracks_origin.clone(),
                state.tracks_played,
            )
        };
        tracks.sort_by_key(|track| (track.created_at_utc, track.rowid));
        // 一覧の並び（history.rs と同じ (created_at_utc, rowid)）で、各曲の次の曲を求める
        listed.sort_unstable();
        let next_created_at = tracks
            .iter()
            .map(|track| {
                let key = (track.created_at_utc, track.rowid);
                let after = listed.partition_point(|item| *item <= key);
                listed.get(after).map(|(created_at, _)| *created_at)
            })
            .collect();
        let mut dj_name: Option<String> = None;
        let mut base_index = 0;
        let mut title: Option<String> = None;
        if let Some(options) = options.as_object() {
            if let Some(base_id) = options.get("baseId").and_then(Value::as_str) {
                for (index, track) in tracks.iter().enumerate() {
                    if track.song_history_id == base_id {
                        base_index = index;
                    }
                }
            }
            if let Some(raw_title) = options.get("title").and_then(Value::as_str) {
                let trimmed = py_strip(raw_title);
                if !trimmed.is_empty() {
                    title = Some(trimmed.to_string());
                }
            }
            if let Some(raw_dj_name) = options.get("djName").and_then(Value::as_str) {
                // 設定の DJ 名と同じ整え方。空でも残す（JSON では null になる）
                dj_name = Some(clean_dj_name(raw_dj_name));
            }
        }
        if dj_name.is_none() {
            // 読み込んだデータの曲は、書き出したときの DJ 名を使う（この PC の設定は空のことが多いため）
            if let Origin::Bundle(bundle) = &origin {
                dj_name = bundle.dj_name.clone();
            }
        }
        Ok(Selected {
            tracks,
            base_index,
            title,
            next_created_at,
            dj_name,
            played,
            origin,
        })
    }

    fn build_export(
        &self,
        format_id: &Value,
        ids: &Value,
        options: &Value,
    ) -> Result<(ExportResult, usize), &'static str> {
        let format_id = format_id
            .as_str()
            .filter(|id| format_spec(id).is_some())
            .ok_or("bad_format")?;
        let selected = self.select(ids, options)?;
        let settings = self.settings();
        let mut template_text: Option<String> = None;
        let mut artwork: Option<ArtworkLoader> = None;
        let mut fallback_warning: Option<String> = None;
        if format_id == "html" {
            let templates = self.templates();
            if !templates.contains_key(&settings.html_template) {
                // 設定のテンプレートが無いときは default を使い、そのことを知らせる
                fallback_warning = Some(template_fallback_warning(
                    &settings.html_template,
                    "書き出しました",
                ));
            }
            template_text = Some(
                self.read_template_from(&templates, &settings.html_template)
                    .ok_or("template_missing")?,
            );
            artwork = Some(self.artwork_for(&selected.origin));
        }
        let played = selected
            .played
            .unwrap_or_else(|| self.played_for(&selected.origin, &settings));
        let mut request = base_request(
            &settings,
            played,
            &selected.tracks,
            selected.base_index,
            selected.title.as_deref(),
        );
        if let Some(dj_name) = selected.dj_name.as_deref() {
            request.dj_name = dj_name;
        }
        request.next_created_at = Some(&selected.next_created_at);
        let loader = |path: Option<&str>| artwork.as_ref().and_then(|a| a.data_uri(path));
        if artwork.is_some() {
            request.artwork = Some(&loader);
        }
        match render(format_id, &request, template_text.as_deref()) {
            Ok(mut result) => {
                result.warnings.extend(fallback_warning);
                Ok((result, selected.tracks.len()))
            }
            Err(_) => {
                logs::failure(&format!("export.{format_id}"), Some("ValueError"));
                Err("export_failed")
            }
        }
    }

    fn artwork_loader(&self) -> ArtworkLoader {
        let share = self
            .source()
            .db_path()
            .filter(|path| !path.is_empty())
            .map(share_dir_of);
        ArtworkLoader::new(share)
    }

    /// 設定をメモリで変えて、その写しを settings.json へ書く。保存の成否を返す。
    ///
    /// 書き込みのロック、state のロックの順に取り、state のロックの中で変更と写しの取得だけを行う。
    /// 書くのは state のロックを離してから。書き込みのロックを持っている間に写しを取るので、
    /// 古い写しが新しい写しを上書きしない。`change` が None を返したら、書かずに None を返す。
    /// 保存に失敗しても、メモリの変更は残す。
    fn update_settings<R>(
        &self,
        change: impl FnOnce(&mut State) -> Option<R>,
    ) -> Option<(R, bool)> {
        let _write = lock(&self.settings_write);
        let (result, copy) = {
            let mut state = lock(&self.state);
            let result = change(&mut state)?;
            (result, state.settings.clone())
        };
        let saved = persist_settings(&self.settings_path, &copy, &self.settings_writable);
        Some((result, saved))
    }

    /// 保存先を尋ねて書く。拡張子がなければ足す。
    ///
    /// 取り消しは `Err("cancelled")`、書けなかったら（ログ `log_name` を残して）`Err("write_failed")`。
    /// 書けたら保存先を返し、次の保存先の初期のフォルダに覚える。
    fn save_to_chosen_path(
        &self,
        window: WindowKind,
        file_name: &str,
        extension: &str,
        data: impl AsRef<[u8]>,
        log_name: &str,
    ) -> Result<String, &'static str> {
        let path = self
            .ask_save_path(window, file_name, extension)
            .ok_or("cancelled")?;
        if write_output(&path, data).is_err() {
            logs::failure(log_name, Some("OSError"));
            return Err("write_failed");
        }
        lock(&self.state).last_save_dir = nt_dirname(&path);
        Ok(path)
    }

    /// 保存先を尋ねる。拡張子がなければ足す。
    fn ask_save_path(
        &self,
        window: WindowKind,
        file_name: &str,
        extension: &str,
    ) -> Option<String> {
        let closed = match window {
            WindowKind::Main => false,
            WindowKind::Preview => !self.host.preview_is_open(),
            WindowKind::Ranking => !self.host.ranking_is_open(),
            WindowKind::Templates => !self.host.templates_is_open(),
        };
        if closed {
            return None;
        }
        let ext = extension.trim_start_matches('.');
        let label = FILE_TYPE_LABELS
            .iter()
            .find(|(key, _)| *key == ext)
            .map_or_else(|| ext.to_uppercase(), |(_, label)| (*label).to_string());
        let directory = lock(&self.state).last_save_dir.clone();
        let chosen = self
            .host
            .ask_save_path(window, &directory, file_name, &label, ext)?;
        if chosen.is_empty() {
            return None;
        }
        if has_extension(&chosen) {
            Some(chosen)
        } else {
            Some(format!("{chosen}.{ext}"))
        }
    }
}
