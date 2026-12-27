//! 配布先での調査のためのログ。
//!
//! 固定の出来事の名前と例外の種類だけを記録する。例外の本文や値は書かない
//! （鍵やトークンが混ざる可能性があるため）。そのため `failure` は種類名の文字列だけを受ける。
//! 形式は Python の RotatingFileHandler（512 KiB で回し、.1 と .2 を残す）と同じ。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// 1 つのファイルの上限（Python 版の maxBytes）
const MAX_BYTES: u64 = 512 * 1024;
/// 残す古いファイルの数（Python 版の backupCount）
const BACKUP_COUNT: u32 = 2;
/// 行の終わり。Python は Windows のテキストモードで書くので CRLF になる
const LINE_END: &str = if cfg!(windows) { "\r\n" } else { "\n" };

struct LogFile {
    path: PathBuf,
    file: File,
    size: u64,
}

fn state() -> &'static Mutex<Option<LogFile>> {
    static STATE: OnceLock<Mutex<Option<LogFile>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(None))
}

fn open_append(path: &Path) -> std::io::Result<(File, u64)> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let size = file.metadata()?.len();
    Ok((file, size))
}

/// `<path>.<n>` の名前。
fn backup_path(path: &Path, n: u32) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{n}"));
    PathBuf::from(name)
}

impl LogFile {
    /// Python の `doRollover` と同じ順で .2 <- .1 <- 本体 とずらし、新しい本体を開く。
    fn rollover(&mut self) -> std::io::Result<()> {
        for i in (1..BACKUP_COUNT).rev() {
            let (from, to) = (backup_path(&self.path, i), backup_path(&self.path, i + 1));
            if from.exists() {
                let _ = fs::remove_file(&to);
                fs::rename(&from, &to)?;
            }
        }
        let first = backup_path(&self.path, 1);
        let _ = fs::remove_file(&first);
        fs::rename(&self.path, &first)?;
        let (file, size) = open_append(&self.path)?;
        self.file = file;
        self.size = size;
        Ok(())
    }

    fn write_line(&mut self, line: &str) {
        let bytes = line.as_bytes();
        // Python の shouldRollover と同じく、書いた後に上限に達するなら先に回す
        if self.size + bytes.len() as u64 >= MAX_BYTES {
            // 回せなくても、書けるなら続けて書く
            let _ = self.rollover();
        }
        if self.file.write_all(bytes).is_ok() {
            self.size += bytes.len() as u64;
        }
    }
}

/// ログファイル（`<user_data>/logs/mixliner.log`）を開く。失敗してもアプリは止めない。
pub fn setup(user_data: &Path) {
    let folder = user_data.join("logs");
    if fs::create_dir_all(&folder).is_err() {
        return;
    }
    let path = folder.join("mixliner.log");
    let Ok((file, size)) = open_append(&path) else {
        return;
    };
    *crate::sync::lock(state()) = Some(LogFile { path, file, size });
}

/// `YYYY-MM-DD HH:MM:SS,mmm LEVEL message`（ローカル時刻）の 1 行にする。
fn format_line(level: &str, message: &str) -> String {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f");
    format!("{stamp} {level} {message}{LINE_END}")
}

fn write(level: &str, message: &str) {
    let line = format_line(level, message);
    if let Some(log) = crate::sync::lock(state()).as_mut() {
        log.write_line(&line);
    }
}

/// 固定の名前の出来事を記録する（INFO）。setup の前なら何もしない。
pub fn event(name: &str) {
    write("INFO", name);
}

/// 失敗を記録する（WARNING）。例外は種類の名前だけを書く。なければ `-`。
pub fn failure(name: &str, err_kind: Option<&str>) {
    write("WARNING", &format!("{name} {}", err_kind.unwrap_or("-")));
}

/// crash.log の上限。これを超えていたら書かない（めったに書かれないのでローテーションはしない）
const CRASH_MAX_BYTES: u64 = 1024 * 1024;

