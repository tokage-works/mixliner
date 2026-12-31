//! 起動とウィンドウの組み立て。
//!
//! 画面から呼ばれる処理は crate::app にあり、ここはウィンドウや OS に関わる操作（Host）だけを持つ。

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::window::Color;
use tauri::{
    AppHandle, Manager, RunEvent, State, Theme, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::DialogExt;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Settings3, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
};
use webview2_com::ProcessFailedEventHandler;
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::app::{AppOptions, Application, Discard, Host, ShareLink, WindowKind};
use crate::capture::{self, CaptureError, Clip, Scale};
use crate::runtime::{self, WINDOW_TITLE};
use crate::settings::ThemeChoice;
use crate::update::{apply_pending_on_startup, Updater};
use crate::window_state::{self, Rect, Screens, WindowStates, WINDOW_FILE};
use crate::{clipboard, freeze, json_file, logs, migrate, shell};

/// ページに明るさを渡す名前（ui/theme.js が読む）
const THEME: &str = "__MIXLINER_THEME__";
const STARTUP_ERROR: &str = "起動できませんでした。詳しくはログを確認してください。";
const MAIN_LABEL: &str = "main";
const PREVIEW_LABEL: &str = "preview";
const PREVIEW_TITLE: &str = "セトリ編集・画像化";
const RANKING_LABEL: &str = "ranking";
const RANKING_TITLE: &str = "Rewind";
const TEMPLATES_LABEL: &str = "templates";
const TEMPLATES_TITLE: &str = "テンプレートの管理";
/// メインの既定の大きさ（中身、論理ピクセル）。幅は曲の表の全部の列が横スクロールなしで入る大きさ。
/// 作業領域に入らない画面（1080p を 150% で使うノート PC など）では、初めて開くときに縮める（restore_window）
const MAIN_SIZE: (f64, f64) = (1180.0, 700.0);
const MAIN_MIN_SIZE: (f64, f64) = (820.0, 520.0);
const CHILD_MIN_SIZE: (f64, f64) = (640.0, 480.0);
/// wry の既定の指定に、次の 2 つを足す。
/// - 端でのゴムのような伸び（ElasticOverscroll）の無効。
/// - ページの中身を GPU ではなく CPU で描く（--disable-gpu-rasterization）。GPU では、初めて出す模様や影のたびに
///   画面全体が 0.1〜0.3 秒止まり、起動のたびに繰り返す（2026-12-28 にテンプレートの切り替えで測った）。
///   シェーダーのコンパイルと、その結果を残さない InPrivate のためと考えられる。重ね合わせは GPU のまま
const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,ElasticOverscroll \
     --disable-gpu-rasterization";
/// 画面が出るまで待つ時間。過ぎたら WebView2 の案内を出して終わる。
/// インストール直後の初回起動は、ウイルス対策の走査と WebView2 の初期化が重なって遅いことがあるので長めにする
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// 描画プロセスが落ちて読み直した後、この時間のうちにまた落ちたら、繰り返さないよう読み直さない
const RELOAD_INTERVAL: Duration = Duration::from_secs(10);
/// 撮影の前後に見た目を止める、戻すのを待つ時間
const FREEZE_TIMEOUT: Duration = Duration::from_secs(5);

/// ウィンドウや OS に関わる操作。
struct TauriHost {
    handle: OnceLock<AppHandle>,
    storage: PathBuf,
    main_loaded: AtomicBool,
    preview_loaded: AtomicBool,
    ranking_loaded: AtomicBool,
    templates_loaded: AtomicBool,
    updater: Updater,
    /// ウィンドウの位置と大きさ
    windows: WindowStates,
    /// 直した内容を消してよいか尋ねている間 true（重ねて尋ねない）
    asking: AtomicBool,
    /// 子ウィンドウを「あるか調べて、無ければ作る」間のロック。ダブルクリックで同じウィンドウを 2 つ作らないため。
    /// 作る間は UI スレッドを待つので、UI スレッドからは取らない
    opening: Mutex<()>,
    /// テンプレートの管理を、最後にセトリ編集・画像化から開いたか（閉じたらそこへ戻す）
    templates_from_preview: AtomicBool,
    /// 設定のテーマ。ウィンドウを作るときの地の色に使う
    theme: Mutex<ThemeChoice>,
}

impl TauriHost {
    fn new(storage: PathBuf, updater: Updater, windows: WindowStates) -> Self {
        Self {
            handle: OnceLock::new(),
            storage,
            main_loaded: AtomicBool::new(false),
            preview_loaded: AtomicBool::new(false),
            ranking_loaded: AtomicBool::new(false),
            templates_loaded: AtomicBool::new(false),
            updater,
            windows,
            asking: AtomicBool::new(false),
            opening: Mutex::new(()),
            templates_from_preview: AtomicBool::new(false),
            theme: Mutex::new(ThemeChoice::default()),
        }
    }

