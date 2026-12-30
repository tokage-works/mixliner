// Rewind「夜明けまで」の表示と集計期間。描画はブラウザー、日付の並びはここで確かめる。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const read = (file) => readFileSync(new URL(`../../ui/${file}`, import.meta.url), "utf8");
const { prepareArt, previewScale, state, TABS } = runInNewContext(
  read("ranking.js") + "\n({ prepareArt, previewScale, state, TABS })",
  {
    COMMON_REASONS: {},
    newestOnly: (fn) => fn,
    onReady: () => {},
  },
);

test("最初にまとめ画像を開き、左右キーの順序も画面のタブと一致する", () => {
  const tabs = [...read("ranking.html").matchAll(/id="tab-(\w+)"[^>]+aria-selected="(\w+)"[^>]*>([^<]+)</g)];
  assert.deepEqual(
    tabs.map((m) => m[3]),
    ["まとめ画像", "データ", "よく掛けた曲"],
  );
  assert.deepEqual(
    Array.from(TABS),
    tabs.map((m) => m[1]),
  );
  assert.equal(state.tab, TABS[0]);
  assert.deepEqual(
    tabs.filter((m) => m[2] === "true").map((m) => m[1]),
    [state.tab],
  );
});

test("全体表示は縦と横の両方に収め、広い画面でも原寸を超えない", () => {
  for (const height of [1500, 1631, 1920]) {
    assert.equal(previewScale("fit", 1080, height, 1068, 648), 648 / height);
    assert.equal(previewScale("fit", 1080, height, 360, 800), 360 / 1080);
    assert.equal(previewScale("fit", 1080, height, 1600, 2000), 1);
  }
});

test("拡大表示は縦横比を保ち、ウィンドウの大きさにかかわらず指定の幅にする", () => {
  for (const width of [640, 1100, 1600]) {
    assert.equal(previewScale("720", 1080, 1920, width, 640), 2 / 3);
    assert.equal(previewScale("original", 1080, 1920, width, 640), 1);
  }
});

const script = read("rewind-art.js").replaceAll("\r", "");
const art = runInNewContext(script + "\nRewindArt");
const html = read("ranking.html");

test("本体と見本は同じ描画処理、3 枚組、背景 3 通り。書き出しは常に原寸", () => {
  const sample = read("../docs/rewind-sets.html").replaceAll("\r", "");
  assert.ok(sample.includes(script.trim()), "HTML の見本にも ui/rewind-art.js の内容を反映してください");
  assert.deepEqual(Object.keys(art.scenes), ["night", "noon", "dusk"]);
  assert.deepEqual(
    [...html.matchAll(/data-scene="(\w+)"/g)].map((m) => m[1]),
    Object.keys(art.scenes),
  );
  assert.equal(art.parts.length, 3);
  assert.deepEqual([art.width, art.height, art.parts.length * art.width], [1080, 1620, 3240]);
  assert.equal(html.match(/<canvas>/g).length, 3);
  assert.doesNotMatch(html, /id="template"|name="scale"|高精細/);
  for (const page of [html, sample]) {
    assert.match(page, /<input type="checkbox" id="djs"\s*\/?>(?:\s*)DJ 回数を入れる/);
  }
  const unit = html.match(/<select id="heatmap">([\s\S]*?)<\/select>/)[1];
  assert.deepEqual(
    [...unit.matchAll(/value="(\w+)"/g)].map((m) => m[1]),
    ["day", "week"],
  );
  assert.ok(html.indexOf("rewind-art.js") < html.indexOf('src="ranking.js"'));
});

test("日ごとのマスは月曜始まりで、うるう日と直近 1 年の両端を含む", () => {
  for (const [first, end, count] of [
    ["2026-01-01", "2026-12-31", 365],
    ["2024-01-01", "2024-12-31", 366],
    ["2024-02-29", "2025-02-28", 366],
    ["2025-12-29", "2026-12-29", 366],
    ["2023-08-31", "2024-08-31", 367],
  ]) {
    const cells = art.dateCells({ first, end, last: end, days: { [first]: 1, [end]: 4 } });
    assert.equal(cells.length, count);
    assert.equal(cells[0].level, 1);
    assert.equal(cells.at(-1).level, 4);
    assert.equal(cells[0].row, (new Date(first).getUTCDay() + 6) % 7);
    assert.equal(cells.at(-1).row, (new Date(end).getUTCDay() + 6) % 7);
    assert.equal(new Set(cells.map((cell) => [cell.half, cell.week, cell.row].join("-"))).size, count);
    assert.ok(cells.every((cell) => !cell.future && cell.week >= 0 && cell.week <= 27));
  }
});

test("期間・曲名はデータと同じ集計を使い、空の期間では画像を作らない", () => {
  const data = {
    entries: [{ title: "  First  ", artist: "  Duo  " }, { title: "Second" }],
    scene: "dusk",
    heatmap: "week",
    period: "recent",
    art: { end: "2026-12-29", dj: "DJ" },
    rewind: {
      calendar: {
        first: "2025-12-29",
        last: "2026-12-29",
        days: [
          { date: "2025-12-29", level: 1 },
          { date: "2026-12-29", level: 3 },
        ],
      },
    },
  };
  const drawing = prepareArt(data);
  assert.equal(drawing.recent, true);
  assert.equal(drawing.yr, "2026");
  assert.equal(drawing.unit, "week");
  assert.equal(drawing.scene, "dusk");
  assert.equal(drawing.artist, "Duo");
  assert.equal(prepareArt(data, "一時名").dj, "DJ");
  assert.equal(prepareArt({ ...data, art: { ...data.art, dj: "" } }, "一時名").dj, "一時名");
  assert.deepEqual(Array.from(drawing.titles), ["First", "Second"]);
  const cells = art.dateCells(drawing);
  assert.equal(cells[0].level, 1);
  assert.equal(cells.at(-1).level, 3);
  assert.equal(prepareArt({ ...data, entries: [] }), null);
  const year = art.dateCells({ ...drawing, first: "2026-01-01", end: "2026-12-31" });
  assert.equal(year.filter((cell) => cell.future).length, 2);
});

