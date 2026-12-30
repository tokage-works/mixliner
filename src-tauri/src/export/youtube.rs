//! YouTube のタイムスタンプ（チャプター）。

use crate::export::common::{
    build_entries, format_entries, load_time_warning, make_file_name, split_negative, ExportError,
    ExportRequest, ExportResult,
};
use crate::model::{display_line, display_title};
use crate::timing::format_offset;

const MIN_CHAPTERS: usize = 3;
const MIN_GAP_SEC: f64 = 10.0;
/// 最初の曲が 0:00 より後に始まるときに、先頭に足す 0:00 の行の名前
const INTRO_TITLE: &str = "Intro";

pub fn render_youtube(request: &ExportRequest) -> Result<ExportResult, ExportError> {
    let (entries, mut warnings) = split_negative(build_entries(request)?);
    warnings.extend(load_time_warning(request));
    // 各行の（経過、名前）。チャプターの条件を確かめるのに使う
    let mut rows: Vec<(f64, String)> = entries
        .iter()
        .map(|e| (e.offset_sec, display_title(e.track)))
        .collect();
    // チャプターは 0:00 から始める決まりなので、最初の曲が後から始まるなら 0:00 の行を足す
    let mut intro = String::new();
    if let Some(first) = entries.first().filter(|e| e.offset_sec >= 1.0) {
        let hours = entries.iter().any(|e| e.offset_sec >= 3600.0);
        let zero = format_offset(0.0, hours);
        intro = format!("{zero} {INTRO_TITLE}\u{a}");
        warnings.push(format!(
            "最初の曲が {} からなので、先頭に「{zero} {INTRO_TITLE}」の行を足しました（YouTube のチャプターは 0:00 から始める決まりのため）。コメント欄に貼るときは、消してもかまいません。",
            format_offset(first.offset_sec, hours)
        ));
        rows.insert(0, (0.0, INTRO_TITLE.to_string()));
    }
    // チャプターの条件を確かめる（警告のみで止めない）
    if rows.len() < MIN_CHAPTERS {
        warnings.push(format!(
            "曲が {MIN_CHAPTERS} つ未満のため、チャプターとして認識されません。"
        ));
    }
    for (i, pair) in rows.windows(2).enumerate() {
        let ((prev, prev_title), (cur, cur_title)) = (&pair[0], &pair[1]);
        let n = i + 1;
        let gap = cur - prev;
        if gap < 0.0 {
            warnings.push(format!(
                "{} 行目「{cur_title}」が昇順になっていません。",
                n + 1
            ));
        } else if gap < MIN_GAP_SEC {
            warnings.push(format!(
                "{n} 行目「{prev_title}」は {} 秒未満（{gap:.1} 秒）のため、チャプターとして認識されません。",
                MIN_GAP_SEC as i64
            ));
        }
    }
    let text = if entries.is_empty() {
        String::new()
    } else {
        intro + &format_entries(&entries, &display_line) + "\u{a}"
    };
    Ok(ExportResult {
        text,
        warnings,
        file_name: make_file_name(request, "txt", "-youtube")?,
        encoding: "utf-8",
    })
}
