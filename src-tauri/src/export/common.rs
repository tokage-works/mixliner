//! 出力形式に共通の型と補助関数。
//!
//! Python の数値の書式（`repr(float)`、`format(x, "g")`、`round(x, 3)`）と同じ文字列を
//! 作る関数も置く。出力を 1 バイトも変えないため、Rust の既定の書式は使わない。

use std::collections::BTreeSet;
use std::fmt;

use chrono::{DateTime, TimeDelta, Utc};

use crate::model::{PlayedTime, PlayedTimeSource, PlayedTrack};
use crate::timing::{format_offset, start_time, to_local};

/// HTML の列幅などの固定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// (列 id, px)。並びは出力の順になる
    pub widths: Vec<(String, i64)>,
    pub table_width: Option<i64>,
    pub body_width: Option<i64>,
}

/// ImagePath から data URI を作る関数
pub type ArtworkLoader<'a> = dyn Fn(Option<&str>) -> Option<String> + 'a;

pub struct ExportRequest<'a> {
    /// created_at 順に並べ済みの曲
    pub tracks: &'a [PlayedTrack],
    pub played_time: PlayedTime,
    pub zone_name: &'a str,
    pub exported_at_utc: DateTime<Utc>,
    pub tool_version: &'a str,
    /// tracks の中で 0:00 にする曲の位置
    pub base_index: usize,
    /// base_index の曲の経過。0 でなければ、その曲の開始よりこの長さだけ前を 0:00 にする
    pub lead: TimeDelta,
    /// HTML のタイトル。None なら先頭の曲の現地日付から作る
    pub title: Option<&'a str>,
    /// 出力に入れる DJ 名
    pub dj_name: &'a str,
    /// 隠す列の id。None ならテンプレートの既定（mixliner:hidden）に従う
    pub hidden_columns: Option<&'a BTreeSet<String>>,
    /// ImagePath から data URI を作る関数。None ならアートワークを出さない
    pub artwork: Option<&'a ArtworkLoader<'a>>,
    /// キーの表記（alphanumeric / classic / raw）
    pub key_notation: &'a str,
    /// 列幅などの固定。None なら固定しない
    pub layout: Option<&'a Layout>,
    /// tracks の各曲の、履歴上の次の曲の created_at（tracks と同じ並び。次の曲が無ければ None）。
    /// JSON の end_utc に使う。None なら tracks の中の次の曲を使う
    pub next_created_at: Option<&'a [Option<DateTime<Utc>>]>,
}

impl<'a> ExportRequest<'a> {
    /// 必須の項目だけを渡す。残りは Python 版の既定値。
    pub fn new(
        tracks: &'a [PlayedTrack],
        played_time: PlayedTime,
        zone_name: &'a str,
        exported_at_utc: DateTime<Utc>,
        tool_version: &'a str,
    ) -> Self {
        ExportRequest {
            tracks,
            played_time,
            zone_name,
            exported_at_utc,
            tool_version,
            base_index: 0,
            lead: TimeDelta::zero(),
            title: None,
            dj_name: "",
            hidden_columns: None,
            artwork: None,
            key_notation: "raw",
            layout: None,
            next_created_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    pub text: String,
    /// 利用者に見せる警告（日本語）
    pub warnings: Vec<String>,
    pub file_name: String,
    /// Python 版と同じ名前（`utf-8`、`utf-8-sig`）
    pub encoding: &'static str,
}

impl ExportResult {
    /// ファイルに書くバイト列。`utf-8-sig` は先頭に BOM を付ける。
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.text.len() + 3);
        if self.encoding == "utf-8-sig" {
            bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        bytes.extend_from_slice(self.text.as_bytes());
        bytes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatSpec {
    pub id: &'static str,
    /// メニューに出す日本語の名前
    pub label: &'static str,
    pub extension: &'static str,
}

/// Python の ValueError に当たる。メッセージは Python 版と同じ日本語。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportError(pub String);

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExportError {}

/// 1 曲分の、開始時刻と基準からの経過秒。
#[derive(Debug, Clone)]
pub struct Entry<'a> {
    /// 1 始まり
    pub index: usize,
    pub track: &'a PlayedTrack,
    pub start_utc: DateTime<Utc>,
    pub offset_sec: f64,
}

pub fn validate(request: &ExportRequest) -> Result<(), ExportError> {
    if request.tracks.is_empty() {
        return Err(ExportError("出力する曲がありません".to_string()));
    }
    if request.base_index >= request.tracks.len() {
        return Err(ExportError("基準の曲の位置が範囲外です".to_string()));
    }
    Ok(())
}

pub fn build_entries<'a>(request: &ExportRequest<'a>) -> Result<Vec<Entry<'a>>, ExportError> {
    validate(request)?;
    let sec = request.played_time.seconds;
    let starts: Vec<DateTime<Utc>> = request
        .tracks
        .iter()
        .map(|t| start_time(t.created_at_utc, sec))
        .collect();
    let zero = starts[request.base_index] - request.lead;
    Ok(request
        .tracks
        .iter()
        .zip(starts)
        .enumerate()
        .map(|(i, (track, start_utc))| Entry {
            index: i + 1,
            track,
            start_utc,
            offset_sec: total_seconds(start_utc, zero),
        })
        .collect())
}