test("DJ 回数はチェックしたときだけ、日数やセット数ではなく「データ」の集計値を使う", () => {
  const data = {
    entries: [{ title: "First" }],
    art: { end: "2026-12-31" },
    setCount: 7,
    rewind: {
      djs: 2,
      calendar: { first: "2026-01-01", last: "2026-12-31", days: [{ date: "2026-03-20", level: 3 }] },
    },
  };
  for (const heatmap of ["day", "week"]) {
    assert.equal(prepareArt({ ...data, heatmap, djs: false }).djCount, 0);
    assert.equal(prepareArt({ ...data, heatmap, djs: true }).djCount, 2);
  }
  assert.equal(prepareArt({ ...data, djs: true, rewind: { ...data.rewind, djs: 0 } }).djCount, 0);
});

test("DJ 名が空なら画像の保存・コピーでだけ尋ね、キャンセルしたら撮影しない", async () => {
  const prompts = [];
  const calls = [];
  const ui = {
    COMMON_REASONS: {},
    newestOnly: (fn) => fn,
    onReady: () => {},
    report: () => {},
    call: async (command, options) => {
      calls.push([command, options?.part]);
      return { ok: true };
    },
  };
  const current = runInNewContext(read("ranking.js") + "\nstate", ui);
  current.art = { dj: "" };
  // 実際のウィンドウや撮影を使わず、どの操作で入力を求めるかを確かめる。
  ui.run = (task) => task();
  ui.withClip = (capture) => capture({});
  ui.askImageDj = async (action) => {
    prompts.push(action);
    return null;
  };
  await ui.copyText();
  await ui.saveImage(true);
  await ui.saveImage();
  await ui.copyImage();
  assert.deepEqual(prompts, ["保存…", "保存…", "コピー"]);
  assert.deepEqual(calls, [["copy_ranking_text", undefined]]);

  // 「名前なし」は再度尋ねない。設定済みのときも、そのまま書き出す。
  current.djChoice = "";
  await ui.saveImage(true);
  current.djChoice = null;
  current.art.dj = "DJ 夕凪";
  current.part = 2;
  await ui.copyImage();
  assert.equal(prompts.length, 3);
  assert.deepEqual(calls.slice(1), [
    ["save_ranking_image", "set"],
    ["copy_ranking_image", 2],
  ]);
});

test("Rewind の集計対象は期間変更と再読込で保ち、読み取れなければ前の結果を表示する", async () => {
  const requests = [];
  const messages = [];
  const nodes = new Map();
  const ui = {
    COMMON_REASONS: {},
    newestOnly: (fn) => fn,
    onReady: () => {},
    setTimeout, clearTimeout,
    $: (id) => {
      if (!nodes.has(id)) nodes.set(id, {});
      return nodes.get(id);
    },
    reasonText: (reason) => reason,
    showToast: (...args) => messages.push(args),
    call: async (method, options) => {
      assert.equal(method, "get_ranking");
      requests.push(JSON.parse(JSON.stringify(options)));
      if (options.sources?.includes("serato")) {
        return { ok: false, reason: "io_error", failedSource: "Serato" };
      }
      const selectedSources = options.sources === "saved" ? ["rekordbox", "traktor"] : options.sources;
      return {
        ok: true, period: options.period, selectedSources, source: (selectedSources || ["main"]).join(","),
        art: {}, histories: [{ source: "rekordbox" }, { source: "traktor" }],
        entries: [], breakdown: [],
      };
    },
  };
  const current = runInNewContext(read("ranking.js") + "\nstate", ui);
  for (const fn of ["renderControls", "renderEntries", "renderSummary", "renderArt", "renderFields", "resizePreview", "prepareArt"]) {
    ui[fn] = () => {};
  }
  const selected = ["rekordbox", "traktor"];
  await ui.load();
  assert.deepEqual(current.sources, selected);
  await ui.load(undefined, selected, { rememberSources: true });
  await ui.load("2025");
  await ui.load(undefined, current.sources, { refresh: true });
  const visible = current.data;
  await ui.load("2026", ["serato", "traktor"]);
  assert.equal(current.data, visible);
  assert.deepEqual(current.sources, selected);
  assert.equal(ui.$("period").value, "2025");
  assert.match(messages[0][0], /Serato/);
  await ui.load("2026", null, { rememberSources: true });
  assert.deepEqual(requests, [
    { period: "auto", sources: "saved" },
    { period: "auto", sources: selected, rememberSources: true },
    { period: "2025", sources: selected },
    { period: "2025", sources: selected, refresh: true },
    { period: "2026", sources: ["serato", "traktor"] },
    { period: "2026", rememberSources: true },
  ]);
  assert.equal(current.sources, null);
  assert.equal(current.data.source, "main");
});
