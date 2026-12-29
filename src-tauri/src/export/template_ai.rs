//! セトリのテンプレートを、AI（ChatGPT など）に作り変えてもらうための文と、返ってきた答えの読み取り。
//!
//! 純粋関数だけを置く。依頼文の決まった部分は resources/template-prompt.txt にあり、`[[名前]]` の所へ差し込む。
//! 依頼文に入れるのは、使う人の書いた文とテンプレートの HTML だけ（曲や履歴の情報は入れない）。

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::{Captures, Regex};

use super::html::{
    block_regex, meta_content, parse_template_meta, placeholder_regex, template_problem,
    COMMON_FIELDS, MAX_TEMPLATE_BYTES, ROW_FIELDS,
};
use crate::templates::normalize_newlines;

const PROMPT: &str = include_str!("../../../resources/template-prompt.txt");
/// 変えたいことを書かずに作ったときに入れる文。送る前に、AI の画面で書き足せる
const REQUEST_UNSET: &str = "（ここに、変えたいことを書いてください）";
/// 変えたいことの長さの上限（文字数）。超えた分は切る
pub const REQUEST_MAX: usize = 4000;

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    // 固定の正規表現なので、組み立てに失敗することはない
    cell.get_or_init(|| Regex::new(pattern).expect("固定の正規表現"))
}

/// 見出し（`mixliner:group`）の行を除く。残すと、作り変えたものが同梱のものと同じ見出しに混ざって探しにくい
fn without_group(template: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex(
        &RE,
        r#"(?i)[ \t]*<meta\s+name\s*=\s*["'](?:mixliner|rsr):group["'][^>]*>[ \t]*\n?"#,
    )
    .replace_all(template, "")
    .into_owned()
}

/// 中身に出てこない長さのバッククォートで囲む
fn fenced(text: &str) -> String {
    let mut fence = "```".to_string();
    while text.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}html\n{}\n{fence}", text.trim_end())
}

fn field_list(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(name, meaning)| format!("- {{{{{name}}}}}：{meaning}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// テンプレートと、変えたいことから、AI に渡す依頼文を作る。
pub fn template_prompt(template: &str, request: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let request: String = normalize_newlines(request)
        .trim()
        .chars()
        .take(REQUEST_MAX)
        .collect();
    // 1 回の走査で差し込む（差し込んだ文の中の [[名前]] は置き換えない）
    regex(&RE, r"\[\[([A-Z_]+)\]\]")
        .replace_all(&normalize_newlines(PROMPT), |caps: &Captures| {
            match &caps[1] {
                "REQUEST" if request.is_empty() => REQUEST_UNSET.to_string(),
                "REQUEST" => request.clone(),
                "COMMON_FIELDS" => field_list(COMMON_FIELDS),
                "ROW_FIELDS" => field_list(ROW_FIELDS),
                "TEMPLATE" => fenced(&without_group(template)),
                _ => caps[0].to_string(),
            }
        })
        .into_owned()
}

/// HTML を手で直す人に渡す、テンプレートの書き方。依頼文の「仕組み」から名前の一覧までをそのまま使う
pub fn writing_guide() -> String {
    let prompt = normalize_newlines(PROMPT);
    let start = prompt.find(GUIDE_HEADING).unwrap_or_default();
    let end = prompt
        .rfind(&format!("# {TEMPLATE_HEADING}"))
        .unwrap_or(prompt.len());
    let rules = prompt[start..end]
        .replace("[[COMMON_FIELDS]]", &field_list(COMMON_FIELDS))
        .replace("[[ROW_FIELDS]]", &field_list(ROW_FIELDS));
    format!(
        "Mixliner のテンプレートの書き方\n\n\
         このフォルダの .html をエディターで直して保存すると、「テンプレートの管理」の見本に反映されます。\n\
         文字コードは UTF-8 で保存してください。\n\
         （このファイルは Mixliner が書き直すことがあります）\n\n{}\n",
        rules.trim_end()
    )
}

/// ``` で囲まれた部分。閉じていなければ最後まで
fn code_blocks(text: &str) -> Vec<String> {
    let ticks = |line: &str| line.chars().take_while(|c| *c == '`').count();
    let mut blocks = Vec::new();
    // 開いているブロックの、バッククォートの数と中身
    let mut open: Option<(usize, Vec<&str>)> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        let count = ticks(trimmed);
        open = match open {
            None if count >= 3 => Some((count, Vec::new())),
            None => None,
            Some((size, lines)) if count >= size && trimmed.len() == count => {
                blocks.push(lines.join("\n"));
                None
            }
            Some((size, mut lines)) => {
                lines.push(line);
                Some((size, lines))
            }
        };
    }
    if let Some((_, lines)) = open {
        blocks.push(lines.join("\n"));
    }
    blocks
}

fn html_start() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex(&RE, r"(?i)<!doctype\s+html|<html[\s>]")
}