    fn window(&self, kind: WindowKind) -> Option<WebviewWindow> {
        let label = match kind {
            WindowKind::Main => MAIN_LABEL,
            WindowKind::Preview => PREVIEW_LABEL,
            WindowKind::Ranking => RANKING_LABEL,
            WindowKind::Templates => TEMPLATES_LABEL,
        };
        self.handle.get()?.get_webview_window(label)
    }

    fn loaded(&self, label: &str) -> &AtomicBool {
        match label {
            MAIN_LABEL => &self.main_loaded,
            RANKING_LABEL => &self.ranking_loaded,
            TEMPLATES_LABEL => &self.templates_loaded,
            _ => &self.preview_loaded,
        }
    }

    /// 作ったばかりの（隠れている）ウィンドウを、前に閉じた位置と大きさにする。
    /// 隠したまま最大化するとその場で見えてしまうので、最大化は見せるときに行う（base_builder の on_page_load）。
    /// 覚えた位置が無ければ（初めて開く）、作業領域に収まる大きさにして、真ん中（子ウィンドウはメインの真ん中）に置く。
    fn restore_window(&self, window: &WebviewWindow, min_size: (f64, f64)) {
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        if let Some(placement) = self.windows.get(window.label()) {
            window_state::apply(hwnd, &placement, &screens(window));
            return;
        }
        if let Some(rect) = self.first_rect(window, min_size) {
            window_state::move_to(hwnd, rect);
        }
    }

    /// 初めて開くウィンドウの位置と大きさ（枠を含む物理ピクセル）。
    fn first_rect(&self, window: &WebviewWindow, min_size: (f64, f64)) -> Option<Rect> {
        let to_i32 = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // 子ウィンドウはメインのいるモニター、メインは今いる（既定の位置の）モニター
        let main = self
            .handle
            .get()?
            .get_webview_window(MAIN_LABEL)
            .filter(|main| main.label() != window.label());
        let (anchor_window, anchor) = match &main {
            Some(main) => {
                let position = main.outer_position().ok()?;
                let size = main.outer_size().ok()?;
                let rect = Rect {
                    x: position.x,
                    y: position.y,
                    width: to_i32(size.width),
                    height: to_i32(size.height),
                };
                (main, Some(rect))
            }
            None => (window, None),
        };
        let monitor = anchor_window
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| anchor_window.primary_monitor().ok().flatten())?;
        let work = work_area(&monitor);
        // 大きさは今の（作った所の）拡大率で測れるので、置くモニターの拡大率に直す
        let outer = window.outer_size().ok()?;
        let inner = window.inner_size().ok()?;
        let ratio = monitor.scale_factor() / window.scale_factor().ok()?;
        let scaled = |value: u32| (f64::from(value) * ratio).round() as i32;
        let frame = (
            scaled(outer.width.saturating_sub(inner.width)),
            scaled(outer.height.saturating_sub(inner.height)),
        );
        let min_size = (
            (min_size.0 * monitor.scale_factor()).round() as i32 + frame.0,
            (min_size.1 * monitor.scale_factor()).round() as i32 + frame.1,
        );
        Some(window_state::initial(
            (scaled(outer.width), scaled(outer.height)),
            min_size,
            anchor.unwrap_or(work),
            work,
        ))
    }

    /// メインの子ウィンドウを開く。開いていれば前に出す。
    /// serial があれば、開いていても番号を変えて読み直す（無ければ、開いているものはそのまま）。
    fn open_child(
        &self,
        label: &str,
        page: &str,
        title: &str,
        size: (f64, f64),
        serial: Option<u64>,
    ) -> bool {
        let Some(handle) = self.handle.get() else {
            return false;
        };
        let _opening = self.opening.lock().unwrap_or_else(PoisonError::into_inner);
        let query = format!("v={}", serial.unwrap_or(0));
        if let Some(existing) = handle.get_webview_window(label) {
            if serial.is_some() {
                // 同じ URL を読み直させても WebView2 は再読み込みしないので、番号を変えて移動する
                let Ok(mut url) = existing.url() else {
                    return false;
                };
                url.set_path(&format!("/{page}"));
                url.set_query(Some(&query));
                if existing.navigate(url).is_err() {
                    return false;
                }
            }
            let _ = existing.unminimize();
            let _ = existing.set_focus();
            return true;
        }
        let Some(main) = handle.get_webview_window(MAIN_LABEL) else {
            return false;
        };
        let url = WebviewUrl::App(format!("{page}?{query}").into());
        let builder = base_builder(handle, label, url, &self.storage)
            .title(title)
            .inner_size(size.0, size.1)
            .min_inner_size(CHILD_MIN_SIZE.0, CHILD_MIN_SIZE.1);
        // メインより手前に出し、最小化も連動させる。Rewind だけは、日を押すとメインで履歴を開くので、
        // 手前に残ってその履歴を隠さないよう、所有者を付けない
        let builder = if label == RANKING_LABEL {
            builder
        } else {
            match builder.parent(&main) {
                Ok(builder) => builder,
                Err(_) => return false,
            }
        };
        match builder.build() {
            Ok(window) => {
                // 設定は最初の移動より前に入れたものだけが効くので、できるだけ早く入れる（画面の側でも止めている）
                harden(&window);
                self.restore_window(&window, CHILD_MIN_SIZE);
                true
            }
            Err(_) => {
                logs::failure(&format!("{label}.open"), Some("build"));
                false
            }
        }
    }

    /// 今の位置と大きさを覚える。変わっていれば true。まだ見せていないウィンドウは覚えない
    fn record_window(&self, window: &WebviewWindow) -> bool {
        if !self.loaded(window.label()).load(Ordering::SeqCst) {
            return false;
        }
        let Ok(hwnd) = window.hwnd() else {
            return false;
        };
        window_state::capture(hwnd, &screens(window))
            .is_some_and(|placement| self.windows.set(window.label(), placement))
    }

    /// 開いているウィンドウの位置と大きさを保存する。閉じる前に呼ぶ。
    /// 変わっていなくても書く（ほかのウィンドウへ移ったときの保存が、終了までに終わらないことがあるため）
    fn remember_windows(&self) {
        for kind in [
            WindowKind::Main,
            WindowKind::Preview,
            WindowKind::Ranking,
            WindowKind::Templates,
        ] {
            if let Some(window) = self.window(kind) {
                self.record_window(&window);
            }
        }
        self.windows.save();
    }
}