/// crash.log の 1 行。`日時 版 スレッド名 file:line`。
/// panic の中身（メッセージ）は引数に取らない。パスや鍵が混ざりうるため。バックトレースも書かない。
fn crash_line(
    now: chrono::DateTime<chrono::Local>,
    version: &str,
    thread: &str,
    file: &str,
    line: u32,
) -> String {
    let stamp = now.format("%Y-%m-%d %H:%M:%S,%3f");
    format!("{stamp} {version} {thread} {file}:{line}{LINE_END}")
}

/// panic の記録を `<user_data>/crash.log` に追記し、前のフックも呼ぶ。
/// 書くのは日時、版、スレッド名、発生場所だけ。
pub fn install_panic_hook(user_data: &Path) {
    let path = user_data.join("crash.log");
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let (file, line) = info.location().map_or(("unknown", 0), |location| {
            (location.file(), location.line())
        });
        let text = crash_line(
            chrono::Local::now(),
            crate::VERSION,
            thread.name().unwrap_or("unnamed"),
            file,
            line,
        );
        let small = fs::metadata(&path).map_or(true, |meta| meta.len() <= CRASH_MAX_BYTES);
        if small {
            if let Ok(mut crash) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = crash.write_all(text.as_bytes());
            }
        }
        // ログの書き込み中に panic したときに同じスレッドで固まらないよう、待たずに取れたときだけ書く
        if let Ok(mut guard) = state().try_lock() {
            if let Some(log) = guard.as_mut() {
                log.write_line(&format_line("WARNING", "panic -"));
            }
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_line_has_only_fixed_fields() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 4, 9, 8, 7)
            .unwrap();
        let text = crash_line(now, "0.3.1", "update-check", "src/update.rs", 42);
        assert_eq!(
            text,
            format!("2026-12-04 09:08:07,000 0.3.1 update-check src/update.rs:42{LINE_END}")
        );
    }

    // グローバルな状態を使うので、試験は 1 つにまとめて順に確かめる
    #[test]
    fn writes_formatted_lines_and_rotates() {
        // setup の前は何もしない
        event("before_setup");
        failure("before_setup", None);

        let dir = tempfile::tempdir().unwrap();
        setup(dir.path());
        event("app_started");
        failure("key_failed", Some("OSError"));
        failure("plain_failure", None);
        let text = fs::read_to_string(dir.path().join("logs").join("mixliner.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text:?}");
        let re =
            regex::Regex::new(r"\A\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2},\d{3} (INFO|WARNING) (.+)\z")
                .unwrap();
        for line in &lines {
            assert!(re.is_match(line), "{line:?}");
        }
        assert!(lines[0].ends_with(" INFO app_started"));
        assert!(lines[1].ends_with(" WARNING key_failed OSError"));
        assert!(lines[2].ends_with(" WARNING plain_failure -"));
        assert!(!text.contains("before_setup"));

        // 上限を超えるまで書くと .1 ができ、さらに書くと .2 もできる。.3 はできない
        let long = "x".repeat(1000);
        for _ in 0..1200 {
            event(&long);
        }
        let log = dir.path().join("logs");
        assert!(log.join("mixliner.log.1").exists());
        assert!(log.join("mixliner.log.2").exists());
        assert!(!log.join("mixliner.log.3").exists());
        for name in ["mixliner.log", "mixliner.log.1", "mixliner.log.2"] {
            let size = fs::metadata(log.join(name)).unwrap().len();
            assert!(size < MAX_BYTES, "{name} {size}");
        }
        // 一時フォルダを消せるよう、ファイルを閉じる
        *state().lock().unwrap() = None;
    }

    #[test]
    fn setup_failure_does_not_panic() {
        // ログのフォルダを作れない場所（ファイルの下）
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("file");
        fs::write(&blocker, b"x").unwrap();
        setup(&blocker.join("sub"));
    }
}
