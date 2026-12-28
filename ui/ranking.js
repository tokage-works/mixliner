// よく掛けた曲のウィンドウ。Rust 側の関数は Tauri の invoke で呼ぶ（app/mod.rs の PREVIEW_COMMANDS 相当の一覧、
// capabilities と一致させる）。集計、HTML、テキストは Rust 側で作る。ここでは入力の受け渡し、一覧と枠の表示、
// 撮影する範囲だけを扱う。画像の枠の描き方と撮影の手順は preview.js と同じ（列幅のつまみは無い）。
"use strict";

// common.js の COMMON_REASONS に、この画面だけの文を足す
const REASONS = {
  ...COMMON_REASONS,
  db_missing: "rekordbox の DB が見つかりません。設定で場所を指定できます。",
  key_unresolved:
    "rekordbox のデータを開く鍵を取得できませんでした。インターネットにつないで、メインの画面で F5 を押してください。",
  key_error: "DB を開けませんでした。鍵が違う可能性があります。",
  schema_error: "DB の形式が想定と違うため読めません。",
  busy: "DB が使用中です。少し待ってから再読み込みしてください。",
  io_error: "DB を読めませんでした。",
  no_ranking: "ランキングがありません。再読み込みしてください。",
  template_missing: "テンプレートが見つかりません。",
  export_failed: "ランキングを作れませんでした。",
  capture_failed: "画像を撮れませんでした。",
  too_large: "画像が大きすぎます。大きさを 1x にするか、件数を減らしてください。",
  open_failed: "ウィンドウを開けませんでした。",
};

const state = {
  // 書き出し（画像、テキスト）の最中なら true。その間は書き出しのボタンと選ぶ欄を止める
  busy: false,
  // 最後に受け取った要求の番号。古い応答は捨てる
  request: 0,
  // "list"（一覧）か "image"（画像）
  tab: "list",
  // 今の期間（"recent" か "2025" の形）
  period: "recent",
  // 最後に頼んだ期間。読み終える前や失敗の後の F5 でも、選んだ期間を読むため
  wanted: "recent",
  // 画像の枠の既定の幅（テンプレートの幅）
  width: 0,
  // タブを離れたときのスクロールの位置（タブごと）
  scroll: { list: 0, image: 0 },
};

const CONTROLS = ["period", "count", "template"];
const EXPORT_BUTTONS = ["copy-text", "save-image", "copy-image"];

// ---- 読み込み ----

// 設定を保存できなかったことは、この表示の間に 1 回だけ知らせる
const UNSAVED_MESSAGE = "設定を保存できませんでした。テンプレートと件数は次の起動で元に戻ります。";
let unsavedWarned = false;

function warnIfUnsaved(result) {
  if (result.saved !== false || unsavedWarned) return;
  unsavedWarned = true;
  showToast(UNSAVED_MESSAGE, [], true);
}

// 集計は 1 つずつ行う（途中で期間を変えたら、最後の期間だけを続けて集計する）
const getRanking = newestOnly((period) => call("get_ranking", { period }));

// 最後に始めた集計と、テンプレート・件数の変更の完了。互いに前の分を待ち、書き出しは両方を待つ
let loaded = Promise.resolve();
let arranged = Promise.resolve();
// まだ済んでいないテンプレート・件数の変更の数
let arranging = 0;

// period を省くと、最後に頼んだ期間を読み直す（F5）
function load(period) {
  if (period !== undefined) state.wanted = period;
  loaded = loadPeriod(state.wanted, arranged);
  return loaded;
}

async function loadPeriod(period, before) {
  await before;
  const token = ++state.request;
  const data = await getRanking(period);
  if (token !== state.request) return;
  if (!data.ok) {
    // 一覧と画像は前の期間のままなので、選ぶ欄もそれに合わせる
    $("period").value = state.period;
    showToast(reasonText(data.reason), [], true);
    return;
  }
  state.period = data.period;
  renderControls(data);
  renderEntries(data.entries || []);
  $("info").textContent = [
    data.source,
    data.periodLabel,
    `${data.setCount} セット`,
    `${data.trackCount} 曲`,
  ].join(" ・ ");
  showFrame(data.html, data.width);
  if (data.warnings && data.warnings.length) showToast("注意", data.warnings, true);
}

function fillSelect(select, items, current) {
  const key = JSON.stringify(items);
  if (select.dataset.key !== key) {
    select.textContent = "";
    for (const [value, label] of items) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = label;
      select.append(option);
    }
    select.dataset.key = key;
  }
  select.value = current;
}

function renderControls(data) {
  fillSelect(
    $("period"),
    [["recent", "直近 1 年"], ...(data.years || []).map((year) => [String(year), `${year} 年`])],
    data.period,
  );
  // 選び直した直後なら、応答の値はその前のものなので、欄を戻さない
  if (arranging) return;
  fillSelect($("count"), (data.counts || []).map((n) => [String(n), `上位 ${n} 曲`]), String(data.count));
  fillSelect($("template"), (data.templates || []).map((t) => [t.name, t.label]), data.template);
}

