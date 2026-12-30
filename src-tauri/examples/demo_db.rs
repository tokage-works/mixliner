//! rekordbox のない環境で画面を確かめるための、平文のデモの DB を作る（開発用）。
//!
//! 使い方：demo_db <作るフォルダ>。フォルダに master.db と share、serato/master.sqlite（Serato の履歴）、virtualdj と ni（ファイル履歴）を作る。
//! 中身は試験の補助（tests/common/mod.rs）と同じ架空の DB に、アートワークつきの回を足したもの。
//! ふだんは `npm run dev:demo` から呼ぶ（scripts/dev-demo.mjs）。

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(dest) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("使い方: demo_db <作るフォルダ>");
        return ExitCode::from(2);
    };
    if dest.join("master.db").exists() {
        eprintln!("既に master.db があります。消してから作り直してください");
        return ExitCode::from(1);
    }
    let path = common::build_demo(&dest);
    common::build_traktor(&dest.join("ni"), "4.6.0", 10);
    common::build_virtualdj(&dest.join("virtualdj"));
    common::build_serato(&dest.join("serato"));
    eprintln!("デモの DB を作りました: {}", path.display());
    ExitCode::SUCCESS
}
