//! JavaScript と動作を合わせるための小さな関数。
//!
//! Python の `str.strip()` / `\s` と同じ空白の判定（`is_py_whitespace`、`py_strip`）もここに置く。
//! settings や keys が Python 版と同じ文字集合で strip するために使う。

/// JS の `\s` と `String.prototype.trim` が扱う文字
pub const JS_WHITESPACE: &str = "\u{9}\u{A}\u{B}\u{C}\u{D}\u{20}\u{A0}\u{1680}\
\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200A}\
\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";

/// 正規表現（regex クレート）の文字クラス `[...]` の中に書く形。`JS_WHITESPACE` と同じ集合
pub const JS_S_CLASS: &str = r"\x{9}\x{A}\x{B}\x{C}\x{D}\x{20}\x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// JS の空白か。
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | '\u{20}'
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// Python の `str.isspace()` が真になる文字か。
///
/// Unicode の White_Space に、Python が加える `\x1c`〜`\x1f` を足した集合
/// （Rust の `char::is_whitespace` は後者を含まない）。
pub fn is_py_whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1C}'..='\u{1F}')
}

/// Python の `str.strip()`（引数なし）と同じ文字集合で前後の空白を除く。
pub fn py_strip(text: &str) -> &str {
    text.trim_matches(is_py_whitespace)
}

/// `Date.now()` と同じくミリ秒の整数を返す。
pub fn now_ms() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(elapsed) => i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
        // 時計が 1970 年より前のとき
        Err(err) => -i64::try_from(err.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// `String.prototype.trim` と同じ文字集合で空白を除く。
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// JS の `String(number)` と同じ文字列にする。
pub fn js_number_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    // 最短で往復できる桁（`d.ddde±x` の形）。Python の repr と同じ桁になる
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exp_text) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exp10: i64 = exp_text.parse().unwrap_or(0);
    let all_digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = all_digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    // 値 = 0.digits × 10^n
    let k = digits.len() as i64;
    let n = exp10 + 1;
    if k <= n && n <= 21 {
        let zeros = "0".repeat((n - k) as usize);
        return format!("{sign}{digits}{zeros}");
    }
    if 0 < n && n <= 21 {
        let (head, tail) = digits.split_at(n as usize);
        return format!("{sign}{head}.{tail}");
    }
    if -6 < n && n <= 0 {
        let zeros = "0".repeat((-n) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let e = n - 1;
    let mantissa = if k == 1 {
        digits.to_string()
    } else {
        format!("{}.{}", &digits[..1], &digits[1..])
    };
    let e_sign = if e >= 0 { '+' } else { '-' };
    format!("{sign}{mantissa}e{e_sign}{}", e.abs())
}

/// base64 の 1 文字の値。範囲外は None
fn b64_value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Node の `Buffer.from(text, 'base64')` に合わせた decode。
///
/// 不正な文字を読み飛ばし、URL セーフの文字とパディングなしを受け入れ、最初の `=` で止まる。
pub fn lenient_b64decode(text: &str) -> Vec<u8> {
    let head = text.split('=').next().unwrap_or("");
    let mut values: Vec<u8> = head
        .bytes()
        .map(|c| match c {
            b'-' => b'+',
            b'_' => b'/',
            other => other,
        })
        .filter_map(b64_value)
        .collect();
    // 余りが 1 文字のときは 1 バイトにもならないので捨てる
    if values.len() % 4 == 1 {
        values.pop();
    }
    let mut out = Vec::with_capacity(values.len() / 4 * 3 + 2);
    for chunk in values.chunks(4) {
        let mut acc: u32 = 0;
        for (i, v) in chunk.iter().enumerate() {
            acc |= u32::from(*v) << (18 - 6 * i);
        }
        let bytes = acc.to_be_bytes();
        // 4 文字で 3 バイト、3 文字で 2 バイト、2 文字で 1 バイト。端の余りのビットは捨てる
        out.extend_from_slice(&bytes[1..chunk.len()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_sets_match_python() {
        let chars: Vec<char> = JS_WHITESPACE.chars().collect();
        assert_eq!(chars.len(), 25);
        assert!(chars.iter().all(|c| is_js_whitespace(*c)));
        assert!(!is_js_whitespace('\u{85}'));
        assert!(!is_js_whitespace('\u{1C}'));
        assert!(!is_js_whitespace('\u{200B}'));
        assert!(is_js_whitespace('\u{FEFF}'));
        assert_eq!(js_trim("\u{FEFF} \u{3000}a b\u{A0}\n"), "a b");
        // Python の strip は \x1c〜\x1f と \x85 を空白とし、\ufeff は空白としない
        assert_eq!(py_strip("\u{1C}\u{85} a \u{3000}"), "a");
        assert_eq!(py_strip("\u{FEFF}a"), "\u{FEFF}a");
    }

    #[test]
    fn js_s_class_is_usable_in_regex() {
        let re = regex::Regex::new(&format!("[{JS_S_CLASS}]")).unwrap();
        for c in JS_WHITESPACE.chars() {
            assert!(re.is_match(&c.to_string()), "{c:?}");
        }
        assert!(!re.is_match("a"));
        assert!(!re.is_match("\u{200B}"));
        assert!(!re.is_match("\u{85}"));
    }

    #[test]
    fn now_ms_is_recent() {
        // 2020-01-01 より後
        assert!(now_ms() > 1_577_836_800_000);
    }

    #[test]
    fn number_to_string_matches_js() {
        // 期待値は Python 版 js_number_to_string の出力
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.0, "-1"),
            (1.5, "1.5"),
            (0.1, "0.1"),
            (0.000001, "0.000001"),
            (0.0000001, "1e-7"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123456789012345680000.0, "123456789012345680000"),
            (1.2345e25, "1.2345e+25"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (5e-324, "5e-324"),
            (100.0, "100"),
            (1234.5678, "1234.5678"),
            (-0.000123, "-0.000123"),
            (0.30000000000000004, "0.30000000000000004"),
            (f64::NAN, "NaN"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
        ];
        for (value, expected) in cases {
            assert_eq!(js_number_to_string(*value), *expected, "{value:e}");
        }
    }

    #[test]
    fn b64_matches_node_behavior() {
        assert_eq!(lenient_b64decode("aGVsbG8="), b"hello");
        assert_eq!(lenient_b64decode("aGVsbG8"), b"hello");
        assert_eq!(lenient_b64decode("aGVs bG8\n"), b"hello");
        assert_eq!(lenient_b64decode("aGVsbG8=junk"), b"hello");
        assert_eq!(lenient_b64decode("-_-_"), vec![0xfb, 0xff, 0xbf]);
        assert_eq!(lenient_b64decode(""), Vec::<u8>::new());
        assert_eq!(lenient_b64decode("A"), Vec::<u8>::new());
        assert_eq!(lenient_b64decode("AAAAA"), vec![0, 0, 0]);
        assert_eq!(lenient_b64decode("QQ"), b"A");
        assert_eq!(lenient_b64decode("QR"), b"A");
        assert_eq!(lenient_b64decode("=abc"), Vec::<u8>::new());
    }
}