fn html_end() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    regex(&RE, r"(?i)</html\s*>")
}

/// 依頼文の中の、書き方の説明が始まる見出し
const GUIDE_HEADING: &str = "# テンプレートの仕組み";
/// 依頼文の中の、元のテンプレートの見出し
const TEMPLATE_HEADING: &str = "元にするテンプレート";

/// 貼られた文に依頼文が入っていれば、その後ろだけを返す（会話の全体を貼ったとき、依頼文の中の
/// 元のテンプレートを答えと取り違えないため）。入っていなければ None
fn after_prompt(answer: &str) -> Option<&str> {
    let first_line = PROMPT.lines().next()?.trim();
    let mut rest = &answer[answer.rfind(first_line)?..];
    // 見出しまで進む（変えたいことに <!--tracks--> や </html> と書いてあることもあるため）
    loop {
        let (line, after) = rest.split_once('\n')?;
        rest = after;
        if line.trim_start_matches('#').trim() == TEMPLATE_HEADING {
            break;
        }
    }
    // 依頼文は、元のテンプレートの HTML で終わる
    let template = block_regex().find(rest)?.end();
    let rest = html_end()
        .find(&rest[template..])
        .map_or("", |end| &rest[template + end.end()..]);
    // 閉じるほうの ``` を、答えのコードブロックの始まりと取り違えない
    Some(rest.trim_start().trim_start_matches('`'))
}

/// 貼られたのが依頼文だけ（AI の答えが無い）か
pub fn is_only_prompt(answer: &str) -> bool {
    after_prompt(&normalize_newlines(answer)).is_some_and(|rest| !block_regex().is_match(rest))
}

/// 終わりまでそろったテンプレートのうち、最後のもの。説明の文に <!DOCTYPE html>、</html>、<!--tracks--> と
/// 書いてあっても取り違えないよう、始まりの候補ごとに、次の候補の手前までで確かめる。
/// 最後を選ぶのは、会話の全体を貼ったとき、直してもらった後の答えを使うため
fn last_complete(text: &str) -> Option<&str> {
    static START: OnceLock<Regex> = OnceLock::new();
    let starts: Vec<usize> = regex(
        &START,
        r"(?is)<!doctype\s+html[^>]*>(?:\s|<!--.*?-->)*<html[\s>]|<!doctype\s+html|<html[\s>]",
    )
    .find_iter(text)
    .map(|found| found.start())
    .collect();
    starts.iter().enumerate().rev().find_map(|(index, start)| {
        let end = starts.get(index + 1).copied().unwrap_or(text.len());
        let part = &text[*start..end];
        let block = block_regex().find(part)?.end();
        let close = html_end().find(&part[block..])?.end();
        let html = &part[..block + close];
        template_problem(html).is_none().then_some(html)
    })
}

/// 途中で切れた答えや、一部だけの答えから、テンプレートらしい所を取り出す
fn partial(answer: &str) -> String {
    // 曲の繰り返しを含むコードブロックのうち、いちばん長いもの（変えた所だけの抜粋も並ぶことがあるため）
    let block = code_blocks(answer)
        .into_iter()
        .filter(|block| block_regex().is_match(block))
        .max_by_key(String::len);
    let text = block.as_deref().unwrap_or(answer);
    if html_start().find(text).is_none() && !block_regex().is_match(text) {
        return String::new();
    }
    let start = html_start().find(text).map_or(0, |found| found.start());
    text[start..].to_string()
}

