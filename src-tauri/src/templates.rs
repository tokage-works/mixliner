//! 同梱のテンプレート。exe に埋め込む（一覧は build.rs が templates/setlist/*.html から作る）。
//!
//! Python 版は exe に同梱したフォルダから読んでいた（runtime.templates_dir）。Tauri 版は 1 つの exe に
//! 展開なしで入れるため、ビルド時に埋め込む。

include!(concat!(env!("OUT_DIR"), "/bundled_templates.rs"));

const CR: char = '\u{D}';
const LF: char = '\u{A}';

/// 改行を LF にそろえる。Python の read_text（改行の自動変換）と同じ結果にするため。
/// 作業ツリーのテンプレートは git の設定で CRLF になることがあり、そろえないと出力が環境で変わる。
pub fn normalize_newlines(text: &str) -> String {
    if !text.contains(CR) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == CR {
            if chars.peek() == Some(&LF) {
                chars.next();
            }
            out.push(LF);
        } else {
            out.push(c);
        }
    }
    out
}

/// 同梱のテンプレート（名前, 中身）。名前の順。改行は LF にそろえてある。
pub fn bundled() -> Vec<(&'static str, String)> {
    BUNDLED_TEMPLATES
        .iter()
        .map(|(name, text)| (*name, normalize_newlines(text)))
        .collect()
}

/// 同梱のランキングのテンプレート（名前, 中身）。名前の順。改行は LF にそろえてある。
/// ユーザーのフォルダのものは受けない。
pub fn bundled_ranking() -> Vec<(&'static str, String)> {
    BUNDLED_RANKING_TEMPLATES
        .iter()
        .map(|(name, text)| (*name, normalize_newlines(text)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_templates_include_the_shipped_ones() {
        let names: Vec<&str> = bundled().iter().map(|(name, _)| *name).collect();
        for expected in [
            "anison-endroll",
            "anison-karaoke",
            "anison-oshinagaki",
            "anison-penlight",
            "anison-voiceroll",
            "cassette",
            "citypop-16color",
            "citypop-carstereo",
            "citypop-fmguide",
            "citypop-highway",
            "citypop-obi",
            "citypop-poolside",
            "default",
            "dnb-camo",
            "dnb-liquid",
            "dnb-pirate",
            "dnb-sampler",
            "dnb-soundsystem",
            "dnb-tapepack",
            "emo-dark",
            "emo-light",
            "flyer",
            "hard-hazard",
            "hard-result",
            "hard-stringart",
            "hard-tracker",
            "hard-tracksuit",
            "hard-y2k",
            "harmonic",
            "hiphop-bodega",
            "hiphop-cdr",
            "hiphop-nametag",
            "hiphop-rhymebook",
            "hiphop-scoreboard",
            "hiphop-subway",
            "house-crate",
            "house-mirrorball",
            "house-piano",
            "house-soulstripe",
            "house-whitelabel",
            "kawaii-magical",
            "kawaii-profile",
            "kawaii-sticker",
            "liner",
            "playlist",
            "receipt",
            "rekordbox",
            "swing-dancecard",
            "swing-deco",
            "swing-marquee",
            "swing-playbill",
            "swing-shellac",
            "swing-speakeasy",
            "techno-blueprint",
            "techno-concrete",
            "techno-departures",
            "techno-grid",
            "techno-scope",
            "techno-steps",
        ] {
            assert!(names.contains(&expected), "{expected} がない");
        }
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn bundled_ranking_templates_include_the_shipped_ones() {
        let names: Vec<String> = bundled_ranking()
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        assert_eq!(names, ["chart", "kawaii", "podium", "swing"]);
        for (name, text) in bundled_ranking() {
            assert!(!text.contains(CR), "{name} に CR が残っている");
            assert_eq!(crate::export::html::template_problem(&text), None, "{name}");
        }
    }

    #[test]
    fn bundled_templates_have_lf_only_and_pass_the_format_check() {
        for (name, text) in bundled() {
            assert!(!text.contains(CR), "{name} に CR が残っている");
            assert_eq!(crate::export::html::template_problem(&text), None, "{name}");
        }
    }

    #[test]
    fn newlines_are_normalized_like_python_read_text() {
        let input: String = ['a', CR, LF, 'b', CR, 'c', LF, 'd'].iter().collect();
        let expected: String = ['a', LF, 'b', LF, 'c', LF, 'd'].iter().collect();
        assert_eq!(normalize_newlines(&input), expected);
        assert_eq!(normalize_newlines("plain"), "plain");
    }
}
