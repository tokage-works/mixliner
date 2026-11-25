//! キー表記の読み取りと変換。
//!
//! 実 DB の ScaleName は Alphanumeric（1A〜12B）と Classic（Am、F# など）が混ざっている。

use crate::jscompat::py_strip;

/// Alphanumeric -> Classic（rekordbox の綴り）。(number, letter, classic)
const CLASSIC_OF: [(u8, char, &str); 24] = [
    (1, 'A', "Abm"),
    (2, 'A', "Ebm"),
    (3, 'A', "Bbm"),
    (4, 'A', "Fm"),
    (5, 'A', "Cm"),
    (6, 'A', "Gm"),
    (7, 'A', "Dm"),
    (8, 'A', "Am"),
    (9, 'A', "Em"),
    (10, 'A', "Bm"),
    (11, 'A', "F#m"),
    (12, 'A', "Dbm"),
    (1, 'B', "B"),
    (2, 'B', "F#"),
    (3, 'B', "Db"),
    (4, 'B', "Ab"),
    (5, 'B', "Eb"),
    (6, 'B', "Bb"),
    (7, 'B', "F"),
    (8, 'B', "C"),
    (9, 'B', "G"),
    (10, 'B', "D"),
    (11, 'B', "A"),
    (12, 'B', "E"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyValue {
    /// Alphanumeric の数字（1〜12）
    pub number: u8,
    /// 'A'（短調）か 'B'（長調）
    pub letter: char,
    /// DB の値（前後の空白を除いたもの）
    pub original: String,
    /// 元が Classic 表記か
    pub classic_original: bool,
}

fn semitone(note: char, accidental: Option<char>) -> i32 {
    let base: i32 = match note {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        _ => 11,
    };
    let shift = match accidental {
        Some('#') => 1,
        Some('b') => -1,
        _ => 0,
    };
    (base + shift).rem_euclid(12)
}

/// Classic 表記（`[A-G][#b]?m?` 全体に一致するもの）を (音名, 臨時記号, 短調か) に分ける。
fn parse_classic(text: &str) -> Option<(char, Option<char>, bool)> {
    let mut chars = text.chars().peekable();
    let note = chars.next().filter(|c| ('A'..='G').contains(c))?;
    let accidental = chars.next_if(|c| *c == '#' || *c == 'b');
    let minor = chars.next_if_eq(&'m').is_some();
    if chars.next().is_some() {
        return None;
    }
    Some((note, accidental, minor))
}

/// Alphanumeric 表記（`\d{1,2}[ABab]` 全体に一致するもの。数字は ASCII のみ）を分ける。
fn parse_alphanumeric(text: &str) -> Option<(u32, char)> {
    let letter = text.chars().next_back().filter(char::is_ascii_alphabetic)?;
    if !matches!(letter, 'A' | 'B' | 'a' | 'b') {
        return None;
    }
    let digits = &text[..text.len() - 1];
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, letter.to_ascii_uppercase()))
}

/// 半音の位置と A（短調）か B（長調）から Alphanumeric を引く。異名同音をまとめて引くための検索
fn find_by_pitch(pitch: i32, minor: bool) -> Option<(u8, char)> {
    let want = if minor { 'A' } else { 'B' };
    CLASSIC_OF.iter().find_map(|(number, letter, classic)| {
        let (note, accidental, is_minor) = parse_classic(classic)?;
        (*letter == want && is_minor == minor && semitone(note, accidental) == pitch)
            .then_some((*number, *letter))
    })
}

/// 読めない値と None は None。
pub fn parse_key(text: Option<&str>) -> Option<KeyValue> {
    let original = py_strip(text?);
    if original.is_empty() {
        return None;
    }
    if let Some((number, letter)) = parse_alphanumeric(original) {
        if !(1..=12).contains(&number) {
            return None;
        }
        return Some(KeyValue {
            number: number as u8,
            letter,
            original: original.to_string(),
            classic_original: false,
        });
    }
    let normalized = original.replace('♯', "#").replace('♭', "b");
    let (note, accidental, minor) = parse_classic(&normalized)?;
    let (number, letter) = find_by_pitch(semitone(note, accidental), minor)?;
    Some(KeyValue {
        number,
        letter,
        original: original.to_string(),
        classic_original: true,
    })
}

fn classic_of(number: u8, letter: char) -> &'static str {
    CLASSIC_OF
        .iter()
        .find(|(n, l, _)| *n == number && *l == letter)
        .map_or("", |(_, _, classic)| classic)
}

