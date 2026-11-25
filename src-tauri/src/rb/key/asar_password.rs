//! app.asar からパスワードを取り出す。
//!
//! asar は約 109 MB あるので、文字列に直さずバイト列のまま正規表現で探す。
//! Python 版は latin-1 として読む（1 バイトが 1 文字）ので、取り出した値も 1 バイトを 1 文字にする。
//! パスワードはログにも出さない。

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::bytes::Regex;

use crate::rb::paths::nt_join;

const WIN_VENDOR_DIRS: [&str; 2] = ["rekordbox", "Pioneer"];
const MAC_APPS: [&str; 2] = ["rekordbox 7", "rekordbox 6"];

/// JS の /pass:\s*"(.*?)"/g。
///
/// latin-1 の範囲では、`\s` は \t \n \v \f \r 空白 NBSP（0xA0）。`.` は \r \n 以外
/// （Python 版が除く U+2028 と U+2029 は latin-1 に現れない）。
fn password_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // 固定の正規表現なので、組み立てに失敗することはない
        Regex::new(r#"(?-u)pass:[\x09-\x0D\x20\xA0]*"([^\r\n]*?)""#).expect("password regex")
    })
}

/// 比較キーの 1 要素。数字の並びは (0, 桁数, 先頭の 0 を除いた数字, "")、
/// 文字は (1, 0, 大文字小文字を畳んだ文字, 大小を入れ替えた文字)。
type NaturalPart = (u8, usize, String, String);

