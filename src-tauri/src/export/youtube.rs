//! YouTube のタイムスタンプ（チャプター）。

use crate::export::common::{
    build_entries, format_entries, make_file_name, split_negative, ExportError, ExportRequest,
    ExportResult,
};
use crate::model::{display_line, display_title};

const MIN_CHAPTERS: usize = 3;
const MIN_GAP_SEC: f64 = 10.0;

pub fn render_youtube(request: &ExportRequest) -> Result<ExportResult, ExportError> {
    let (entries, mut warnings) = split_negative(build_entries(request)?);
    // チャプターの条件を確かめる（警告のみで止めない）
    if entries.first().is_some_and(|e| e.offset_sec >= 1.0) {
        warnings.push("先頭が 0:00 でないため、チャプターとして認識されません。".to_string());
    }
    if entries.len() < MIN_CHAPTERS {
        warnings.push(format!(
            "曲が {MIN_CHAPTERS} つ未満のため、チャプターとして認識されません。"
        ));
    }
    for (i, pair) in entries.windows(2).enumerate() {
        let (prev, cur) = (&pair[0], &pair[1]);
        let n = i + 1;
        let gap = cur.offset_sec - prev.offset_sec;
        if gap < 0.0 {
            warnings.push(format!(
                "{} 行目「{}」が昇順になっていません。",
                n + 1,
                display_title(cur.track)
            ));
        } else if gap < MIN_GAP_SEC {
            warnings.push(format!(
                "{n} 行目「{}」は {} 秒未満（{gap:.1} 秒）のため、チャプターとして認識されません。",
                display_title(prev.track),
                MIN_GAP_SEC as i64
            ));
        }
    }
    let text = if entries.is_empty() {
        String::new()
    } else {
        format_entries(&entries, &display_line) + "\u{a}"
    };
    Ok(ExportResult {
        text,
        warnings,
        file_name: make_file_name(request, "txt", "-youtube")?,
        encoding: "utf-8",
    })
}
