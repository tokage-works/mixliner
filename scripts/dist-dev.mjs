// 開発用の更新元（dev-feed）に、今の作業ツリーのビルドを置く。GitHub の Releases は使わない。
// 別の PC のインストール版（dev-feed 付きでビルドしたもの）が、Dropbox 経由でこれを見て更新する。
//
// 1. 版：Cargo.toml の版の patch を 1 上げ、-dev.<UTC の日時> を付ける（例: 0.3.0 → 0.3.1-dev.20261204081450）。
// 2. dev-feed 付きで npm run build 相当を動かす（環境変数 APP_PACK_VERSION に版を渡す）。
// 3. dist/velopack-dev/ に vpk pack（チャンネル dev）で作る。
// 4. Dropbox の <フォルダ>\.rekordbox-setlist-recorder\releases に複写する。
// 5. --no-install が無ければ、動いているアプリを閉じて、この PC に Setup を入れる。
//
// 使い方（プロジェクトのルートで）: npm run dist:dev [-- --no-install]
import { spawnSync } from "node:child_process";
import {
  copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync,
} from "node:fs";
import { join } from "node:path";

import { MAIN_EXE, PACK_ID, packageInfo, root } from "./release-info.mjs";
import { vpkPack } from "./vpk-pack.mjs";

// Dropbox のフォルダの下の置き場。src-tauri/src/update.rs の DEV_FEED_DIR と同じ値にする
const FEED_DIR_NAME = ".rekordbox-setlist-recorder\\releases";
const CHANNEL = "dev";
const APP_PROCESS = "rekordbox-setlist-recorder.exe";

function fail(message) {
  console.error(message);
  process.exit(1);
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { cwd: root, stdio: "inherit", ...options });
  if (result.error) fail(`${command} を起動できませんでした（${result.error.code ?? result.error.message}）`);
  if (result.status !== 0) process.exit(result.status ?? 1);
}

// 0.3.0 → 0.3.1-dev.<UTC の YYYYMMDDHHMMSS>
function devVersion() {
  const { version } = packageInfo();
  if (version.includes("-")) fail(`版 ${version} に既に - があります。開発版の版は作れません。`);
  const parts = version.split(".");
  if (parts.length !== 3 || parts.some((p) => !/^\d+$/.test(p))) fail(`版 ${version} が x.y.z の形ではありません。`);
  const stamp = new Date().toISOString().replace(/\D/g, "").slice(0, 14);
  return `${parts[0]}.${parts[1]}.${Number(parts[2]) + 1}-dev.${stamp}`;
}

// Dropbox のフォルダ（info.json の personal.path、無ければ business.path）
function dropboxFolder() {
  const candidates = [process.env.LOCALAPPDATA, process.env.APPDATA]
    .filter(Boolean)
    .map((base) => join(base, "Dropbox", "info.json"));
  const file = candidates.find((path) => existsSync(path));
  if (!file) fail(`Dropbox の info.json がありません（${candidates.join("、")} を探しました）。Dropbox を入れてください。`);
  let info;
  try {
    info = JSON.parse(readFileSync(file, "utf8").replace(/^\uFEFF/, ""));
  } catch (error) {
    fail(`${file} を JSON として読めませんでした（${error.message}）`);
  }
  const folder = info?.personal?.path ?? info?.business?.path;
  if (!folder) fail(`${file} に personal.path も business.path もありません。`);
  return folder;
}

// 同期中の Dropbox が掴んでいると失敗することがあるので、少し間を置いて試し直す
async function retry(action) {
  for (let attempt = 0; ; attempt++) {
    try {
      return action();
    } catch (error) {
      if (!["EPERM", "EBUSY", "ENOTEMPTY"].includes(error.code) || attempt >= 10) throw error;
      await sleep(200);
    }
  }
}

function isProcessRunning() {
  const result = spawnSync("tasklist", ["/FI", `IMAGENAME eq ${APP_PROCESS}`], { encoding: "utf8" });
  return (result.stdout ?? "").toLowerCase().includes(APP_PROCESS);
}

async function closeApp() {
  // /F を付けない。WM_CLOSE で通常の終了処理を通すため。動いていなければ失敗するが無視する
  spawnSync("taskkill", ["/IM", APP_PROCESS], { stdio: "ignore" });
  for (let waited = 0; isProcessRunning(); waited += 500) {
    if (waited >= 30000) fail(`${APP_PROCESS} が 30 秒たっても終了しません。手で閉じてから --no-install なしでやり直してください。`);
    await sleep(500);
  }
}

async function main() {
  const noInstall = process.argv.slice(2).includes("--no-install");
  const version = devVersion();
  const feedDir = join(dropboxFolder(), FEED_DIR_NAME);
  console.log(`開発版 ${version} を作ります。`);

  // 1. ビルド（dev-feed 付き。版は exe に埋め込まれる）
  run("node", ["scripts/build-release.mjs", "--features", "dev-feed"], {
    env: { ...process.env, APP_PACK_VERSION: version },
  });
  const exe = join(root, "dist", MAIN_EXE);
  if (!existsSync(exe)) fail(`${exe} がありません。`);

  // 2. vpk pack（dist 配下なので丸ごと消してよい）
  const outputDir = join(root, "dist", "velopack-dev");
  const packDir = join(root, "dist", "velopack-dev-pack");
  const notesPath = join(root, "dist", "velopack-dev-notes.md");
  rmSync(outputDir, { recursive: true, force: true });
  rmSync(packDir, { recursive: true, force: true });
  mkdirSync(outputDir, { recursive: true });
  mkdirSync(packDir, { recursive: true });
  for (const [from, name] of [
    [exe, MAIN_EXE],
    [join(root, "LICENSE"), "LICENSE"],
    [join(root, "THIRD-PARTY-NOTICES.md"), "THIRD-PARTY-NOTICES.md"],
  ]) {
    copyFileSync(from, join(packDir, name));
  }
  // dev-feed 付きの exe を dist/ に残さない（release:local -- --no-build で配布物に入らないように）
  rmSync(exe, { force: true });
  writeFileSync(notesPath, `開発版 ${version}\n`, "utf8");
  vpkPack({ version, channel: CHANNEL, packDir, outputDir, notesPath });

  // 3. 置き場へ複写。フォルダは消さず（同期中の Dropbox が掴んでいることがある）、中身だけ消す
  mkdirSync(feedDir, { recursive: true });
  for (const name of readdirSync(feedDir)) {
    await retry(() => rmSync(join(feedDir, name), { recursive: true, force: true }));
  }
  // releases.*.json は最後に複写する。先に届くと、ほかの PC がまだ届いていないパッケージを取りに行くため
  const names = readdirSync(outputDir);
  const isIndex = (name) => /^releases\..*\.json$/.test(name);
  for (const name of [...names.filter((n) => !isIndex(n)), ...names.filter(isIndex)]) {
    await retry(() => copyFileSync(join(outputDir, name), join(feedDir, name)));
  }
  console.log(`${feedDir} に置きました。`);

  // 4. この PC に入れる
  const setupName = `${PACK_ID}-${CHANNEL}-Setup.exe`;
  if (!noInstall) {
    await closeApp();
    console.log(`${setupName} を実行します。`);
    run(join(outputDir, setupName), ["--silent"]);
  }

  console.log(`版: ${version}`);
  console.log(`置き場: ${feedDir}`);
  console.log(`ほかの PC では一度だけ ${join(feedDir, setupName)} を実行する。`);
}

await main();