fn swap_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_lowercase() {
                c.to_uppercase().collect::<String>()
            } else if c.is_uppercase() {
                c.to_lowercase().collect::<String>()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// localeCompare(..., { numeric: true }) に近い比較キー。
///
/// 数字の並びは数値として比べ、文字は大文字小文字を区別せず比べる（同じなら小文字が先）。
/// ICU の照合順序の完全な再現ではない。
/// 数値は桁数の比較で扱うので、Python 版の int と同じく桁数の上限がない。
fn natural_key(name: &str) -> Vec<NaturalPart> {
    let mut parts: Vec<NaturalPart> = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    let flush_digits = |digits: &mut String, parts: &mut Vec<NaturalPart>| {
        if !digits.is_empty() {
            let stripped = digits.trim_start_matches('0').to_string();
            parts.push((0, stripped.len(), stripped, String::new()));
            digits.clear();
        }
    };
    let flush_text = |text: &mut String, parts: &mut Vec<NaturalPart>| {
        if !text.is_empty() {
            // 小文字を先にするため、元の文字の大小を入れ替えたものを最後の比較に使う
            parts.push((1, 0, text.to_lowercase(), swap_case(text)));
            text.clear();
        }
    };
    for c in name.chars() {
        if c.is_ascii_digit() {
            flush_text(&mut text, &mut parts);
            digits.push(c);
        } else {
            flush_digits(&mut digits, &mut parts);
            text.push(c);
        }
    }
    flush_digits(&mut digits, &mut parts);
    flush_text(&mut text, &mut parts);
    parts
}

/// 数字を含むバージョン名を新しい順に並べる。
fn list_dirs_newest_first(directory: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    // まず文字コードの順に並べ、そのあと安定な並べ替えで新しい順にする（同じ値は文字コードの順のまま）
    names.sort();
    names.sort_by_cached_key(|name| std::cmp::Reverse(natural_key(name)));
    names
}

/// rekordboxAgent の app.asar の候補（存在するものだけ）を返す。
///
/// Windows では program_files の下の rekordbox と Pioneer のバージョンフォルダを、新しい順に探す。
/// program_files が空なら Windows では何も返さない。
pub fn find_asar_files(platform: &str, program_files: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    if platform == "win32" {
        if program_files.is_empty() {
            return found;
        }
        for vendor in WIN_VENDOR_DIRS {
            let base = nt_join(program_files, vendor);
            for version in list_dirs_newest_first(&base) {
                let mut asar = nt_join(&base, &version);
                for part in ["rekordboxAgent-win32-x64", "resources", "app.asar"] {
                    asar = nt_join(&asar, part);
                }
                if std::path::Path::new(&asar).exists() {
                    found.push(asar);
                }
            }
        }
    } else if platform == "darwin" {
        for app in MAC_APPS {
            let asar = format!(
                "/Applications/{app}/rekordbox.app/Contents/MacOS/\
                 rekordboxAgent.app/Contents/Resources/app.asar"
            );
            if std::path::Path::new(&asar).exists() {
                found.push(asar);
            }
        }
    }
    found
}

/// asar 内の `pass: "..."` を全て取り出す（重複なし、出てきた順）。7.2 では空になりうる。
pub fn extract_passwords_from_bytes(asar_bytes: &[u8]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut result: Vec<String> = Vec::new();
    for caps in password_regex().captures_iter(asar_bytes) {
        let Some(group) = caps.get(1) else {
            continue;
        };
        if group.as_bytes().is_empty() {
            continue;
        }
        // latin-1：1 バイトを 1 文字にする
        let value: String = group.as_bytes().iter().map(|b| char::from(*b)).collect();
        if seen.insert(value.clone()) {
            result.push(value);
        }
    }
    result
}

/// ファイルを読んで `extract_passwords_from_bytes` にかける。読めなければ空。
pub fn extract_passwords(path: &str) -> Vec<String> {
    match std::fs::read(path) {
        Ok(bytes) => extract_passwords_from_bytes(&bytes),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn extract_passwords_matches_python() {
        // 期待値は Python 版の extract_passwords の出力
        let mut data: Vec<u8> = Vec::new();
        data.extend_from_slice(b"xx pass: \"abc\" yy pass:\t\xa0\"x y\" pass:\"\" pass: \"abc\" ");
        data.extend_from_slice(b"pass:\"caf\xe9\" pass: \"ab\ncd\" pass:\"q\r\" pass:\"zz\"  ");
        data.extend_from_slice(b"pass : \"no\" Pass: \"no\" pass:\x0b\x0c\"vt\"");
        assert_eq!(
            extract_passwords_from_bytes(&data),
            vec!["abc", "x y", "caf\u{e9}", "zz", "vt"]
        );
        assert!(extract_passwords_from_bytes(b"").is_empty());
        assert!(extract_passwords_from_bytes(b"pass: \"\"").is_empty());
    }

    #[test]
    fn extract_passwords_reads_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.asar");
        fs::write(&path, b"\x00\x01pass: \"dummy-pw\"\xff").unwrap();
        assert_eq!(extract_passwords(path.to_str().unwrap()), vec!["dummy-pw"]);
        assert!(extract_passwords(dir.path().join("none").to_str().unwrap()).is_empty());
    }

    fn make_dirs(base: &Path, names: &[&str]) {
        for name in names {
            fs::create_dir_all(base.join(name)).unwrap();
        }
    }

    #[test]
    fn version_folders_are_sorted_like_python() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            "7.0.9", "7.0.10", "7.1.0", "6.8.5", "10.0.0", "7.0.10b", "abc", "Abd", "a1", "a01",
            "a001", "v2", "V11", "9", "09", "x",
        ];
        make_dirs(dir.path(), &names);
        // 期待値は Python 版の _list_dirs_newest_first の出力
        let expected = [
            "x", "V11", "v2", "Abd", "abc", "a001", "a01", "a1", "10.0.0", "09", "9", "7.1.0",
            "7.0.10b", "7.0.10", "7.0.9", "6.8.5",
        ];
        assert_eq!(
            list_dirs_newest_first(dir.path().to_str().unwrap()),
            expected
        );
        assert!(list_dirs_newest_first(dir.path().join("none").to_str().unwrap()).is_empty());
    }

    fn make_asar(program_files: &Path, vendor: &str, version: &str) -> String {
        let folder = program_files
            .join(vendor)
            .join(version)
            .join("rekordboxAgent-win32-x64")
            .join("resources");
        fs::create_dir_all(&folder).unwrap();
        let asar = folder.join("app.asar");
        fs::write(&asar, b"x").unwrap();
        asar.to_string_lossy().into_owned()
    }

    #[test]
    fn find_asar_files_windows() {
        let dir = tempfile::tempdir().unwrap();
        let pf = dir.path();
        let a = make_asar(pf, "rekordbox", "7.0.9");
        let b = make_asar(pf, "rekordbox", "7.0.10");
        let c = make_asar(pf, "Pioneer", "6.8.5");
        // asar のないバージョンは含めない
        make_dirs(&pf.join("rekordbox"), &["8.0.0"]);
        let found = find_asar_files("win32", pf.to_str().unwrap());
        assert_eq!(found, vec![b, a, c]);
        // 区切りは Windows の形
        assert!(found[0].ends_with(r"rekordbox\7.0.10\rekordboxAgent-win32-x64\resources\app.asar"));
        // 空の Program Files、不明な環境、存在しない場所
        assert!(find_asar_files("win32", "").is_empty());
        assert!(find_asar_files("linux", pf.to_str().unwrap()).is_empty());
        assert!(find_asar_files("win32", pf.join("none").to_str().unwrap()).is_empty());
    }
}