/// モニターの作業領域（タスクバーを除いた範囲）
fn work_area(monitor: &tauri::Monitor) -> Rect {
    let work = monitor.work_area();
    Rect {
        x: work.position.x,
        y: work.position.y,
        width: i32::try_from(work.size.width).unwrap_or(i32::MAX),
        height: i32::try_from(work.size.height).unwrap_or(i32::MAX),
    }
}

/// モニターの作業領域。主モニターを先頭にする
fn screens(window: &WebviewWindow) -> Screens {
    let mut screens = Screens::default();
    if let Ok(Some(primary)) = window.primary_monitor() {
        let work = work_area(&primary);
        screens.work_offset = (work.x - primary.position().x, work.y - primary.position().y);
        screens.work_areas.push(work);
    }
    for monitor in window.available_monitors().unwrap_or_default() {
        let work = work_area(&monitor);
        if !screens.work_areas.contains(&work) {
            screens.work_areas.push(work);
        }
    }
    screens
}

/// ファイルの入っているフォルダをエクスプローラーで開き、そのファイルを選ぶ（開いていれば、そのウィンドウを使う）。
fn shell_reveal(path: &str) -> std::io::Result<()> {
    // SAFETY: COM は、このスレッドで始められたときだけ終える。項目の ID は作れたことを確かめてから渡し、1 回だけ解放する
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let item = ILCreateFromPathW(&HSTRING::from(path));
        let result = if item.is_null() {
            Err(std::io::Error::other("ILCreateFromPathW"))
        } else {
            let shown = SHOpenFolderAndSelectItems(item, None, 0);
            ILFree(Some(item));
            shown.map_err(|_| std::io::Error::other("SHOpenFolderAndSelectItems"))
        };
        if started {
            CoUninitialize();
        }
        result
    }
}

