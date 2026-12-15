// vpk pack の呼び出し（scripts/release-local.mjs と scripts/dist-dev.mjs で共通）。
// vpk は .config/dotnet-tools.json で版を固定したローカルのツールを `dotnet vpk` で呼ぶ
// （アプリの velopack の crate と同じ版にする。グローバルの vpk はほかのアプリ用に別の版のことがある）。
// 初めての PC では `dotnet tool restore` で入れる。
import { spawnSync } from "node:child_process";
import { join } from "node:path";

import { MAIN_EXE, PACK_AUTHORS, PACK_ID, PACK_TITLE, root } from "./release-info.mjs";

// packDir の中身から outputDir に Setup、nupkg、releases.<channel>.json を作る。
// channel を渡すと別のチャンネルになる（既定は win）。失敗したら終了する。
export function vpkPack({ version, channel, packDir, outputDir, notesPath }) {
  // シェルを通さずに渡す（表示名の空白をそのまま 1 つの引数にする）
  const args = [
    "vpk",
    "pack",
    "--packId", PACK_ID,
    "--packVersion", version,
    "--packDir", packDir,
    "--mainExe", MAIN_EXE,
    "--packTitle", PACK_TITLE,
    "--packAuthors", PACK_AUTHORS,
    // 指定しないと x86 として作られる（exe は x64）
    "--runtime", "win-x64",
    // WebView2 のランタイムが無い PC では、Setup がインストールしてから本体を入れる
    "--framework", "webview2",
    "--icon", join(root, "resources", "app.ico"),
    "--releaseNotes", notesPath,
    "--outputDir", outputDir,
  ];
  if (channel) args.push("--channel", channel);
  const result = spawnSync("dotnet", args, { cwd: root, stdio: "inherit" });
  if (result.error) {
    console.error(`dotnet を起動できませんでした（${result.error.code ?? result.error.message}）`);
    process.exit(1);
  }
  if (result.status !== 0) process.exit(result.status ?? 1);
}
