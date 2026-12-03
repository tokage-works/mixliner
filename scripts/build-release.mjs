// 配布用の exe を作り、dist/ に置く。
//
// ビルド先は %ProgramData%\rekordbox-setlist-recorder\target にする（開発時の %LOCALAPPDATA% ではなく）。
// 同梱してビルドする OpenSSL が、自分のビルド先のフォルダを文字列として exe に埋め込むため。
// %LOCALAPPDATA% は C:\Users\<名前>\... なので、そのままだと配布する exe に Windows のユーザー名が入る。
// （Rust のソースのパスは scripts/with-target.mjs が置き換えるが、C のコードが埋め込む文字列は置き換えられない）
//
// 使い方（プロジェクトのルートで）: npm run build [-- <tauri build への追加の引数>]
// 追加の引数は tauri build --no-bundle の後ろへ渡す（例: node scripts/build-release.mjs --features dev-feed）。
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { userInfo } from "node:os";
import { join } from "node:path";

const NAME = "rekordbox-setlist-recorder";
const programData = process.env.ProgramData ?? "C:\\ProgramData";
const targetDir = process.env.RSR_RELEASE_TARGET_DIR ?? join(programData, NAME, "target");

const built = spawnSync("node", ["scripts/with-target.mjs", "tauri", "build", "--no-bundle", ...process.argv.slice(2)], {
  stdio: "inherit",
  shell: true,
  env: { ...process.env, CARGO_TARGET_DIR: targetDir },
});
if (built.status !== 0) process.exit(built.status ?? 1);

const exe = join(targetDir, "release", `${NAME}.exe`);
// 配布する exe に Windows のユーザー名を含むパスが入っていないことを確かめる
const text = readFileSync(exe).toString("latin1");
const user = userInfo().username;
const leaks = [`Users\\${user}`, `Users/${user}`].filter((needle) => text.includes(needle));
if (leaks.length > 0) {
  console.error(`exe に Windows のユーザー名を含むパスが入っています（${leaks.length} 種類）。配布しないでください。`);
  process.exit(1);
}

mkdirSync("dist", { recursive: true });
const out = join("dist", `${NAME}.exe`);
copyFileSync(exe, out);
const megabytes = (statSync(out).size / 1024 / 1024).toFixed(1);
console.log(`${out}（${megabytes} MB）を作りました。ユーザー名を含むパスは入っていません。`);
