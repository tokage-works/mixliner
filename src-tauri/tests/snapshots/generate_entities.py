"""src-tauri/src/export/entities.rs を作る（Python の html.unescape と同じ表）。

注意：Python 版（src/mixliner）は削除済み。この期待値は、v0.1.0（Python 版の最後）の src/mixliner で作った。
作り直すには、その版を取り出して（git worktree などで）元のリポジトリの Python 環境で実行する。

html.unescape が使う HTML5 の文字参照の表（2231 件）と、数値参照の補正の表を Rust のソースにする。
Rust 側の関数 `unescape` は Python 3.12 の `html.unescape` と同じ手順で置き換える。

実行（元のリポジトリの Python 環境で。出力先は作業ツリー）:

    cd <元のリポジトリ>
    PYTHONUTF8=1 uv run python <作業ツリー>/src-tauri/tests/snapshots/generate_entities.py

出力は改行を変換しないようバイナリで書く（LF）。
作ったあとに `rustfmt --edition 2021 src-tauri/src/export/entities.rs` を通す（コミットしてあるのは整形後）。
"""

from __future__ import annotations

import html
import html.entities
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "src" / "export" / "entities.rs"

HEAD = '''//! Python の `html.unescape` と同じ文字参照の置き換え。
//!
//! 出どころ：Python 版 3.12 の標準ライブラリ html（`html.unescape`、`html.entities.html5`、
//! 数値参照の補正表）。表は `tests/snapshots/generate_entities.py` で作る。手で編集しない。
//! テンプレートの `<meta name="mixliner:columns">` のラベルを読むときだけ使う（`export/html.rs`）。

use std::sync::OnceLock;

use regex::{Captures, Regex};

/// 数値参照のうち、Python が別の文字に直すもの（0x00、0x80〜0x9f の一部）
const INVALID_CHARREFS: &[(u32, char)] = &[
'''

MID = """];

/// 数値参照で、空文字にする符号位置（昇順）
const INVALID_CODEPOINTS: &[u32] = &[
"""

MID2 = """];

/// HTML5 の名前つき参照（`;` ありと、`;` なしの古い形の両方。キーの昇順）
static HTML5: &[(&str, &str)] = &[
"""

TAIL = r'''];

fn charref_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 固定の正規表現なので、コンパイルは失敗しない
    RE.get_or_init(|| {
        Regex::new(r"&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\x0C <&#;]{1,32};?)")
            .expect("固定の正規表現")
    })
}

fn named(key: &str) -> Option<&'static str> {
    HTML5
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| HTML5[i].1)
}

/// 数字の列を符号位置にする。大きすぎる値は上限（0x110000）で止める。
fn parse_number(digits: &str, radix: u32) -> u32 {
    let mut value: u32 = 0;
    for c in digits.chars() {
        let d = c.to_digit(radix).unwrap_or(0);
        value = value.saturating_mul(radix).saturating_add(d).min(0x11_0000);
    }
    value
}

fn replace_charref(caps: &Captures) -> String {
    let s = &caps[1];
    if let Some(rest) = s.strip_prefix('#') {
        let rest = rest.trim_end_matches(';');
        let num = match rest.strip_prefix(['x', 'X']) {
            Some(hex) => parse_number(hex, 16),
            None => parse_number(rest, 10),
        };
        if let Some((_, c)) = INVALID_CHARREFS.iter().find(|(n, _)| *n == num) {
            return c.to_string();
        }
        if (0xD800..=0xDFFF).contains(&num) || num > 0x10_FFFF {
            return "\u{FFFD}".to_string();
        }
        if INVALID_CODEPOINTS.binary_search(&num).is_ok() {
            return String::new();
        }
        return char::from_u32(num).map(String::from).unwrap_or_default();
    }
    if let Some(value) = named(s) {
        return value.to_string();
    }
    // 標準の決まりどおり、いちばん長く一致する名前を探す（先頭 2 文字以上）
    let boundaries: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    for x in (2..boundaries.len()).rev() {
        let end = boundaries[x];
        if let Some(value) = named(&s[..end]) {
            return format!("{value}{}", &s[end..]);
        }
    }
    format!("&{s}")
}

/// Python の `html.unescape` と同じ。
pub fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    charref_regex()
        .replace_all(text, |caps: &Captures| replace_charref(caps))
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_examples() {
        // 期待値は Python の html.unescape の出力
        assert_eq!(unescape("a &amp; b"), "a & b");
        assert_eq!(unescape("&lt;&gt;&quot;&#x27;&#39;"), "<>\"''");
        assert_eq!(unescape("&amp"), "&");
        assert_eq!(unescape("&ampfoo"), "&foo");
        assert_eq!(unescape("&notit;"), "\u{ac}it;");
        assert_eq!(unescape("&unknown;"), "&unknown;");
        assert_eq!(unescape("&#0;"), "\u{fffd}");
        assert_eq!(unescape("&#x80;"), "\u{20ac}");
        assert_eq!(unescape("&#1;"), "");
        assert_eq!(unescape("&#x110000;"), "\u{fffd}");
        assert_eq!(unescape("&#99999999999999999999;"), "\u{fffd}");
        assert_eq!(unescape("&NotEqualTilde;"), "\u{2242}\u{338}");
        assert_eq!(unescape("& &#; &#x;"), "& &#; &#x;");
        assert_eq!(unescape("no entity"), "no entity");
    }
}
'''

BS = chr(92)


def rust_str(text: str) -> str:
    out = []
    for ch in text:
        o = ord(ch)
        if ch == '"':
            out.append(BS + '"')
        elif ch == BS:
            out.append(BS + BS)
        elif 0x20 <= o < 0x7F:
            out.append(ch)
        else:
            out.append(BS + "u{" + format(o, "x") + "}")
    return '"' + "".join(out) + '"'


def main() -> None:
    charrefs = sorted(html._invalid_charrefs.items())  # type: ignore[attr-defined]
    codepoints = sorted(html._invalid_codepoints)  # type: ignore[attr-defined]
    entries = sorted(html.entities.html5.items())
    lines = [HEAD]
    for num, text in charrefs:
        assert len(text) == 1
        lines.append(f"    (0x{num:x}, '{BS}u{{{ord(text):x}}}'),\n")
    lines.append(MID)
    lines.extend(f"    0x{cp:x},\n" for cp in codepoints)
    lines.append(MID2)
    for key, value in entries:
        lines.append(f"    ({rust_str(key)}, {rust_str(value)}),\n")
    lines.append(TAIL)
    OUT.write_bytes("".join(lines).encode("utf-8"))
    sys.stdout.write(f"wrote {OUT} ({len(entries)} entities)\n")


if __name__ == "__main__":
    main()