/// ファイルを関連付けで、フォルダをエクスプローラーで、URL を既定のブラウザで開く。
fn shell_open(target: &str) -> std::io::Result<()> {
    // SAFETY: 引数は呼び出しの間だけ生きる HSTRING と null で、親ウィンドウは持たない。戻り値は下で確かめる
    let result = unsafe {
        ShellExecuteW(
            None,
            &HSTRING::from("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // 32 以下は失敗
    if result.0 as usize <= 32 {
        return Err(std::io::Error::other("shell_open"));
    }
    Ok(())
}

/// 閉じるボタンや Alt+F4 が押された。直した内容が残っていれば、閉じるのを止めて尋ね、よければ閉じる。
fn close_requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    let host = Arc::clone(&window.state::<Arc<TauriHost>>());
    // Rewind とテンプレートの管理のウィンドウは、直した内容を持たない。確かめずに位置を覚えて閉じる
    if matches!(window.label(), RANKING_LABEL | TEMPLATES_LABEL)
        || !window.state::<Arc<Application>>().has_unsaved_edits()
    {
        host.remember_windows();
        // 閉じると Windows は所有者（メイン）を前に出す。セトリ編集・画像化から開いたなら、先にそこへ移しておく
        if window.label() == TEMPLATES_LABEL
            && host.templates_from_preview.load(Ordering::SeqCst)
            && host.preview_is_open()
        {
            if let Some(preview) = host.window(WindowKind::Preview) {
                if !preview.is_minimized().unwrap_or(true) {
                    let _ = preview.set_focus();
                }
            }
        }
        return;
    }
    api.prevent_close();
    let window = window.clone();
    // 答えを待つ間も UI スレッドを止めない
    let _ = std::thread::Builder::new()
        .name("confirm-close".to_string())
        .spawn(move || {
            let (kind, discard) = if window.label() == MAIN_LABEL {
                (WindowKind::Main, Discard::Quit)
            } else {
                (WindowKind::Preview, Discard::ClosePreview)
            };
            if host.confirm_discard(kind, discard) {
                host.remember_windows();
                let _ = window.destroy();
            }
        });
}

impl Host for TauriHost {
    fn copy_text(&self, text: &str) -> std::io::Result<()> {
        match runtime::dev_clipboard_dir() {
            Some(dir) => json_file::write_file_atomic(dir.join("clipboard.txt"), text),
            None => clipboard::copy_text(text),
        }
    }

    fn ask_save_path(
        &self,
        window: WindowKind,
        directory: &str,
        file_name: &str,
        type_label: &str,
        extension: &str,
    ) -> Option<String> {
        let handle = self.handle.get()?;
        let mut dialog = handle
            .dialog()
            .file()
            .set_file_name(file_name)
            .add_filter(format!("{type_label} (*.{extension})"), &[extension])
            .add_filter("すべてのファイル (*.*)", &["*"]);
        if !directory.is_empty() {
            dialog = dialog.set_directory(directory);
        }
        if let Some(parent) = self.window(window) {
            dialog = dialog.set_parent(&parent);
        }
        let chosen = dialog.blocking_save_file()?;
        let path = chosen.into_path().ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    fn ask_open_file(
        &self,
        window: WindowKind,
        directory: &str,
        title: &str,
        type_label: &str,
        extensions: &[&str],
    ) -> Option<String> {
        let handle = self.handle.get()?;
        let mut dialog = handle
            .dialog()
            .file()
            .set_title(title)
            .add_filter(type_label, extensions)
            .add_filter("すべてのファイル (*.*)", &["*"]);
        if !directory.is_empty() {
            dialog = dialog.set_directory(directory);
        }
        if let Some(parent) = self.window(window) {
            dialog = dialog.set_parent(&parent);
        }
        let chosen = dialog.blocking_pick_file()?;
        let path = chosen.into_path().ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    fn ask_folder(&self, window: WindowKind, directory: &str, title: &str) -> Option<String> {
        let handle = self.handle.get()?;
        let mut dialog = handle.dialog().file().set_title(title);
        if !directory.is_empty() {
            dialog = dialog.set_directory(directory);
        }
        if let Some(parent) = self.window(window) {
            dialog = dialog.set_parent(&parent);
        }
        let chosen = dialog.blocking_pick_folder()?;
        let path = chosen.into_path().ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    fn open_preview(&self, serial: u64) -> bool {
        self.open_child(
            PREVIEW_LABEL,
            "preview.html",
            PREVIEW_TITLE,
            (1100.0, 700.0),
            Some(serial),
        )
    }

    fn open_ranking(&self, serial: u64) -> bool {
        self.open_child(
            RANKING_LABEL,
            "ranking.html",
            RANKING_TITLE,
            (1100.0, 760.0),
            Some(serial),
        )
    }

    fn preview_is_open(&self) -> bool {
        self.preview_loaded.load(Ordering::SeqCst) && self.window(WindowKind::Preview).is_some()
    }

    fn ranking_is_open(&self) -> bool {
        self.ranking_loaded.load(Ordering::SeqCst) && self.window(WindowKind::Ranking).is_some()
    }

    fn show_session(&self, key: &str, source: Option<&str>) -> bool {
        let Some(main) = self.window(WindowKind::Main) else {
            return false;
        };
        let _ = main.unminimize();
        let _ = main.set_focus();
        main.eval(open_session_script(key, source)).is_ok()
    }

    fn open_templates(&self, from: WindowKind) -> bool {
        self.templates_from_preview
            .store(from == WindowKind::Preview, Ordering::SeqCst);
        self.open_child(
            TEMPLATES_LABEL,
            "templates.html",
            TEMPLATES_TITLE,
            (1180.0, 740.0),
            None,
        )
    }

    fn templates_is_open(&self) -> bool {
        self.templates_loaded.load(Ordering::SeqCst) && self.window(WindowKind::Templates).is_some()
    }

    fn capture(
        &self,
        window: WindowKind,
        clip: Clip,
        scale: Scale,
    ) -> Result<Vec<u8>, CaptureError> {
        let window = self.window(window).ok_or(CaptureError::Failed)?;
        capture::capture_png(&window, clip, scale)
    }

    fn freeze(&self, window: WindowKind, frozen: bool) {
        let Some(window) = self.window(window) else {
            return;
        };
        // 重ねる窓は UI スレッドで作って消す。画面が次に見た目を動かすのは、重ね終えてから
        let (sender, receiver) = std::sync::mpsc::channel();
        let target = window.clone();
        let posted = window.run_on_main_thread(move || {
            match target.hwnd() {
                Ok(owner) if frozen => freeze::show(owner),
                _ => freeze::clear(),
            }
            let _ = sender.send(());
        });
        if posted.is_ok() {
            let _ = receiver.recv_timeout(FREEZE_TIMEOUT);
        }
    }

    fn copy_image(&self, png: &[u8]) -> std::io::Result<()> {
        match runtime::dev_clipboard_dir() {
            Some(dir) => json_file::write_file_atomic(dir.join("clipboard.png"), png),
            None => clipboard::copy_png(png),
        }
    }

    fn open_folder(&self, path: &str) -> std::io::Result<()> {
        shell_open(path)
    }

    fn reveal_file(&self, path: &str) -> std::io::Result<()> {
        match runtime::dev_clipboard_dir() {
            Some(dir) => json_file::write_file_atomic(dir.join("revealed.txt"), path),
            None => shell_reveal(path),
        }
    }

    fn open_url(&self, url: &'static str) -> std::io::Result<()> {
        shell_open(url)
    }

    fn open_composer(&self, link: &ShareLink) -> std::io::Result<()> {
        match runtime::dev_clipboard_dir() {
            Some(dir) => json_file::write_file_atomic(dir.join("share-url.txt"), link.as_str()),
            None => shell_open(link.as_str()),
        }
    }

    fn set_theme(&self, theme: ThemeChoice) {
        *self.theme.lock().unwrap_or_else(PoisonError::into_inner) = theme;
        let Some(handle) = self.handle.get() else {
            return;
        };
        // ここで変わるのはタイトルバー。明るさが変わったウィンドウには ThemeChanged が来るので、
        // ページと地の色はそこで合わせる
        handle.set_theme(match theme {
            ThemeChoice::System => None,
            ThemeChoice::Light => Some(Theme::Light),
            ThemeChoice::Dark => Some(Theme::Dark),
        });
    }

    fn confirm_discard(&self, window: WindowKind, discard: Discard) -> bool {
        if self.asking.swap(true, Ordering::SeqCst) {
            return false;
        }
        let owner = self.window(window).and_then(|w| w.hwnd().ok());
        let title = match window {
            WindowKind::Main => WINDOW_TITLE,
            WindowKind::Preview => PREVIEW_TITLE,
            WindowKind::Ranking => RANKING_TITLE,
            WindowKind::Templates => TEMPLATES_TITLE,
        };
        let confirmed = shell::confirm(owner, title, discard.message());
        self.asking.store(false, Ordering::SeqCst);
        confirmed
    }

    fn quit(&self) {
        if let Some(main) = self.window(WindowKind::Main) {
            let _ = main.close();
        }
    }

    fn find_update(&self) -> Option<String> {
        self.updater.find()
    }

    fn download_update(&self) -> bool {
        self.updater.download()
    }

    fn apply_update(&self) -> bool {
        let Some(handle) = self.handle.get() else {
            return false;
        };
        if !self.updater.apply_after_exit() {
            return false;
        }
        self.remember_windows();
        // 通常の終了（RunEvent::Exit の後始末）を通す。Velopack はこのプロセスの終了を待って入れ替える
        handle.exit(0);
        true
    }
}

/// 同梱の画面と about:blank 以外へは移動させない。
fn navigation_allowed(url: &Url) -> bool {
    if url.scheme() == "about" {
        return matches!(url.path(), "blank" | "srcdoc");
    }
    // Windows の Tauri は同梱の画面を http://tauri.localhost から配信する
    matches!(url.scheme(), "http" | "https")
        && url.host_str() == Some("tauri.localhost")
        && url.port().is_none()
}

/// ページの data-theme の値
fn theme_name(dark: bool) -> &'static str {
    if dark {
        "dark"
    } else {
        "light"
    }
}

/// 開いているページの明るさを変える。読み直しても戻らないよう、sessionStorage にも残す（ui/theme.js が読む）
fn theme_script(dark: bool) -> String {
    let name = theme_name(dark);
    format!(
        "sessionStorage.setItem(\"theme\", \"{name}\"); \
         document.documentElement.dataset.theme = \"{name}\"; \
         window.dispatchEvent(new Event(\"themechange\"));"
    )
}

/// メインの画面に、履歴を開くよう知らせる（ui/app.js が受ける）
fn open_session_script(key: &str, source: Option<&str>) -> String {
    format!(
        "window.dispatchEvent(new CustomEvent(\"opensession\", {{ detail: {} }}));",
        serde_json::json!({"key": key, "source": source})
    )
}

/// メインとセトリ画像のウィンドウに共通の設定。
fn base_builder<'a>(
    handle: &'a AppHandle,
    label: &str,
    url: WebviewUrl,
    storage: &std::path::Path,
) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    // 画面の地の色（ui/styles.css の --bg）をテーマに合わせて選ぶ。
    // 読み込みの前に、テーマと違う色（白や黒）が光らないようにする
    let theme = *handle
        .state::<Arc<TauriHost>>()
        .theme
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let background = shell::window_background(theme);
    let (red, green, blue) = background;
    let name = theme_name(background == shell::BACKGROUND_DARK);
    WebviewWindowBuilder::new(handle, label, url)
        .initialization_script(format!("window.{THEME} = \"{name}\";"))
        // 最初の読み込みが終わってから見せる（白い画面がちらつかないように）
        .visible(false)
        .background_color(Color(red, green, blue, 0xFF))
        // 履歴や Cookie を残さない。保存先は起動時と終了時に消す
        .incognito(true)
        .data_directory(storage.to_path_buf())
        .additional_browser_args(BROWSER_ARGS)
        // Ctrl+ホイールやピンチで拡大すると、セトリ画像の撮影の幅がずれる。ブラウザらしい動きは消す
        .zoom_hotkeys_enabled(false)
        // 付けたままだと、ファイルに「コピー」の印が出るのに落としても何も起きず、入力欄の文字のドラッグも効かない。
        // 落とせるものは画面の側で絞る（common.js の guardBrowserBehavior）
        .disable_drag_drop_handler()
        .on_navigation(navigation_allowed)
        .on_new_window(|_url, _features| NewWindowResponse::Deny)
        .on_download(|_webview, _event| false)
        .on_page_load(|window, payload| {
            if payload.event() != PageLoadEvent::Finished {
                return;
            }
            let host = window.state::<Arc<TauriHost>>();
            if window.label() == PREVIEW_LABEL || window.label() == RANKING_LABEL {
                // 撮影の途中で読み直された（F5 など）ら、止めた見た目を戻す
                let _ = window.run_on_main_thread(freeze::clear);
            }
            // loaded は移動のたびに来る。見せるのは最初の 1 回だけ
            if !host.loaded(window.label()).swap(true, Ordering::SeqCst) {
                let saved = host.windows.get(window.label());
                if saved.is_some_and(|placement| placement.maximized) {
                    let _ = window.maximize();
                }
                let _ = window.show();
                let _ = window.set_focus();
            }
        })
}

/// WebView2 の既定の右クリックメニュー、ブラウザのショートカットキー（F5、Ctrl+P など）、
/// ステータスバーを無効にする。F5 と右クリックは画面の側で受ける。
fn harden(window: &WebviewWindow) {
    // SAFETY: 渡された WebView2 のコントローラーを、このクロージャの中だけで設定の変更に使う（UI スレッドで呼ばれる）
    let _ = window.with_webview(|webview| unsafe {
        let Ok(core) = webview.controller().CoreWebView2() else {
            return;
        };
        let Ok(settings) = core.Settings() else {
            return;
        };
        let _ = settings.SetAreDefaultContextMenusEnabled(false);
        let _ = settings.SetIsStatusBarEnabled(false);
        if let Ok(settings3) = settings.cast::<ICoreWebView2Settings3>() {
            let _ = settings3.SetAreBrowserAcceleratorKeysEnabled(false);
        }
        recover_from_crash(&core);
    });
}

/// 描画プロセスが落ちたら（メモリ不足など）、画面を読み直す。何もしないと WebView2 のエラーのページのまま残り、
/// F5 も右クリックも止めてあるので戻せない。セトリの編集はアプリの側にあるので、読み直せば戻る。
/// GPU などのプロセスは WebView2 が自分で起動し直すので、何もしない。
///
/// # Safety
/// UI スレッドで呼ぶ。
unsafe fn recover_from_crash(core: &ICoreWebView2) {
    let reloaded: Cell<Option<Instant>> = Cell::new(None);
    let handler = ProcessFailedEventHandler::create(Box::new(move |core, args| {
        let (Some(core), Some(args)) = (core, args) else {
            return Ok(());
        };
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        args.ProcessFailedKind(&mut kind)?;
        if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
            logs::failure("webview.process", Some("browser_exited"));
        } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
            logs::failure("webview.process", Some("render_exited"));
            // 撮影の途中なら、重ねた静止画を外す画面の JS も止まっている
            freeze::clear();
            let again = reloaded
                .get()
                .is_some_and(|at| at.elapsed() < RELOAD_INTERVAL);
            if !again {
                reloaded.set(Some(Instant::now()));
                core.Reload()?;
            }
        }
        Ok(())
    }));
    let mut token = 0;
    let _ = core.add_ProcessFailed(&handler, &mut token);
}

