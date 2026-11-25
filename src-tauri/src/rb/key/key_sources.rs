//! URL から鍵の候補を取得する。
//!
//! https 以外へはアクセスしない（リダイレクト先も含む）。取得元の URL はソースに持たない。

use std::time::Duration;

use crate::net::{self, FetchError, FetchOptions, Response};

const MAX_CANDIDATES: usize = 20;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
/// SQLCipher の鍵の長さ（16 進 64 文字）
const KEY_LEN: usize = 64;

/// SQLCipher の鍵形式（16 進 64 文字）か。`[0-9a-fA-F]{64}` の fullmatch と同じ。
pub fn is_key_format(text: &str) -> bool {
    text.len() == KEY_LEN && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// テキストから「ちょうど 64 文字の 16 進列」を重複なしで最大 20 件抽出する。
pub fn extract_candidates(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut result: Vec<String> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_hexdigit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
            i += 1;
        }
        if i - start == KEY_LEN {
            // 16 進の並びは ASCII だけなので、バイトの境界は文字の境界
            let run = &text[start..i];
            if !result.iter().any(|existing| existing == run) {
                result.push(run.to_string());
                if result.len() >= MAX_CANDIDATES {
                    break;
                }
            }
        }
    }
    result
}

/// scheme が https の URL か。Python の `urlsplit(url).scheme == "https"` と同じ判定にする。
///
/// 先頭の制御文字と空白は無視し、タブと改行は取り除き、scheme の大文字小文字は区別しない。
///
/// settings.rs の `is_https_url` とは別の規則（まとめない）。あちらは設定に保存する値を選ぶ判定で、
/// `https://` で始まり空白を含まない形だけを通す（Now Playing の settings.py と同じ）。こちらは
/// 取得の直前とリダイレクト先の URL に使い、Python 版の key_sources と同じく scheme だけを見る。
/// まとめると、保存できる URL か、取得してよい URL のどちらかの範囲が変わる。
fn is_https(url: &str) -> bool {
    let trimmed = url.trim_start_matches(|c: char| c <= ' ');
    let cleaned: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let Some((scheme, _rest)) = cleaned.split_once(':') else {
        return false;
    };
    // scheme は英字で始まり、英数字と + - . だけのときだけ scheme として扱う
    let valid_scheme = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid_scheme && scheme.eq_ignore_ascii_case("https")
}

/// 取得関数を差し替えられる版。失敗時は空リストで、エラーは返さない。
pub fn fetch_candidates_with(
    url: &str,
    fetch_impl: &dyn Fn(&str, &FetchOptions) -> Result<Response, FetchError>,
) -> Vec<String> {
    if !is_https(url) {
        return Vec::new();
    }
    let options = FetchOptions {
        timeout: TIMEOUT,
        max_bytes: MAX_BODY_BYTES,
        // Python 版にはない追加：リダイレクト先が https 以外なら、接続せずに拒否する
        https_only: true,
        ..FetchOptions::default()
    };
    let Ok(response) = fetch_impl(url, &options) else {
        return Vec::new();
    };
    if !(200..300).contains(&response.status) {
        return Vec::new();
    }
    // リダイレクト後の URL が https 以外なら拒否する
    if !response.url.is_empty() && !is_https(&response.url) {
        return Vec::new();
    }
    // 上限で切り詰められた場合も、読めた分の本文を使う
    extract_candidates(&String::from_utf8_lossy(&response.body))
}

/// 1 つの URL から鍵候補を取得する。resolver にはこれを渡す。
pub fn fetch_candidates_for_url(url: &str) -> Vec<String> {
    fetch_candidates_with(url, &net::fetch)
}

