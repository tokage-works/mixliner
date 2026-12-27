//! 実行した PC の実際の環境を読む確認。ふだんは走らせない（`--ignored` を付けたときだけ）。
//! 読むだけで、鍵や候補の値は表示しない。
//!
//! 実行：`npm run test:rust -- --test real_env -- --ignored --nocapture`

use std::io::Write;

use mixliner_lib::rb::key::key_sources::is_key_format;
use mixliner_lib::rb::key::options_json::default_option_candidates;

/// rekordbox の設定（options.json と app.asar）から鍵の候補を作れるか。件数と形式だけを見る。
#[test]
#[ignore = "実行した PC の rekordbox の設定を読む"]
fn option_candidates_from_this_machine() {
    let candidates = default_option_candidates();
    let well_formed = candidates.iter().filter(|c| is_key_format(c)).count();
    let mut out = std::io::stderr();
    let _ = writeln!(
        out,
        "option candidates: {} (key format: {})",
        candidates.len(),
        well_formed
    );
}