/// 画面からの呼び出しを crate::app へ渡す。呼べる名前はウィンドウごとに決まっている
/// （capabilities と、app/mod.rs の MAIN_COMMANDS / PREVIEW_COMMANDS の両方で絞る）。
/// 例外の中身は画面へ渡さず、固定のエラーだけを返す。
fn dispatch(
    window: &WebviewWindow,
    application: &Arc<Application>,
    name: &'static str,
    args: Vec<Value>,
) -> Result<Value, &'static str> {
    let kind = match window.label() {
        MAIN_LABEL => WindowKind::Main,
        PREVIEW_LABEL => WindowKind::Preview,
        RANKING_LABEL => WindowKind::Ranking,
        TEMPLATES_LABEL => WindowKind::Templates,
        _ => return Err("failed"),
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        application.dispatch(kind, name, &args)
    }));
    match outcome {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err("failed"),
        Err(_) => {
            logs::failure(&format!("bridge.{name}"), Some("panic"));
            Err("failed")
        }
    }
}

macro_rules! commands {
    ($($name:ident),* $(,)?) => {
        $(
            // async を付けると UI スレッドの外で動く（DB の読み取りや保存ダイアログで画面を止めない）
            #[tauri::command(async)]
            fn $name(
                window: WebviewWindow,
                application: State<'_, Arc<Application>>,
                args: Vec<Value>,
            ) -> Result<Value, &'static str> {
                dispatch(&window, application.inner(), stringify!($name), args)
            }
        )*

        /// 呼べる関数の登録。名前の一覧は commands! の呼び出し 1 か所だけにする
        fn invoke_handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$($name),*]
        }
    };
}