/// (key_num, key_letter)。Alphanumeric 以外では数字側を空にして綴りを letter 側に入れる。
pub fn key_parts(text: Option<&str>, notation: &str) -> (String, String) {
    let Some(value) = parse_key(text) else {
        return (String::new(), py_strip(text.unwrap_or("")).to_string());
    };
    match notation {
        "alphanumeric" => (value.number.to_string(), value.letter.to_string()),
        "classic" if value.classic_original => (String::new(), value.original),
        "classic" => (
            String::new(),
            classic_of(value.number, value.letter).to_string(),
        ),
        _ => (String::new(), value.original),
    }
}

pub fn format_key(text: Option<&str>, notation: &str) -> String {
    let (num, letter) = key_parts(text, notation);
    num + &letter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn all_24_keys_round_trip() {
        for (number, letter, classic) in CLASSIC_OF {
            let alphanumeric = format!("{number}{letter}");
            let from_alpha = parse_key(Some(&alphanumeric)).unwrap();
            assert_eq!((from_alpha.number, from_alpha.letter), (number, letter));
            assert!(!from_alpha.classic_original);
            assert_eq!(key_parts(Some(&alphanumeric), "classic"), pair("", classic));
            let from_classic = parse_key(Some(classic)).unwrap();
            assert_eq!((from_classic.number, from_classic.letter), (number, letter));
            assert!(from_classic.classic_original);
            assert_eq!(
                key_parts(Some(classic), "alphanumeric"),
                (number.to_string(), letter.to_string())
            );
            assert_eq!(key_parts(Some(classic), "classic"), pair("", classic));
            assert_eq!(format_key(Some(classic), "alphanumeric"), alphanumeric);
        }
    }

    #[test]
    fn enharmonic_and_unicode_accidentals() {
        let cases = [
            ("G#m", "1A"),
            ("D#m", "2A"),
            ("A#m", "3A"),
            ("C#m", "12A"),
            ("Gbm", "11A"),
            ("Gb", "2B"),
            ("C#", "3B"),
            ("G#", "4B"),
            ("D#", "5B"),
            ("A#", "6B"),
            ("Cb", "1B"),
            ("A♯m", "3A"),
            ("B♭", "6B"),
            ("E♭m", "2A"),
            ("F♯", "2B"),
        ];
        for (alias, alphanumeric) in cases {
            assert_eq!(
                format_key(Some(alias), "alphanumeric"),
                alphanumeric,
                "{alias}"
            );
            assert_eq!(key_parts(Some(alias), "classic"), pair("", alias));
        }
    }

    #[test]
    fn lowercase_alphanumeric_and_split() {
        assert_eq!(key_parts(Some("8a"), "alphanumeric"), pair("8", "A"));
        assert_eq!(key_parts(Some(" 8b "), "alphanumeric"), pair("8", "B"));
        assert_eq!(key_parts(Some("1A"), "alphanumeric"), pair("1", "A"));
        assert_eq!(key_parts(Some("12A"), "alphanumeric"), pair("12", "A"));
        assert_eq!(format_key(Some("12A"), "alphanumeric"), "12A");
        assert_eq!(key_parts(Some("8a"), "classic"), pair("", "Am"));
        // 先頭の 0 は int() と同じく許す（Python 版: 08A -> 8A）
        assert_eq!(key_parts(Some("08A"), "alphanumeric"), pair("8", "A"));
    }

    #[test]
    fn unreadable_values() {
        let bad_values = [
            "", "  ", "13A", "0A", "H", "Amin", "Amaj", "am", "a", "8C", "x", "００A", "100A", "8",
        ];
        for bad in bad_values {
            assert!(parse_key(Some(bad)).is_none(), "{bad:?}");
            let stripped = py_strip(bad);
            for notation in ["alphanumeric", "classic", "raw"] {
                assert_eq!(key_parts(Some(bad), notation), pair("", stripped));
            }
        }
        assert!(parse_key(Some("8A\nx")).is_none());
    }

    #[test]
    fn none_and_empty() {
        assert!(parse_key(None).is_none());
        for notation in ["alphanumeric", "classic", "raw", "unknown"] {
            assert_eq!(key_parts(None, notation), pair("", ""));
            assert_eq!(format_key(None, notation), "");
            assert_eq!(key_parts(Some(""), notation), pair("", ""));
        }
    }

    #[test]
    fn raw_and_unknown_notation_keep_original() {
        for notation in ["raw", "unknown"] {
            assert_eq!(key_parts(Some("8A"), notation), pair("", "8A"));
            assert_eq!(key_parts(Some(" Am "), notation), pair("", "Am"));
            assert_eq!(key_parts(Some("Zzz"), notation), pair("", "Zzz"));
        }
    }
}