/// `(a - b).total_seconds()`。Python の timedelta と同じく、マイクロ秒の整数を 1e6 で割る。
fn total_seconds(a: DateTime<Utc>, b: DateTime<Utc>) -> f64 {
    let delta = a - b;
    match delta.num_microseconds() {
        Some(micro) => micro as f64 / 1e6,
        None => delta.num_milliseconds() as f64 / 1e3,
    }
}

/// 0:00 より前に始まった曲を除き、警告を返す。
pub fn split_negative(entries: Vec<Entry<'_>>) -> (Vec<Entry<'_>>, Vec<String>) {
    let total = entries.len();
    let kept: Vec<Entry<'_>> = entries
        .into_iter()
        .filter(|e| e.offset_sec >= 0.0)
        .collect();
    let dropped = total - kept.len();
    let mut warnings = Vec::new();
    if dropped > 0 {
        warnings.push(format!(
            "0:00 より前に始まった {dropped} 曲を除外しました。"
        ));
    }
    (kept, warnings)
}

/// Serato の履歴なら、時刻が実際より早いことの注意。YouTube と CUE の警告に足す。
pub fn load_time_warning(request: &ExportRequest) -> Option<String> {
    (request.played_time.source == PlayedTimeSource::SeratoLoad).then(|| {
        "Serato の履歴の時刻は、デッキに読み込んだ時刻です（実際より早いことがあります）。録音や動画と合わせて確かめてください。".to_string()
    })
}

/// 「経過時間 行」を 1 行ずつ並べる。1 時間以上があれば全行を H:MM:SS にする。
pub fn format_entries(entries: &[Entry], line_of: &dyn Fn(&PlayedTrack) -> String) -> String {
    let hours = entries.iter().any(|e| e.offset_sec >= 3600.0);
    entries
        .iter()
        .map(|e| {
            format!(
                "{} {}",
                format_offset(e.offset_sec, hours),
                line_of(e.track)
            )
        })
        .collect::<Vec<_>>()
        .join("\u{a}")
}

pub fn make_file_name(
    request: &ExportRequest,
    extension: &str,
    suffix: &str,
) -> Result<String, ExportError> {
    validate(request)?;
    let start = start_time(
        request.tracks[request.base_index].created_at_utc,
        request.played_time.seconds,
    );
    let stamp = to_local(start, request.zone_name).format("%Y%m%d-%H%M");
    Ok(format!("setlist-{stamp}{suffix}.{extension}"))
}

// ---- Python の数値の書式 ----

/// 最短の桁で表した値（桁は仮数の数字だけ、指数は d.ddd × 10^exp の exp）。x は 0 以上の有限値。
pub(crate) fn shortest_digits(x: f64) -> (String, i32) {
    let text = format!("{x:e}");
    let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
    (mantissa.replace('.', ""), exp.parse::<i32>().unwrap_or(0))
}

fn exponent_suffix(exp: i32) -> String {
    format!("e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
}

/// 非有限値の文字列（Python の repr と format で共通）
fn non_finite(x: f64) -> Option<&'static str> {
    if x.is_nan() {
        Some("nan")
    } else if x.is_infinite() {
        Some(if x > 0.0 { "inf" } else { "-inf" })
    } else {
        None
    }
}