commands!(
    get_status,
    list_sessions,
    list_tracks,
    copy_export,
    save_export,
    submit_key,
    get_settings,
    set_settings,
    open_preview,
    open_ranking,
    get_rewind_year,
    open_template_manager,
    manage_template,
    templates_changed,
    apply_update,
    export_bundle,
    import_bundle,
    open_history,
    list_library,
    open_library,
    delete_library,
    open_link,
    open_share_composer,
    copy_share_text,
    quit,
    get_preview,
    update_preview_layout,
    save_preview_image,
    copy_preview_image,
    freeze_preview,
    save_preview_html,
    edit_preview,
    set_preview_typing,
    copy_preview_export,
    save_preview_export,
    get_ranking,
    open_ranking_day,
    update_ranking_layout,
    copy_ranking_text,
    save_ranking_image,
    copy_ranking_image,
    freeze_ranking,
    get_templates,
    show_template,
    copy_template_prompt,
    edit_template_html,
    template_files_stamp,
    pick_template_file,
    check_template,
    copy_fix_prompt,
    save_template,
    rename_template,
    delete_template,
    open_templates_folder,
);

fn fail_startup(message: &str, code: i32) -> ! {
    shell::show_error(message);
    std::process::exit(code);
}

/// 画面を出す前の準備（単一起動、ログ、更新の適用、保存先の掃除）をして、アプリを組み立てる。
/// 2 つ目の起動のときは None。単一起動の印は、終了まで持ち続けるため返す。
/// restarted は、Velopack が更新の後に起動し直したものか（`update::handle_startup` の結果）
fn build_app(
    restarted: bool,
) -> Option<(shell::InstanceLock, tauri::App, Arc<TauriHost>, PathBuf)> {
    let user_data = runtime::user_data_dir();
    // 2 つ目の起動なら、既存のウィンドウを前面に出して終わる
    let instance_lock = shell::enter_single_instance(&user_data)?;
    // 前の名前の設定を引き継ぐ。ログを開くと今の名前のフォルダができるので、その前に行う
    let migrated = migrate::migrate_user_data();
    logs::setup(&user_data);
    logs::install_panic_hook(&user_data);
    logs::event(&format!("start {}", crate::VERSION));
    match migrated {
        Ok(true) => logs::event("startup.migrate"),
        Ok(false) => {}
        Err(_) => logs::failure("startup.migrate", Some("io")),
    }
    // ダウンロード済みの更新は、1 つ目のプロセスだけが入れる（2 つ目は上で終わっていて、更新に触れない）。
    // 頼めたらここで終わり、新しい版が起動する。入れ替えに失敗して起動し直されたときは、今の版で続ける
    let updater = Updater::new();
    apply_pending_on_startup(&updater, restarted);
    // ランタイムが無ければ、ここで案内する（ウィンドウを作るところまで進むと、Tauri の英語の案内が先に出る）
    if tauri::webview_version().is_err() {
        logs::failure("startup.webview", Some("missing"));
        fail_startup(shell::WEBVIEW_ERROR, 1);
    }

    let storage = match runtime::webview_storage_dir() {
        Ok(path) => path,
        Err(_) => {
            logs::failure("startup.storage", Some("overlap"));
            fail_startup(STARTUP_ERROR, 1);
        }
    };
    // 前回の終了で消し残した一時データを消す
    shell::remove_storage(&storage, Duration::ZERO);

    let windows = WindowStates::load(user_data.join(WINDOW_FILE));
    let host = Arc::new(TauriHost::new(storage.clone(), updater, windows));
    let application = Arc::new(Application::new(AppOptions {
        user_data,
        dev_db_path: runtime::dev_db_path(),
        dev_plain: runtime::dev_plain_db(),
        serato_db_path: runtime::serato_db_path(),
        virtualdj_home: runtime::virtualdj_home(),
        traktor_root: runtime::traktor_root(),
        host: host.clone(),
        key_store: None,
        // デモでは実際の rekordbox の設定も読まない。
        env: runtime::dev_db_path()
            .filter(|_| runtime::dev_plain_db())
            .map(|path| {
                let root = std::path::Path::new(&path)
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."))
                    .to_string_lossy()
                    .into_owned();
                crate::rb::paths::PlatformEnv {
                    platform: "win32".into(),
                    home: root.clone(),
                    app_data: root,
                }
            }),
        default_time_zone: crate::timing::system_time_zone(),
    }));
    application.start();

    let theme = application.theme();
    let setup_host = host.clone();
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(application)
        .manage(host.clone())
        .invoke_handler(invoke_handler())
        .setup(move |app| {
            let handle = app.handle().clone();
            let _ = setup_host.handle.set(handle.clone());
            // ウィンドウを作る前に決める（作ってからでは、違う明るさが一瞬見える）
            setup_host.set_theme(theme);
            let built = base_builder(
                &handle,
                MAIN_LABEL,
                WebviewUrl::App("index.html".into()),
                &setup_host.storage,
            )
            .title(WINDOW_TITLE)
            .inner_size(MAIN_SIZE.0, MAIN_SIZE.1)
            .min_inner_size(MAIN_MIN_SIZE.0, MAIN_MIN_SIZE.1)
            .build();
            // setup はイベントループの中で呼ばれ、エラーを返すと Tauri が panic で終える（下の build の Err には来ない）。
            // 何も出さずに終わらないよう、ここで案内する
            let Ok(window) = built else {
                // 案内を出している間に、見張り（spawn_load_watchdog）が同じ案内を重ねないようにする
                setup_host.main_loaded.store(true, Ordering::SeqCst);
                logs::failure("startup.webview", Some("window"));
                fail_startup(shell::WEBVIEW_ERROR, 1);
            };
            setup_host.restore_window(&window, MAIN_MIN_SIZE);
            harden(&window);
            Ok(())
        })
        .on_window_event(|window, event| {
            let host = window.state::<Arc<TauriHost>>();
            match event {
                WindowEvent::CloseRequested { api, .. } => return close_requested(window, api),
                // ほかのウィンドウへ移ったときにも保存する（開いたまま PC を終了しても覚えているように）
                WindowEvent::Focused(false) => {
                    let current = window.app_handle().get_webview_window(window.label());
                    if current.is_some_and(|current| host.record_window(&current)) {
                        let host = Arc::clone(&host);
                        std::thread::spawn(move || host.windows.save());
                    }
                    return;
                }
                // 開いている間に設定か OS のテーマが変わったら、地の色（広げたときに見える）とページを合わせる
                WindowEvent::ThemeChanged(theme) => {
                    let current = window.app_handle().get_webview_window(window.label());
                    if let Some(current) = current {
                        let dark = matches!(theme, Theme::Dark);
                        let (red, green, blue) = if dark {
                            shell::BACKGROUND_DARK
                        } else {
                            shell::BACKGROUND_LIGHT
                        };
                        let _ = current.eval(theme_script(dark));
                        let _ = current.set_background_color(Some(Color(red, green, blue, 0xFF)));
                    }
                    return;
                }
                WindowEvent::Destroyed => {}
                _ => return,
            }
            if window.label() == PREVIEW_LABEL {
                host.preview_loaded.store(false, Ordering::SeqCst);
                // 重ねていた窓はウィンドウと一緒に消えている。覚えている分を手放す
                freeze::clear();
            } else if window.label() == RANKING_LABEL {
                host.ranking_loaded.store(false, Ordering::SeqCst);
                freeze::clear();
            } else if window.label() == TEMPLATES_LABEL {
                host.templates_loaded.store(false, Ordering::SeqCst);
            } else if window.label() == MAIN_LABEL {
                // メインを閉じたら、子ウィンドウも閉じる
                for label in [PREVIEW_LABEL, RANKING_LABEL, TEMPLATES_LABEL] {
                    if let Some(child) = window.app_handle().get_webview_window(label) {
                        let _ = child.destroy();
                    }
                }
            }
        })
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(_) => {
            logs::failure("startup.webview", Some("build"));
            fail_startup(shell::WEBVIEW_ERROR, 1);
        }
    };
    Some((instance_lock, app, host, storage))
}

