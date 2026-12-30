// rekordbox のない環境で、デモの DB を読む debug 版を起動する（npm run dev:demo）。
// 1. %LOCALAPPDATA%\<name>\demo\db に、平文のデモの DB を作り直す（src-tauri/examples/demo_db.rs）。
// 2. 開発用の環境変数（MIXLINER_DEV_*）でその DB と、デモ用の設定の保存先を指定して起動する。
//    設定（demo\userdata）は残すので、テンプレートや列幅の保存も確かめられる。--reset で消してから起動する。
// 実際の各 DJ ソフトのフォルダ、設定、鍵には触れない。
// 使い方（プロジェクトのルートで）: node scripts/dev-demo.mjs [--reset]
import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { basename, join } from "node:path";

function projectName() {
  try {
    const name = JSON.parse(readFileSync("package.json", "utf8")).name;
    if (typeof name === "string" && name !== "") return name.replace(/[^\w.-]+/g, "-");
  } catch {
    // package.json がなければフォルダ名を使う。
  }
  return basename(process.cwd());
}

const args = process.argv.slice(2);
const unknown = args.filter((arg) => arg !== "--reset");
if (unknown.length > 0) {
  console.error("使い方: node scripts/dev-demo.mjs [--reset]");
  process.exit(2);
}

const base = join(process.env.LOCALAPPDATA ?? join(homedir(), ".cache"), projectName(), "demo");
const dbDir = join(base, "db");
const userData = join(base, "userdata");

// with-target.mjs を通して cargo を動かす（ビルド先をクラウド同期の外にする）。
function cargo(cargoArgs, env = process.env) {
  const result = spawnSync(
    process.execPath,
    ["scripts/with-target.mjs", "cargo", ...cargoArgs],
    { stdio: "inherit", env },
  );
  if (result.status !== 0) process.exit(result.status ?? 1);
}

rmSync(dbDir, { recursive: true, force: true });
if (args.includes("--reset")) {
  rmSync(userData, { recursive: true, force: true });
  rmSync(`${userData}-wv2`, { recursive: true, force: true });
}
// with-target.mjs は shell で動かすので、空白を含むパスのために引用符で囲む
cargo([
  "run",
  "--quiet",
  "--manifest-path",
  "src-tauri/Cargo.toml",
  "--example",
  "demo_db",
  "--",
  `"${dbDir}"`,
]);
cargo(["run", "--manifest-path", "src-tauri/Cargo.toml"], {
  ...process.env,
  MIXLINER_DEV_DB_PATH: join(dbDir, "master.db"),
  MIXLINER_DEV_PLAIN_DB: "1",
  MIXLINER_DEV_SERATO_DB: join(dbDir, "serato", "master.sqlite"),
  MIXLINER_DEV_TRAKTOR: join(dbDir, "ni"),
  MIXLINER_DEV_VIRTUALDJ: join(dbDir, "virtualdj"),
  MIXLINER_DEV_USER_DATA: userData,
});