/// Python の `repr(float)`（`str(float)` も同じ）。128.0、1e-05、174.5、1e+16 など。
pub fn py_float_repr(x: f64) -> String {
    if let Some(text) = non_finite(x) {
        return text.to_string();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    let (digits, exp) = shortest_digits(x.abs());
    let n = digits.len() as i32;
    // 値 = 0.DIGITS × 10^decpt
    let decpt = exp + 1;
    if decpt <= -4 || decpt > 16 {
        let mantissa = if n > 1 {
            format!("{}.{}", &digits[..1], &digits[1..])
        } else {
            digits.clone()
        };
        return format!("{sign}{mantissa}{}", exponent_suffix(decpt - 1));
    }
    if decpt <= 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-decpt) as usize));
    }
    if decpt >= n {
        return format!("{sign}{digits}{}.0", "0".repeat((decpt - n) as usize));
    }
    let split = decpt as usize;
    format!("{sign}{}.{}", &digits[..split], &digits[split..])
}

/// 小数点以下の末尾の 0 と、残った小数点を除く。
fn trim_fraction_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

/// Python の `format(x, "g")`（有効数字 6 桁）。128.0 は "128"、1e-05 は "1e-05"。
pub fn py_format_g(x: f64) -> String {
    if let Some(text) = non_finite(x) {
        return text.to_string();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0");
    }
    let sci = format!("{:.5e}", x.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if !(-4..6).contains(&exp) {
        return format!(
            "{sign}{}{}",
            trim_fraction_zeros(mantissa),
            exponent_suffix(exp)
        );
    }
    let fixed = format!("{:.*}", (5 - exp) as usize, x.abs());
    format!("{sign}{}", trim_fraction_zeros(&fixed))
}

/// Python の `round(x, 3)`。小数 3 桁で正しく丸めた 10 進の文字列に最も近い値を返す。
pub fn py_round3(x: f64) -> f64 {
    format!("{x:.3}").parse().unwrap_or(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_repr_matches_python() {
        // 期待値は Python の repr(float)
        let cases: &[(f64, &str)] = &[
            (128.0, "128.0"),
            (174.5, "174.5"),
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1e-05, "1e-05"),
            (0.0001, "0.0001"),
            (0.00012345, "0.00012345"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (1.5e16, "1.5e+16"),
            (123456789012345680.0, "1.2345678901234568e+17"),
            (0.1, "0.1"),
            (0.30000000000000004, "0.30000000000000004"),
            (1e22, "1e+22"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (-3600.5, "-3600.5"),
            (300.0, "300.0"),
            (121.49, "121.49"),
            (127.49999, "127.49999"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
        ];
        for (value, expected) in cases {
            assert_eq!(py_float_repr(*value), *expected, "{value:?}");
        }
    }

    #[test]
    fn format_g_matches_python() {
        // 期待値は Python の format(x, "g")
        let cases: &[(f64, &str)] = &[
            (128.0, "128"),
            (121.5, "121.5"),
            (121.49, "121.49"),
            (0.0, "0"),
            (-0.0, "-0"),
            (1e-05, "1e-05"),
            (0.0001, "0.0001"),
            (100000.0, "100000"),
            (1234567.0, "1.23457e+06"),
            (999999.5, "1e+06"),
            (123456.7, "123457"),
            (0.5, "0.5"),
            (174.123456789, "174.123"),
            (1e16, "1e+16"),
            (-7.25, "-7.25"),
            (f64::NAN, "nan"),
        ];
        for (value, expected) in cases {
            assert_eq!(py_format_g(*value), *expected, "{value:?}");
        }
    }

    #[test]
    fn round3_matches_python() {
        // 期待値は Python の round(x, 3)
        assert_eq!(py_round3(61.5), 61.5);
        assert_eq!(py_round3(0.0005), 0.001);
        assert_eq!(py_round3(0.0015), 0.002);
        assert_eq!(py_round3(2.0005), 2.001);
        assert!(py_round3(-0.000001).is_sign_negative());
        assert_eq!(py_float_repr(py_round3(-0.000001)), "-0.0");
        assert_eq!(py_float_repr(py_round3(1.2345)), "1.234");
        assert_eq!(py_float_repr(py_round3(-240.0)), "-240.0");
    }

    #[test]
    fn export_result_encode_adds_bom_only_for_utf8_sig() {
        let mut result = ExportResult {
            text: "あ".to_string(),
            warnings: Vec::new(),
            file_name: String::new(),
            encoding: "utf-8",
        };
        assert_eq!(result.encode(), "あ".as_bytes());
        result.encoding = "utf-8-sig";
        assert_eq!(
            result.encode(),
            [&[0xEF, 0xBB, 0xBF][..], "あ".as_bytes()].concat()
        );
    }
}