/// 画面が出ないまま待ち続けないようにする（WebView2 がない、壊れているなど）。
fn spawn_load_watchdog(host: Arc<TauriHost>) {
    std::thread::spawn(move || {
        std::thread::sleep(LOAD_TIMEOUT);
        if !host.main_loaded.load(Ordering::SeqCst) {
            logs::failure("startup.webview", Some("timeout"));
            fail_startup(shell::WEBVIEW_ERROR, 2);
        }
    });
}

/// イベントループを回す。終了では WebView の保存先を消し、終了をログに残す。
fn run_until_exit(app: tauri::App, storage: PathBuf) {
    app.run(move |_handle, event| {
        if let RunEvent::Exit = event {
            shell::remove_storage(&storage, shell::STORAGE_REMOVE_TIMEOUT);
            logs::event("exit");
        }
    });
}

/// アプリを起動して、終了まで動かす。restarted は、Velopack が更新の後に起動し直したものか。
pub fn run(restarted: bool) {
    let Some((_instance_lock, app, host, storage)) = build_app(restarted) else {
        return;
    };
    spawn_load_watchdog(host);
    run_until_exit(app, storage);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(url: &str) -> bool {
        navigation_allowed(&Url::parse(url).expect("url"))
    }

    #[test]
    fn navigation_is_limited_to_bundled_pages_and_about() {
        assert!(allowed("http://tauri.localhost/index.html"));
        assert!(allowed("https://tauri.localhost/x"));
        assert!(!allowed("http://tauri.localhost:8080/"));
        assert!(allowed("about:blank"));
        assert!(allowed("about:srcdoc"));
        assert!(!allowed("about:config"));
        assert!(!allowed("file:///C:/x"));
        assert!(!allowed("https://example.com/"));
    }
}