// 一覧（全順位）。曲名などは textContent で入れる
function cell(tr, text, className) {
  const td = document.createElement("td");
  if (className) td.className = className;
  td.textContent = text;
  tr.append(td);
  return td;
}

function buildRow(entry) {
  const tr = document.createElement("tr");
  cell(tr, String(entry.rank), "num");
  const title = cell(tr, entry.title ?? "", "title");
  title.title = entry.title ?? "";
  const artist = cell(tr, entry.artist ?? "", "artist");
  artist.title = entry.artist ?? "";
  const sets = cell(tr, String(entry.sets), "num");
  const plays = document.createElement("small");
  plays.textContent = `記録 ${entry.plays}`;
  sets.append(plays);
  cell(tr, entry.lastDate ?? "", "time");
  cell(tr, entry.dateAdded ?? "", "time");
  const bpm = typeof entry.bpm === "number" ? String(Math.round(entry.bpm)) : "";
  cell(tr, bpm, "num");
  cell(tr, entry.key ?? "");
  return tr;
}

function renderEntries(entries) {
  const body = $("rank-body");
  body.replaceChildren(...entries.map(buildRow));
  $("rank-table").hidden = entries.length === 0;
  $("empty").hidden = entries.length !== 0;
}

// ---- 画像の枠 ----

let frameLoaded = Promise.resolve();
let resolveFrameLoaded = null;

function showFrame(html, width) {
  const frame = $("frame");
  const previous = resolveFrameLoaded;
  state.width = width;
  frameLoaded = new Promise((resolve) => (resolveFrameLoaded = resolve));
  frame.style.width = `${width}px`;
  frame.onload = () => {
    onFrameLoaded();
    const resolve = resolveFrameLoaded;
    resolveFrameLoaded = null;
    if (resolve) resolve();
  };
  frame.srcdoc = html;
  if (previous) previous();
}

// 枠の読み込みが済むまで待つ。待っている間に差し替わったら、新しい枠を待つ
async function waitFrameLoaded() {
  let current;
  do {
    current = frameLoaded;
    await current;
  } while (current !== frameLoaded);
}

function frameDoc() {
  const doc = $("frame").contentDocument;
  return doc && doc.documentElement && doc.body ? doc : null;
}

function onFrameLoaded() {
  const doc = frameDoc();
  // 枠は常に中身の大きさに合わせるので、枠の中のスクロールバーは要らない（画像に写り込むため消す）
  if (doc) doc.documentElement.style.overflow = "hidden";
  fitFrame();
}

// 枠の大きさを中身に合わせる（画像は枠の範囲を撮るため）
function fitFrame() {
  const frame = $("frame");
  const doc = frameDoc();
  if (!doc) return;
  frame.style.width = `${state.width}px`;
  // 中身がまだはみ出すなら、枠をその幅まで広げる（枠の中にスクロールバーが出ると画像に写り込むため）
  const width = Math.max(state.width, Math.ceil(doc.documentElement.scrollWidth));
  frame.style.width = `${width}px`;
  // scrollHeight は枠の高さより小さくならないので、いったん縮めてから測る。
  // 縮めるとページのスクロールが先頭へ戻るので、測った後に元の位置へ戻す
  const { scrollX, scrollY } = window;
  frame.style.height = "0px";
  frame.style.height = `${Math.ceil(doc.documentElement.scrollHeight)}px`;
  if (window.scrollX !== scrollX || window.scrollY !== scrollY) window.scrollTo(scrollX, scrollY);
}

// ---- テンプレートと件数 ----

function updateLayout(options) {
  arranging++;
  arranged = arrange(options, Promise.all([loaded, arranged])).finally(() => arranging--);
  return arranged;
}

async function arrange(options, before) {
  await before;
  const token = ++state.request;
  const result = await call("update_ranking_layout", options);
  if (token !== state.request) return;
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    return;
  }
  showFrame(result.html, result.width);
  warnIfUnsaved(result);
}

// ---- タブ ----

function setTab(tab) {
  if (state.tab !== tab) state.scroll[state.tab] = window.scrollY;
  const changed = state.tab !== tab;
  state.tab = tab;
  for (const id of ["list", "image"]) {
    $(`tab-${id}`).setAttribute("aria-selected", String(tab === id));
    // Tab キーでは選んでいるタブだけに止まる。隣へは ← → で移る
    $(`tab-${id}`).tabIndex = tab === id ? 0 : -1;
  }
  $("list").hidden = tab !== "list";
  // 画像だけの設定は、一覧のタブでは出さない
  $("image-fields").hidden = tab !== "image";
  $("stage").classList.toggle("is-offstage", tab !== "image");
  if (tab === "image") fitFrame();
  if (changed) window.scrollTo(window.scrollX, state.scroll[tab]);
}