/// AI の答え（説明の文やコードブロックが混ざっていてもよい）から、テンプレートの HTML を取り出す。
/// 改行は LF にそろえ、最後に改行を 1 つ付ける。HTML が無ければ空。
pub fn extract_template(answer: &str) -> String {
    let answer = normalize_newlines(answer.trim_start_matches('\u{feff}'));
    let answer = after_prompt(&answer).unwrap_or(&answer);
    let html = last_complete(answer).map_or_else(|| partial(answer), str::to_string);
    let html = html.trim();
    if html.is_empty() {
        String::new()
    } else {
        format!("{html}\n")
    }
}

/// テンプレートを確かめた結果
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TemplateReview {
    /// 使えない理由。使えるなら None
    pub problem: Option<String>,
    /// 使えるが、思ったとおりに出ないかもしれない点
    pub warnings: Vec<String>,
}

fn placeholders(text: &str) -> BTreeSet<String> {
    placeholder_regex()
        .captures_iter(text)
        .map(|caps| caps[1].to_string())
        .collect()
}

fn name_list(names: &[&String]) -> String {
    names
        .iter()
        .map(|name| format!("{{{{{name}}}}}"))
        .collect::<Vec<_>>()
        .join("、")
}

/// 取り込む前に確かめる。文は、使う人に見せるほか、AI に直してもらう文にも入れる。
pub fn review_template(text: &str) -> TemplateReview {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static REMOTE: OnceLock<Regex> = OnceLock::new();
    static ODD: OnceLock<Regex> = OnceLock::new();
    let stop = |problem: String| TemplateReview {
        problem: Some(problem),
        warnings: Vec::new(),
    };
    if html_start().find(text).is_none() && !block_regex().is_match(text) {
        return stop("テンプレートの HTML が、答えの中に見つかりません".to_string());
    }
    if text.len() as u64 > MAX_TEMPLATE_BYTES {
        return stop("大きすぎます（1 MiB まで）".to_string());
    }
    if let Some(problem) = template_problem(text) {
        return stop(problem);
    }
    let mut warnings = Vec::new();
    if html_start().find(text).is_none() || !html_end().is_match(text) {
        warnings.push(
            "HTML の全体がそろっていません（<!DOCTYPE html> から </html> まで必要です）"
                .to_string(),
        );
    }
    let row = block_regex()
        .captures(text)
        .and_then(|caps| caps.get(1))
        .map_or("", |found| found.as_str());
    let outer = block_regex().replace_all(text, "");
    let row_names = placeholders(row);
    let outer_names = placeholders(&outer);
    if !row_names.contains("title") && !row_names.contains("line") {
        warnings.push("曲の繰り返しの中に、曲名（{{title}} か {{line}}）がありません".to_string());
    }
    let common = |name: &str| COMMON_FIELDS.iter().any(|(known, _)| *known == name);
    let per_track = |name: &str| ROW_FIELDS.iter().any(|(known, _)| *known == name);
    let unknown: Vec<&String> = row_names
        .union(&outer_names)
        .filter(|name| !common(name) && !per_track(name))
        .collect();
    if !unknown.is_empty() {
        warnings.push(format!(
            "使えない名前があります（空になります）：{}",
            name_list(&unknown)
        ));
    }
    let odd: BTreeSet<&str> = regex(&ODD, r"\{\{[^{}\n]*\}\}")
        .find_iter(text)
        .map(|found| found.as_str())
        .filter(|found| !placeholder_regex().is_match(found))
        .collect();
    if !odd.is_empty() {
        warnings.push(format!(
            "使えない書き方があります（そのまま文字で出ます）：{}",
            odd.into_iter().take(5).collect::<Vec<_>>().join("、")
        ));
    }
    let misplaced: Vec<&String> = outer_names
        .iter()
        .filter(|name| !common(name) && per_track(name))
        .collect();
    if !misplaced.is_empty() {
        warnings.push(format!(
            "曲の繰り返しの外では使えない名前があります（空になります）：{}",
            name_list(&misplaced)
        ));
    }
    let script = regex(&SCRIPT, r"(?i)<script[\s>]");
    if script.is_match(text) {
        warnings.push("JavaScript が入っています（動きません）".to_string());
    }
    // <a href> は読み込みではないので見ない
    let remote = regex(
        &REMOTE,
        r#"(?i)\bsrc(?:set)?\s*=\s*["']?\s*(?:https?:)?//|<link\b[^>]*\bhref|\burl\(\s*["']?\s*(?:https?:)?//|@import\b"#,
    );
    if remote.is_match(text) {
        warnings.push(
            "外部のファイル（Web フォントや画像の URL など）を使っています（読み込まれません）"
                .to_string(),
        );
    }
    if meta_content(text, "width").is_none() {
        warnings.push(
            "画像の幅の指定（<meta name=\"mixliner:width\">）がありません（1080px として扱います）"
                .to_string(),
        );
    }
    let missing: Vec<String> = parse_template_meta(text)
        .columns
        .into_iter()
        .filter(|(id, _)| {
            !text.contains(&format!("data-col=\"{id}\""))
                && !text.contains(&format!("data-col='{id}'"))
        })
        .map(|(id, label)| format!("{label}（{id}）"))
        .collect();
    if !missing.is_empty() {
        warnings.push(format!(
            "切り替えても変わらない項目があります（data-col を付けた要素がありません）：{}",
            missing.join("、")
        ));
    }
    TemplateReview {
        problem: None,
        warnings,
    }
}

