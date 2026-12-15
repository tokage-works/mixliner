// リリースに使う値をまとめて求める（scripts/release-local.mjs と .github/workflows/release.yml で共通）。
// - 版と GitHub のリポジトリは src-tauri/Cargo.toml の version と repository から読む
//   （アプリの更新の取得元も repository の値を使う）。
// - CHANGELOG.md の「## <版>」の節を、Release の説明（vpk pack --releaseNotes）にする。節が無い・空なら止める。
//
// 使い方（プロジェクトのルートで）:
//   node scripts/release-info.mjs [--tag v0.3.0] [--repository <URL>] [--notes <書き出す先>]
//   --tag を渡すと、タグの版と Cargo.toml の版が一致しなければ止める。
//   --repository を渡すと、Cargo.toml の repository と一致しなければ止める（ワークフローのリポジトリと比べる）。
//   GITHUB_OUTPUT があれば version と repository をそこへ書く（GitHub Actions のステップの出力）。
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const root = join(dirname(fileURLToPath(import.meta.url)), "..");
// Velopack のパッケージ ID。インストール先は %LOCALAPPDATA%\<この名前>。
// アプリの名前（rekordbox-setlist-recorder）と同じにしない。%LOCALAPPDATA%\rekordbox-setlist-recorder は
// WebView2 の一時フォルダと開発用のビルド先に使っていて、アンインストールでフォルダごと消されるため。
export const PACK_ID = "RekordboxSetlistRecorder";
export const PACK_TITLE = "rekordbox Setlist Recorder";
// Windows の「設定」→「アプリ」に出る発行元。指定しないとパッケージ ID になる
export const PACK_AUTHORS = "tokage works";
export const MAIN_EXE = "rekordbox-setlist-recorder.exe";

function fail(message) {
  console.error(message);
  process.exit(1);
}

function lf(text) {
  return text.replace(/\r\n?/g, "\n");
}

// Cargo.toml の [package] の version と repository。
export function packageInfo() {
  const text = lf(readFileSync(join(root, "src-tauri", "Cargo.toml"), "utf8"));
  const start = text.indexOf("[package]");
  const rest = text.slice(start + "[package]".length);
  const next = rest.search(/^\[/m);
  const section = next === -1 ? rest : rest.slice(0, next);
  const value = (key) => section.match(new RegExp(`^${key}\\s*=\\s*"([^"]*)"`, "m"))?.[1];
  const version = value("version");
  const repository = value("repository");
  if (start === -1 || !version) fail("src-tauri/Cargo.toml に [package] の version がありません");
  if (!repository || !/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+$/.test(repository)) {
    fail("src-tauri/Cargo.toml の repository が https://github.com/<所有者>/<名前> の形ではありません");
  }
  // ルートの package.json の版は Cargo.toml と同じにする（版の定義元を Cargo.toml に寄せるため）
  const npmVersion = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;
  if (npmVersion !== version) {
    fail(`package.json の版 ${npmVersion} と src-tauri/Cargo.toml の版 ${version} が違います`);
  }
  return { version, repository };
}

// CHANGELOG.md の「## <版>」（「## 0.3.0 - 2026-11-25」など）の節の本文。
export function releaseNotes(version) {
  const lines = lf(readFileSync(join(root, "CHANGELOG.md"), "utf8")).split("\n");
  const heading = (line) => line.startsWith("## ");
  const index = lines.findIndex(
    (line) => heading(line) && (line === `## ${version}` || line.startsWith(`## ${version} `)),
  );
  if (index === -1) fail(`CHANGELOG.md に「## ${version}」の節がありません`);
  const end = lines.findIndex((line, i) => i > index && heading(line));
  const body = lines.slice(index + 1, end === -1 ? lines.length : end).join("\n").trim();
  if (body === "") fail(`CHANGELOG.md の「## ${version}」の節が空です`);
  return `${body}\n`;
}

function main() {
  const args = process.argv.slice(2);
  const option = (name) => {
    const at = args.indexOf(name);
    if (at === -1) return undefined;
    const value = args[at + 1];
    if (value === undefined) fail(`${name} の値がありません`);
    return value;
  };
  const { version, repository } = packageInfo();
  const tag = option("--tag");
  if (tag !== undefined && tag !== `v${version}`) {
    fail(`タグ ${tag} と src-tauri/Cargo.toml の版 ${version} が一致しません（タグは v${version} にする）`);
  }
  const expected = option("--repository");
  if (expected !== undefined && expected !== repository) {
    fail(`src-tauri/Cargo.toml の repository（${repository}）が ${expected} と違います`);
  }
  const notes = releaseNotes(version);
  const notesPath = option("--notes");
  if (notesPath) writeFileSync(notesPath, notes, "utf8");
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, `version=${version}\nrepository=${repository}\n`, "utf8");
  }
  console.log(`版 ${version}、リポジトリ ${repository}`);
}

// 直接実行したときだけ動かす（release-local.mjs から読み込んだときは関数だけを使う）
const self = fileURLToPath(import.meta.url).toLowerCase();
if (process.argv[1] && resolve(process.argv[1]).toLowerCase() === self) main();