// タブの ← →
function onTabKey(event) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  event.preventDefault();
  const tab = event.key === "ArrowLeft" ? "list" : "image";
  if (state.tab !== tab) setTab(tab);
  $(`tab-${tab}`).focus();
}

// ---- 書き出し ----

function chosenScale() {
  return Number(document.querySelector('input[name="scale"]:checked')?.value || 1);
}

function nextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

// 枠のページ上の位置と大きさ。撮影の間は上のバーを流れの中に戻し、先頭まで戻す。
// 撮影はウィンドウの中身を一瞬切り替えるので、その前に今の見た目の静止画を重ね（freeze_ranking）、
// 元の見た目に戻してから外す。保存ではダイアログを閉じるまで重ねたままにする
async function withClip(action) {
  // 選択の色が画像に写らないよう、ページと枠の中の選択を外す
  window.getSelection()?.removeAllRanges();
  $("frame").contentWindow?.getSelection()?.removeAllRanges();
  const scrollX = window.scrollX;
  const scrollY = window.scrollY;
  await call("freeze_ranking", true);
  document.body.classList.add("capturing");
  window.scrollTo(0, 0);
  try {
    fitFrame();
    await nextFrame();
    const rect = $("frame").getBoundingClientRect();
    return await action({
      clip: {
        x: rect.left + window.scrollX,
        y: rect.top + window.scrollY,
        width: rect.width,
        height: rect.height,
      },
      scale: chosenScale(),
      pixelRatio: window.devicePixelRatio,
    });
  } finally {
    document.body.classList.remove("capturing");
    window.scrollTo(scrollX, scrollY);
    await nextFrame();
    await call("freeze_ranking", false);
  }
}

async function run(task) {
  if (state.busy) return;
  state.busy = true;
  // ボタンを止めるとフォーカスが外れるので、終わったら押したボタンへ戻す
  const focused = document.activeElement;
  for (const id of [...EXPORT_BUTTONS, ...CONTROLS]) $(id).disabled = true;
  try {
    // 期間やテンプレートを変えた直後なら、その内容になってから書き出す
    await Promise.all([loaded, arranged]);
    await task();
  } finally {
    state.busy = false;
    for (const id of [...EXPORT_BUTTONS, ...CONTROLS]) $(id).disabled = false;
    if ([...EXPORT_BUTTONS, ...CONTROLS].includes(focused?.id) && document.activeElement === document.body) {
      focused.focus({ preventScroll: true });
    }
  }
}

// 画像は画像のタブで撮る（一覧のタブにいたら切り替えて、描き終えるのを待つ）
async function showImageTab() {
  if (state.tab !== "image") setTab("image");
  await waitFrameLoaded();
  await nextFrame();
}

function saveImage() {
  return run(async () => {
    await showImageTab();
    const result = await withClip((options) => call("save_ranking_image", options));
    report(result, (r) => `画像を保存しました：${r.path}`);
  });
}

function copyImage() {
  return run(async () => {
    await showImageTab();
    const result = await withClip((options) => call("copy_ranking_image", options));
    report(result, () => "画像をコピーしました。");
  });
}

function copyText() {
  return run(async () => {
    const result = await call("copy_ranking_text");
    report(result, (r) => `上位 ${r.count} 曲をコピーしました。`);
  });
}

// ---- 起動 ----

// 上のバーの高さ（幅が狭いと折り返して変わる）を CSS に渡す（一覧の見出しをバーの下に貼り付けるため）
function watchBarHeight() {
  const bar = document.querySelector(".pv-bar");
  new ResizeObserver(() => {
    document.documentElement.style.setProperty("--bar-height", `${bar.offsetHeight}px`);
  }).observe(bar);
}

function start() {
  guardBrowserBehavior();
  watchBarHeight();
  setTab(state.tab);
  $("period").addEventListener("change", () => load($("period").value));
  $("count").addEventListener("change", () => updateLayout({ count: Number($("count").value) }));
  $("template").addEventListener("change", () => updateLayout({ template: $("template").value }));
  $("tab-list").addEventListener("click", () => setTab("list"));
  $("tab-image").addEventListener("click", () => setTab("image"));
  document.querySelector(".pv-tabs").addEventListener("keydown", onTabKey);
  $("copy-text").addEventListener("click", copyText);
  $("save-image").addEventListener("click", saveImage);
  $("copy-image").addEventListener("click", copyImage);
  // F5 は選んだ期間のまま読み直す（ブラウザの再読み込みはさせない。撮影などの最中は何もしない）
  document.addEventListener("keydown", (event) => {
    if (event.key !== "F5") return;
    event.preventDefault();
    if (!state.busy && !event.repeat) load();
  });
  bindToast();
  load("recent");
}

onReady(start);
