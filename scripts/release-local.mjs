// 配布物（Velopack の Setup、ポータブル版の zip、更新用の nupkg、releases.win.json）を dist/velopack/ に作る。
// アップロードはしない（GitHub の Releases へは .github/workflows/release.yml が上げる）。
//
// 1. npm run build で配布用の exe を作る（--no-build なら、dist/ にある exe をそのまま使う）。
// 2. exe、LICENSE、THIRD-PARTY-NOTICES.md を dist/velopack-pack/ に集める。
// 3. vpk pack で dist/velopack/ に作る。リリースの説明は CHANGELOG.md の「## <版>」の節。
//
// vpk（dotnet tool install -g vpk）は PATH から呼ぶ。版はリリースのワークフローと Cargo.toml の velopack にそろえる。
// 使い方（プロジェクトのルートで）: npm run release:local [-- --no-build]
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { MAIN_EXE, PACK_ID, PACK_TITLE, packageInfo, releaseNotes, root } from "./release-info.mjs";

const dist = join(root, "dist");
const outputDir = join(dist, "velopack");
const packDir = join(dist, "velopack-pack");
const notesPath = join(dist, "velopack-notes.md");

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { cwd: root, stdio: "inherit", ...options });
  if (result.error) {
    console.error(`${command} を起動できませんでした（${result.error.code ?? result.error.message}）`);
    process.exit(1);
  }
  if (result.status !== 0) process.exit(result.status ?? 1);
}

const { version } = packageInfo();
const notes = releaseNotes(version);

// vpk pack は、出力先に同じ版があると止まる。ビルドの前に知らせる
const fullPackage = `${PACK_ID}-${version}-full.nupkg`;
if (existsSync(join(outputDir, fullPackage))) {
  console.error(
    `dist/velopack に ${version} が既にあります（${fullPackage}）。作り直すなら、dist/velopack を消してから実行してください。`,
  );
  process.exit(1);
}

if (!process.argv.includes("--no-build")) {
  run("npm run build", [], { shell: true });
}

const exe = join(dist, MAIN_EXE);
if (!existsSync(exe)) {
  console.error(`${exe} がありません。先に npm run build を実行してください。`);
  process.exit(1);
}
rmSync(packDir, { recursive: true, force: true });
mkdirSync(packDir, { recursive: true });
for (const [from, name] of [
  [exe, MAIN_EXE],
  [join(root, "LICENSE"), "LICENSE"],
  [join(root, "THIRD-PARTY-NOTICES.md"), "THIRD-PARTY-NOTICES.md"],
]) {
  copyFileSync(from, join(packDir, name));
}
writeFileSync(notesPath, notes, "utf8");
mkdirSync(outputDir, { recursive: true });

// シェルを通さずに渡す（表示名の空白をそのまま 1 つの引数にする）
run("vpk", [
  "pack",
  "--packId", PACK_ID,
  "--packVersion", version,
  "--packDir", packDir,
  "--mainExe", MAIN_EXE,
  "--packTitle", PACK_TITLE,
  // 指定しないと x86 として作られる（exe は x64）
  "--runtime", "win-x64",
  "--icon", join(root, "resources", "app.ico"),
  "--releaseNotes", notesPath,
  "--outputDir", outputDir,
]);

console.log(`dist/velopack に ${version} を作りました。`);
for (const name of readdirSync(outputDir).sort()) {
  const megabytes = (statSync(join(outputDir, name)).size / 1024 / 1024).toFixed(1);
  console.log(`  ${name}（${megabytes} MB）`);
}