/// 複数の URL から順に取得して、重複を除いた候補を返す（最大 20 件）。
pub fn fetch_candidates(urls: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for url in urls {
        for key in fetch_candidates_for_url(url) {
            if !result.contains(&key) {
                result.push(key);
            }
        }
        if result.len() >= MAX_CANDIDATES {
            result.truncate(MAX_CANDIDATES);
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn hex64(seed: char) -> String {
        seed.to_string().repeat(KEY_LEN)
    }

    fn ok_response(url: &str, status: u16, body: &str) -> Response {
        Response {
            status,
            url: url.to_string(),
            headers: HashMap::new(),
            body: body.as_bytes().to_vec(),
            truncated: false,
        }
    }

    #[test]
    fn key_format() {
        assert!(is_key_format(&hex64('a')));
        assert!(is_key_format(&hex64('F')));
        assert!(is_key_format(&format!(
            "{}{}",
            "0123456789".repeat(6),
            "abcd"
        )));
        assert!(!is_key_format(&hex64('g')));
        assert!(!is_key_format(&"a".repeat(63)));
        assert!(!is_key_format(&"a".repeat(65)));
        assert!(!is_key_format(&format!("{}\n", "a".repeat(63))));
        assert!(!is_key_format(&format!("{} ", "a".repeat(63))));
        assert!(!is_key_format(""));
        // 全角の数字は 16 進として扱わない
        assert!(!is_key_format(&format!("{}\u{FF10}", "a".repeat(63))));
    }

    #[test]
    fn extract_exact_runs_only() {
        let a = hex64('a');
        let b = hex64('b');
        let text = format!("x {a} y {b} z {a} {} {}", "c".repeat(63), "d".repeat(65));
        assert_eq!(extract_candidates(&text), vec![a.clone(), b.clone()]);
        // 区切りが 16 進でない文字なら取れる
        assert_eq!(
            extract_candidates(&format!("key=\"{a}\",")),
            vec![a.clone()]
        );
        // 16 進の文字がつながっていると、並びが 64 より長いので取れない
        assert!(extract_candidates(&format!("{a}a")).is_empty());
        assert!(extract_candidates("").is_empty());
    }

    #[test]
    fn extract_limits_to_twenty() {
        let text: String = (0..30)
            .map(|i| format!("{:02x}{} ", i, "e".repeat(62)))
            .collect();
        let found = extract_candidates(&text);
        assert_eq!(found.len(), 20);
        assert!(found[0].starts_with("00"));
        assert!(found[19].starts_with("13"));
    }

    #[test]
    fn https_detection_matches_urlsplit() {
        // 期待値は Python の urlsplit(url).scheme == "https"
        for url in [
            "https://example.invalid/a",
            "HTTPS://example.invalid/a",
            " https://example.invalid/a",
            "\thttps://example.invalid/a",
            "ht\ttps://example.invalid/a",
        ] {
            assert!(is_https(url), "{url:?}");
        }
        for url in [
            "http://example.invalid/a",
            "ftp://example.invalid/a",
            "example.invalid/a",
            "https//example.invalid/a",
            "1https://example.invalid/a",
            "",
        ] {
            assert!(!is_https(url), "{url:?}");
        }
    }

    #[test]
    fn fetch_candidates_rejections() {
        let key = hex64('a');
        let calls = std::cell::Cell::new(0);
        let make = |status: u16, final_url: &'static str| {
            let key = key.clone();
            let calls = &calls;
            move |_url: &str, options: &FetchOptions| {
                calls.set(calls.get() + 1);
                assert_eq!(options.timeout, Duration::from_secs(5));
                assert_eq!(options.max_bytes, 1024 * 1024);
                assert!(options.https_only);
                Ok(ok_response(final_url, status, &format!("k {key}")))
            }
        };
        let url = "https://x.invalid/a";
        // 正常
        assert_eq!(
            fetch_candidates_with(url, &make(200, url_s())),
            vec![key.clone()]
        );
        assert_eq!(calls.get(), 1);
        // http は取得しない
        assert!(fetch_candidates_with("http://x.invalid/a", &make(200, url_s())).is_empty());
        assert_eq!(calls.get(), 1);
        // 2xx 以外
        assert!(fetch_candidates_with(url, &make(404, url_s())).is_empty());
        assert!(fetch_candidates_with(url, &make(300, url_s())).is_empty());
        assert_eq!(
            fetch_candidates_with(url, &make(204, url_s())),
            vec![key.clone()]
        );
        // リダイレクト後が https 以外
        assert!(fetch_candidates_with(url, &make(200, "http://y.invalid/a")).is_empty());
        // 最終 URL が空なら確認しない
        assert_eq!(
            fetch_candidates_with(url, &make(200, "")),
            vec![key.clone()]
        );
        // 通信の失敗
        let failing = |_: &str, _: &FetchOptions| Err(FetchError("io_error".to_string()));
        assert!(fetch_candidates_with(url, &failing).is_empty());
    }

    fn url_s() -> &'static str {
        "https://x.invalid/a"
    }

    #[test]
    fn truncated_body_is_still_used() {
        let key = hex64('c');
        let body = format!("{key} tail");
        let fetch_impl = |_: &str, _: &FetchOptions| {
            let mut response = ok_response(url_s(), 200, &body);
            response.truncated = true;
            Ok(response)
        };
        assert_eq!(fetch_candidates_with(url_s(), &fetch_impl), vec![key]);
    }

    #[test]
    fn non_https_urls_never_touch_the_network() {
        // 本物の取得関数でも、https 以外は接続せずに空
        assert!(fetch_candidates_for_url("http://127.0.0.1:1/").is_empty());
        assert!(fetch_candidates(&["http://127.0.0.1:1/".to_string(), "x".to_string()]).is_empty());
    }
}
