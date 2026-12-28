// 使い勝手のテスト（first-use-usability-test スキルの ux-probe.mjs）の設定。
// スキルの本体は作者の手元にあり、このリポジトリには無い。
// デモの DB を読む debug 版を、別のデスクトップで起動する。
//
//   npm run cargo -- build --manifest-path src-tauri/Cargo.toml --example demo_db --bin mixliner   … 先に作る
//   node <スキル>/scripts/ux-probe.mjs admin start scripts/ux-probe.config.mjs
//
// - 設定、ウィンドウの位置、コピーの結果は使い捨てのフォルダ（%LOCALAPPDATA%\mixliner\ux-test）に置き、
//   起動のたびに消す。コピーはクリップボードでなく、そのフォルダの clipboard.txt／clipboard.png に書く（MIXLINER_DEV_CLIPBOARD）。
// - 課題ごとにアプリを起動し直す（admin stop → admin start）。子ウィンドウはページの中から閉じられないため。
// - インストール版が動いていると、単一起動の判定で debug 版がすぐ終わる。先に閉じる。
import { spawn, spawnSync, execFileSync } from "node:child_process";
import { existsSync, openSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 9353;
const BASE = join(process.env.LOCALAPPDATA, "mixliner", "ux-test");
const DB_DIR = join(BASE, "db");
const USER_DATA = join(BASE, "userdata");
const CLIPBOARD = join(BASE, "clipboard");
const DEBUG = join(process.env.LOCALAPPDATA, "mixliner", "target", "debug");
const EXE = join(DEBUG, "mixliner.exe");
const DEMO_DB = join(DEBUG, "examples", "demo_db.exe");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// 開いている画面のうち、被験者に見せる 1 つ。子ウィンドウ（セトリ編集・画像化、テンプレートの管理、よく掛けた曲）が開いていればそれ。
// pick は 1 つずつ判定する関数なので、一覧は同期で読み、少しのあいだ覚える。
let listed = { at: 0, best: null };
function bestTarget() {
  if (Date.now() - listed.at < 500) return listed.best;
  let list = [];
  try {
    list = JSON.parse(execFileSync("curl.exe", ["-s", "--max-time", "2", `http://127.0.0.1:${PORT}/json`], { encoding: "utf8" }));
  } catch {
    // まだ待ち受けていない
  }
  const pages = list.filter((t) => t.type === "page" && t.url.startsWith("http://tauri.localhost"));
  // 管理の画面はセトリ編集・画像化からも開くので、いちばん手前に見せる
  const order = ["templates.html", "preview.html", "ranking.html"];
  const rank = (t) => (order.findIndex((name) => t.url.includes(name)) + order.length + 1) % (order.length + 1);
  pages.sort((a, b) => rank(a) - rank(b));
  listed = { at: Date.now(), best: pages[0]?.id ?? null };
  return listed.best;
}

export default {
  target: {
    start: async () => {
      if (!existsSync(EXE) || !existsSync(DEMO_DB)) throw new Error("debug 版かデモの DB の作成役がありません。先にビルドしてください");
      rmSync(BASE, { recursive: true, force: true });
      // cargo run を通すと、環境変数の違いで OpenSSL から作り直しになることがあるので、できた exe を直接呼ぶ
      const made = spawnSync(DEMO_DB, [DB_DIR], { cwd: ROOT, stdio: "ignore" });
      if (made.status !== 0) throw new Error("デモの DB を作れません");
      const env = {
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-lcd-text`,
        MIXLINER_DEV_DB_PATH: join(DB_DIR, "master.db"),
        MIXLINER_DEV_PLAIN_DB: "1",
        MIXLINER_DEV_USER_DATA: USER_DATA,
        MIXLINER_DEV_CLIPBOARD: CLIPBOARD,
      };
      // 起動役は別のプロセスにする（debug 版はコンソールアプリで、起動役が戻らないため）
      const hidden = pathToFileURL(join(ROOT, "scripts", "hidden-desktop.mjs")).href;
      const starter = spawn(
        process.execPath,
        [
          "--input-type=module",
          "-e",
          `import(${JSON.stringify(hidden)}).then((m) => m.startHidden(${JSON.stringify(EXE)}, { show: m.SW_SHOWNOACTIVATE, env: ${JSON.stringify(env)} }));`,
        ],
        { detached: true, stdio: ["ignore", "ignore", openSync(join(BASE, "starter.log"), "w")], windowsHide: true },
      );
      starter.unref();
      for (let i = 0; i < 60; i++) {
        await sleep(500);
        const found = execFileSync(
          "powershell",
          [
            "-NoProfile",
            "-Command",
            `(Get-Process mixliner -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq '${EXE}' } | Select-Object -First 1).Id`,
          ],
          { encoding: "utf8" },
        ).trim();
        if (Number(found)) return { pids: [Number(found)] };
      }
      throw new Error("debug 版の起動を確かめられません");
    },
  },
  port: PORT,
  ready: "document.readyState === 'complete' && !!window.__TAURI__",
  pick: (t) => t.id === bestTarget(),

  // 課題の前：メインの画面を読み直す（アプリは課題ごとに起動し直す）
  async reset({ page }) {
    rmSync(CLIPBOARD, { recursive: true, force: true });
    if (page.url.includes("tauri.localhost/") && !/preview|ranking|templates/.test(page.url)) {
      await page.run("location.reload()").catch(() => {});
      await sleep(1500);
    }
  },

  // 判定：開いている画面の状態と、コピーの結果
  async status({ page }) {
    const where = page.url.includes("preview") ? "preview" : page.url.includes("ranking") ? "ranking" : page.url.includes("templates") ? "templates" : "main";
    const view =
      where === "main"
        ? await page.run(`(() => {
            const ids = state.tracks.map((t) => t.id);
            const sel = ids.map((id, i) => (state.selected.has(id) ? i + 1 : 0)).filter(Boolean);
            const base = state.baseId === null ? null : ids.indexOf(state.baseId) + 1;
            return { month: state.month, title: state.title, tracks: ids.length, selected: sel, base };
          })()`)
        : where === "preview"
          ? await page.run(`({
              tab: state.tab,
              djName: document.getElementById("dj-name").value,
              template: document.getElementById("template")?.value ?? null,
              rows: state.rows.map((r) => ({ n: r.index + 1, offset: r.offset, base: r.isBase, shifted: r.offsetChanged, edited: r.edited, title: r.values.title })),
            })`)
          : where === "templates"
            ? await page.run(`({
                selected: state.selected,
                request: document.getElementById("request").value,
                dialog: document.querySelector("dialog[open]")?.id ?? null,
              })`)
            : await page.run("({ title: document.title })");
    const clip = {};
    const txt = join(CLIPBOARD, "clipboard.txt");
    const png = join(CLIPBOARD, "clipboard.png");
    if (existsSync(txt)) clip.text = readFileSync(txt, "utf8");
    if (existsSync(png)) clip.image = { bytes: statSync(png).size, at: statSync(png).mtime.toISOString() };
    const folder = join(USER_DATA, "templates");
    const templates = existsSync(folder) ? readdirSync(folder) : [];
    return JSON.stringify({ window: where, templates, view, clipboard: clip }, null, 1);
  },
};