/// 確かめて見つかった点を、AI に直してもらう文。同じ会話に続けて送る。何も無ければ None
pub fn fix_prompt(review: &TemplateReview) -> Option<String> {
    let points: Vec<String> = review
        .problem
        .iter()
        .chain(&review.warnings)
        .map(|point| format!("- {point}"))
        .collect();
    if points.is_empty() {
        return None;
    }
    Some(format!(
        "返してもらったテンプレートを Mixliner に取り込もうとしたら、次の点が見つかりました。\n\n{}\n\n\
         最初に伝えた決まりに合わせて直し、変えた後の HTML の全体（<!DOCTYPE html> から </html> まで）を、\
         省略せずに 1 つのコードブロックで返してください。\n",
        points.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::bundled;

    const SMALL: &str =
        "<!DOCTYPE html>\n<html><head><meta name=\"mixliner:width\" content=\"720\"></head>\n\
                         <body><!--tracks--><p>{{title}}</p><!--/tracks--></body></html>\n";

    #[test]
    fn prompt_has_the_request_the_fields_and_the_template() {
        let template = SMALL.replace(
            "<head>",
            "<head>\n<meta name=\"mixliner:group\" content=\"基本\">\n",
        );
        let prompt = template_prompt(&template, "  色を青に\r\n大きく [[TEMPLATE]] ");
        assert!(prompt.contains("# 変えたいこと\n\n色を青に\n大きく [[TEMPLATE]]\n"));
        assert!(!prompt.contains("mixliner:group"));
        assert!(!prompt.contains(REQUEST_UNSET));
        for (name, _) in COMMON_FIELDS.iter().chain(ROW_FIELDS) {
            assert!(
                prompt.contains(&format!("- {{{{{name}}}}}：")),
                "{name} がない"
            );
        }
        // 使う人の文の中の 1 つのほかに、差し込み忘れがない
        assert_eq!(prompt.matches("[[").count(), 1);
        // 依頼文の中のテンプレートは、そのまま取り出せる
        assert_eq!(
            code_blocks(&prompt),
            [without_group(&template).trim_end().to_string()]
        );
    }

    #[test]
    fn writing_guide_has_the_rules_and_every_field() {
        let guide = writing_guide();
        assert!(guide.contains("\n# テンプレートの仕組み\n") && guide.contains("\n# 守ること\n"));
        for (name, _) in COMMON_FIELDS.iter().chain(ROW_FIELDS) {
            assert!(
                guide.contains(&format!("- {{{{{name}}}}}：")),
                "{name} がない"
            );
        }
        // AI への頼み方と、差し込み忘れが混ざらない
        for word in [
            "[[",
            "変えたいこと",
            "コードブロック",
            "元にするテンプレート",
        ] {
            assert!(!guide.contains(word), "{word}");
        }
    }

    #[test]
    fn the_prompt_itself_is_not_taken_for_an_answer() {
        let prompt = template_prompt(SMALL, "青く");
        assert!(is_only_prompt(&prompt));
        assert!(is_only_prompt(&prompt.replace('\n', "\r\n")));
        assert_eq!(extract_template(&prompt), "");
        assert!(!is_only_prompt(SMALL));
        // 変えたいことに目印を書いても、依頼文の終わりを取り違えない
        let tricky = template_prompt(
            SMALL,
            "<!--tracks--> と <!--/tracks--> の間に BPM を。</html>",
        );
        assert!(is_only_prompt(&tricky));
        // 会話の全体を貼ったときは、依頼文の後ろの答えを読む（画面の写しにはコードブロックの記号が残らない）
        let answer = SMALL.replace("720", "800");
        let talk = format!(
            "あなた:\n{prompt}\nChatGPT:\n<!DOCTYPE html> から全部返します。\nhtml\nコピーする\n{answer}\n以上です。"
        );
        assert!(!is_only_prompt(&talk));
        assert_eq!(extract_template(&talk), answer);
    }

    #[test]
    fn an_answer_without_html_says_so() {
        for answer in ["", "すみません、できません。", "p { color: red; }"] {
            let review = review_template(&extract_template(answer));
            assert!(review.problem.unwrap().contains("見つかりません"));
        }
    }

    #[test]
    fn empty_request_leaves_a_place_to_write() {
        assert!(template_prompt(SMALL, " \n").contains(REQUEST_UNSET));
        let long = "あ".repeat(REQUEST_MAX + 10);
        assert_eq!(
            template_prompt(SMALL, &long).matches('あ').count(),
            REQUEST_MAX + template_prompt(SMALL, "x").matches('あ').count()
        );
    }

    #[test]
    fn every_bundled_template_makes_a_prompt_and_passes_the_review() {
        for (name, text) in bundled() {
            assert_eq!(
                review_template(&text),
                TemplateReview::default(),
                "{name} に指摘がある"
            );
            let prompt = template_prompt(&text, "色を変える");
            assert_eq!(
                code_blocks(&prompt),
                [without_group(&text).trim_end().to_string()],
                "{name}"
            );
            assert!(!prompt.contains("mixliner:group"), "{name}");
            assert!(is_only_prompt(&prompt), "{name}");
            // 会話の全体を貼っても、答えのほうを読む
            let answer = without_group(&text).replace("<body", "<body data-new");
            let talk = format!("{prompt}\n\n直しました。\n\n```html\n{answer}\n```\n");
            assert_eq!(extract_template(&talk).trim(), answer.trim(), "{name}");
        }
    }

    #[test]
    fn template_is_extracted_from_an_answer() {
        let answers = [
            SMALL.to_string(),
            format!("\u{feff}{SMALL}"),
            format!("直しました。\n\n```html\n{SMALL}```\n\nポイント：\n- 青にしました"),
            format!(
                "直しました。\r\n\r\n```html\r\n{}```\r\n",
                SMALL.replace('\n', "\r\n")
            ),
            // 閉じ忘れ
            format!("```html\n{SMALL}"),
            // コードブロックの記号が落ちた写し方
            format!("html\nコードをコピーする\n{SMALL}ほかに変えたい所はありますか？"),
            // 抜粋が先に並ぶ
            format!(
                "```html\n<!--tracks--><b>x</b><!--/tracks-->\n```\n全体：\n````html\n{SMALL}````"
            ),
            format!("```css\nbody {{ color: red; }}\n```\n```\n{SMALL}\n```"),
            format!("~~~html\n{SMALL}~~~"),
            // 説明の文に目印や <!DOCTYPE html> が出てくる（コードブロックの記号は落ちている）
            format!("<!--tracks--> の中に BPM を足しました。\nhtml\n{SMALL}以上です。"),
            format!("<!--tracks--> と <!--/tracks--> の間を直しました。\n{SMALL}"),
            format!("{SMALL}\n<!DOCTYPE html> から </html> まで省略せずに返しました。"),
            format!("{SMALL}\n<!--tracks--> と <!--/tracks--> は 1 組のままです。</html>"),
            // 直してもらう前の答えも残っている
            format!(
                "```html\n{}```\n直してください\n```html\n{SMALL}```",
                SMALL.replace("<body>", "<body><script>let a = 1;</script>")
            ),
            format!("{}直してください\n{SMALL}", SMALL.replace("720", "1080")),
        ];
        for answer in answers {
            assert_eq!(extract_template(&answer), SMALL, "{answer}");
        }
        assert_eq!(extract_template("  \n"), "");
        assert_eq!(extract_template("わかりました"), "");
        // 途中で切れた答えは、確かめて知らせるために残す
        let cut = SMALL.replace("</body></html>\n", "");
        assert_eq!(
            extract_template(&format!("```html\n{cut}")),
            format!("{cut}\n")
        );
    }

    #[test]
    fn review_stops_on_unusable_text() {
        for text in ["", "わかりました\n", "<html></html>"] {
            assert!(review_template(text).problem.is_some(), "{text}");
        }
        let big = SMALL.replace("<body>", &format!("<body>{}", " ".repeat(1024 * 1024)));
        assert!(review_template(&big).problem.unwrap().contains("1 MiB"));
    }

    #[test]
    fn review_points_out_what_will_not_show() {
        assert_eq!(review_template(SMALL), TemplateReview::default());
        let cases = [
            (SMALL.replace("</html>", ""), "全体がそろって"),
            (SMALL.replace("{{title}}", "{{artist}}"), "曲名"),
            (SMALL.replace("{{title}}", "{{title}}{{song}}"), "{{song}}"),
            (SMALL.replace("<body>", "<body>{{artist}}"), "{{artist}}"),
            (
                SMALL.replace("{{title}}", "{{title}}{{#if artist}}"),
                "{{#if artist}}",
            ),
            (SMALL.replace("{{title}}", "{{title}}{{曲名}}"), "{{曲名}}"),
            (
                SMALL.replace("<body>", "<body><script>1</script>"),
                "JavaScript",
            ),
            (
                SMALL.replace("<body>", "<body><img src=\"//example.com/a.png\">"),
                "外部のファイル",
            ),
            (
                SMALL.replace("<head>", "<head><style>@import 'a.css';</style>"),
                "外部のファイル",
            ),
            (SMALL.replace("mixliner:width", "width"), "画像の幅"),
            (
                SMALL.replace(
                    "<head>",
                    "<head><meta name=\"mixliner:columns\" content=\"bpm=BPM\">",
                ),
                "BPM（bpm）",
            ),
        ];
        for (text, expected) in cases {
            let review = review_template(&text);
            assert_eq!(review.problem, None, "{text}");
            assert_eq!(review.warnings.len(), 1, "{text}: {:?}", review.warnings);
            assert!(review.warnings[0].contains(expected), "{:?}", review);
        }
        // リンクと SVG の名前空間は読み込みではない
        let fine = SMALL.replace(
            "<body>",
            "<body><a href='https://example.com'>x</a><svg xmlns='http://www.w3.org/2000/svg'></svg>",
        );
        assert_eq!(review_template(&fine), TemplateReview::default());
    }

    #[test]
    fn fix_prompt_lists_every_point() {
        assert_eq!(fix_prompt(&TemplateReview::default()), None);
        let review = TemplateReview {
            problem: Some("あ".to_string()),
            warnings: vec!["い".to_string()],
        };
        let text = fix_prompt(&review).unwrap();
        assert!(text.contains("- あ\n- い\n"));
        assert!(text.contains("省略せずに"));
    }
}
