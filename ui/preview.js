// セトリ画像のウィンドウ。Rust 側の関数は Tauri の invoke で呼ぶ（app.rs の PREVIEW_COMMANDS、capabilities/preview.json と一致させる）。
// HTML は Rust 側でテンプレートから作る。ここでは選択の受け渡し、枠の表示、撮影する範囲だけを扱う。
"use strict";

// common.js の COMMON_REASONS に、この画面だけの文を足す
const REASONS = {
  ...COMMON_REASONS,
  no_preview: "曲が選ばれていません。メインの画面で曲を選び直してください。",
  template_missing: "テンプレートが見つかりません。",
  export_failed: "セトリを作れませんでした。",
  capture_failed: "画像を撮れませんでした。",
  too_large: "画像が大きすぎます。倍率を 1x にするか、曲を減らしてください。",
};

const state = {
  busy: false,
  // 最後に受け取った要求の番号。古い応答は捨てる
  request: 0,
};

// ---- 表示 ----

// 列幅の状態。templateWidth はテンプレートの幅、widths は保存済みの幅（列 id -> px）
const layout = {
  resizable: false,
  templateWidth: 0,
  widths: {},
  // 読み込んだ直後（幅を当てる前）の表と本文の幅
  baseTable: 0,
  baseBody: 0,
  // 今、枠に当てている幅（当てていなければ null）
  applied: null,
};

let trackCount = 0;

// previous は、直前に呼んだ update_preview_layout の結果（保存できたかを一緒に知らせるため）
async function load(options, previous) {
  const token = ++state.request;
  const data = await call("get_preview", options || {});
  if (token !== state.request) return;
  if (!data.ok) {
    showToast(reasonText(data.reason), [], true);
    return;
  }
  layout.resizable = Boolean(data.resizable);
  layout.templateWidth = data.width;
  layout.widths = data.columnWidths || {};
  trackCount = data.count;
  renderControls(data);
  showFrame(data.html, data.width);
  const warnings = [...(data.warnings || [])];
  if (takeUnsaved(data) || (previous && takeUnsaved(previous))) warnings.push(UNSAVED_MESSAGE);
  if (warnings.length) showToast("注意", warnings, true);
}

// 設定を保存できなかったことは、この表示の間に 1 回だけ知らせる
const UNSAVED_MESSAGE = "設定を保存できませんでした。列の幅などは次の起動で元に戻ります。";
let unsavedWarned = false;

// 保存できなかった結果で、まだ知らせていなければ true（以後は false）
function takeUnsaved(result) {
  if (result.saved !== false || unsavedWarned) return false;
  unsavedWarned = true;
  return true;
}

function warnIfUnsaved(result) {
  if (takeUnsaved(result)) showToast(UNSAVED_MESSAGE, [], true);
}

// 形式や名前が合わず、一覧に出していないテンプレート。名前はユーザーが付けたものなので textContent で入れる
function renderRejected(rejected) {
  const note = $("template-rejected");
  const items = Array.isArray(rejected) ? rejected : [];
  note.textContent = items.length
    ? `使えないテンプレート：${items.map((r) => `${r.name}（${r.reason}）`).join("、")}`
    : "";
  note.hidden = items.length === 0;
}

function renderControls(data) {
  const select = $("template");
  select.textContent = "";
  for (const name of data.templates) {
    const option = document.createElement("option");
    option.value = name;
    option.textContent = name;
    option.selected = name === data.template;
    select.append(option);
  }
  renderRejected(data.rejectedTemplates);
  const title = $("title");
  if (document.activeElement !== title) title.value = data.title;
  title.placeholder = data.defaultTitle;

  const list = $("column-list");
  list.textContent = "";
  for (const column of data.columns) {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.value = column.id;
    box.checked = !column.hidden;
    box.addEventListener("change", () => load({ hiddenColumns: hiddenColumns() }));
    label.append(box, ` ${column.label}`);
    list.append(label);
  }
  $("columns").hidden = data.columns.length === 0;
  for (const radio of document.querySelectorAll('input[name="key-notation"]')) {
    radio.checked = radio.value === data.keyNotation;
  }
  $("reset-widths").hidden = !layout.resizable;
  $("reset-widths").disabled = Object.keys(layout.widths).length === 0;
}

function updateInfo() {
  const width = Math.round(parseFloat($("frame").style.width) || layout.templateWidth);
  $("info").textContent = `${trackCount} 曲 ・ 幅 ${width}px`;
}

function hiddenColumns() {
  return [...$("column-list").querySelectorAll("input[type=checkbox]")]
    .filter((box) => !box.checked)
    .map((box) => box.value);
}

// 最後に出した枠の読み込みの完了。差し替えた枠の分は、新しい枠に移る前に解決する
let frameLoaded = Promise.resolve();
let resolveFrameLoaded = null;

function showFrame(html, width) {
  const frame = $("frame");
  const previous = resolveFrameLoaded;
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

// 見えている見出しのセル（data-col つき）
function headerCells(doc) {
  const table = doc.querySelector("table");
  if (!table) return [];
  return [...table.querySelectorAll("thead th[data-col]")].filter(
    (th) => th.getClientRects().length > 0,
  );
}

function onFrameLoaded() {
  const doc = frameDoc();
  layout.applied = null;
  // 枠は常に中身の大きさに合わせるので、枠の中のスクロールバーは要らない（画像に写り込むため消す）
  if (doc) doc.documentElement.style.overflow = "hidden";
  if (doc && layout.resizable) {
    const table = doc.querySelector("table");
    // 表に使える幅（本文の内側の幅）。列の合計がこれを超えたら、その分だけ本文を広げる
    const style = doc.defaultView.getComputedStyle(doc.body);
    layout.baseBody = doc.body.getBoundingClientRect().width;
    layout.baseTable =
      layout.baseBody - parseFloat(style.paddingLeft || "0") - parseFloat(style.paddingRight || "0");
    const overflows = table && table.getBoundingClientRect().width > layout.baseTable + 1;
    // 保存済みの幅があるとき、または列が多くて表がはみ出すときは、幅を当てて画像を広げる
    if (Object.keys(layout.widths).length || overflows) {
      applyWidths(currentWidths(doc, layout.widths));
    }
  }
  fitFrame();
  drawGrips();
}

// 保存済みの幅を優先し、ないものは今の幅を使う
function currentWidths(doc, preferred) {
  const widths = {};
  for (const th of headerCells(doc)) {
    const id = th.dataset.col;
    widths[id] = preferred[id] ?? Math.round(th.getBoundingClientRect().width);
  }
  return widths;
}

// 見出しのセルに幅を当て、表と本文の幅をその合計に合わせる（画像の幅も広がる）
function applyWidths(widths) {
  const doc = frameDoc();
  if (!doc) return;
  const table = doc.querySelector("table");
  let sum = 0;
  for (const th of headerCells(doc)) {
    const w = widths[th.dataset.col];
    if (w === undefined) continue;
    th.style.width = `${w}px`;
    th.style.minWidth = `${w}px`;
    th.style.maxWidth = `${w}px`;
    sum += w;
  }
  const tableWidth = Math.round(sum);
  const bodyWidth = Math.max(1, Math.round(layout.baseBody + (tableWidth - layout.baseTable)));
  if (table) table.style.width = `${tableWidth}px`;
  doc.body.style.width = `${bodyWidth}px`;
  layout.applied = { widths: { ...widths }, tableWidth, bodyWidth };
}

// 枠の大きさを中身に合わせる（画像は枠の範囲を撮るため）
function fitFrame() {
  const frame = $("frame");
  const doc = frameDoc();
  if (!doc) return;
  const base = layout.applied
    ? Math.max(1, Math.ceil(doc.body.getBoundingClientRect().width))
    : layout.templateWidth;
  frame.style.width = `${base}px`;
  // 中身がまだはみ出すなら（表でないテンプレートなど）、枠をその幅まで広げる。
  // 枠の中にスクロールバーが出ると、画像に写り込み、下の行も隠れるため
  const width = Math.max(base, Math.ceil(doc.documentElement.scrollWidth));
  frame.style.width = `${width}px`;
  // scrollHeight は枠の高さより小さくならないので、いったん縮めてから測る
  frame.style.height = "0px";
  frame.style.height = `${Math.ceil(doc.documentElement.scrollHeight)}px`;
  updateInfo();
}

// ---- 列幅のつまみ ----

const MIN_COLUMN = 24;

function drawGrips() {
  const layer = $("resize-layer");
  layer.textContent = "";
  const doc = frameDoc();
  if (!doc || !layout.resizable) return;
  for (const th of headerCells(doc)) {
    const rect = th.getBoundingClientRect();
    const grip = document.createElement("div");
    grip.className = "pv-grip";
    grip.dataset.col = th.dataset.col;
    grip.style.left = `${rect.right}px`;
    grip.style.top = `${rect.top}px`;
    grip.style.height = `${rect.height}px`;
    grip.title = "ドラッグで列の幅を変える";
    grip.addEventListener("pointerdown", (event) => startResize(event, th.dataset.col, grip));
    layer.append(grip);
  }
}

// ドラッグ中は要素を作り直さず、位置だけ動かす（つかんでいるつまみを消さないため）
function moveGrips() {
  const doc = frameDoc();
  if (!doc) return;
  const byId = new Map([...$("resize-layer").children].map((g) => [g.dataset.col, g]));
  for (const th of headerCells(doc)) {
    const grip = byId.get(th.dataset.col);
    if (grip) grip.style.left = `${th.getBoundingClientRect().right}px`;
  }
}

function startResize(event, id, grip) {
  const doc = frameDoc();
  if (!doc || event.button !== 0) return;
  event.preventDefault();
  const widths = layout.applied ? { ...layout.applied.widths } : currentWidths(doc, layout.widths);
  const startX = event.clientX;
  const startWidth = widths[id];
  grip.setPointerCapture(event.pointerId);
  grip.classList.add("is-active");
  document.body.classList.add("is-resizing");

  const move = (e) => {
    widths[id] = Math.max(MIN_COLUMN, Math.round(startWidth + e.clientX - startX));
    applyWidths(widths);
    fitFrame();
    moveGrips();
  };
  const end = async () => {
    grip.removeEventListener("pointermove", move);
    grip.removeEventListener("pointerup", end);
    grip.removeEventListener("pointercancel", end);
    grip.classList.remove("is-active");
    document.body.classList.remove("is-resizing");
    const result = await call("update_preview_layout", { columnWidths: widths });
    if (result.ok) {
      layout.widths = result.columnWidths;
      $("reset-widths").disabled = Object.keys(layout.widths).length === 0;
      warnIfUnsaved(result);
    } else {
      showToast(reasonText(result.reason), [], true);
    }
    drawGrips();
  };
  grip.addEventListener("pointermove", move);
  grip.addEventListener("pointerup", end);
  grip.addEventListener("pointercancel", end);
}

async function resetWidths() {
  const result = await call("update_preview_layout", { reset: true });
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    return;
  }
  await load({}, result);
}

async function changeKeyNotation(value) {
  const result = await call("update_preview_layout", { keyNotation: value });
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    return;
  }
  await load({}, result);
}

// ---- 書き出し ----

function chosenScale() {
  return Number(document.querySelector('input[name="scale"]:checked')?.value || 1);
}

function nextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

// 枠のページ上の位置と大きさ。撮影の間は上のバーを流れの中に戻し、先頭まで戻す
async function withClip(action) {
  const scrollX = window.scrollX;
  const scrollY = window.scrollY;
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
    });
  } finally {
    document.body.classList.remove("capturing");
    window.scrollTo(scrollX, scrollY);
  }
}

async function run(task) {
  if (state.busy) return;
  state.busy = true;
  for (const id of ["save-image", "copy-image", "save-html"]) $(id).disabled = true;
  try {
    // 入力を待っているタイトルがあれば、先に反映してから保存する
    await flushTitle();
    await task();
  } finally {
    state.busy = false;
    for (const id of ["save-image", "copy-image", "save-html"]) $(id).disabled = false;
  }
}

function report(result, message) {
  if (!result.ok) {
    if (result.reason !== "cancelled") showToast(reasonText(result.reason), [], true);
    return;
  }
  showToast(message(result), result.warnings || [], false);
}

function saveImage() {
  return run(async () => {
    const result = await withClip((options) => call("save_preview_image", options));
    report(result, (r) => `画像を保存しました：${r.path}`);
  });
}

function copyImage() {
  return run(async () => {
    const result = await withClip((options) => call("copy_preview_image", options));
    report(result, () => "画像をコピーしました。");
  });
}

function saveHtml() {
  return run(async () => {
    const applied = layout.applied;
    const options = applied
      ? {
          layout: {
            widths: applied.widths,
            tableWidth: applied.tableWidth,
            bodyWidth: applied.bodyWidth,
          },
        }
      : {};
    const result = await call("save_preview_html", options);
    report(result, (r) => `HTML を保存しました：${r.path}`);
  });
}

let toastTimer = 0;

function showToast(message, warnings, isError) {
  const toast = $("toast");
  toast.textContent = "";
  toast.classList.toggle("is-error", Boolean(isError));
  const p = document.createElement("p");
  p.textContent = message;
  toast.append(p);
  if (warnings.length) {
    const list = document.createElement("ul");
    for (const warning of warnings) {
      const item = document.createElement("li");
      item.textContent = warning;
      list.append(item);
    }
    toast.append(list);
  }
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (toast.hidden = true), warnings.length || isError ? 12000 : 4000);
}

// ---- テンプレートのフォルダ ----

// フォルダを開いた（common.js の openTemplatesFolder）後、ウィンドウへ戻ってきたときに 1 回だけ一覧を読み直す（置いたファイルを出すため）
function refreshTemplates() {
  if (!refreshTemplatesOnFocus) return;
  refreshTemplatesOnFocus = false;
  load({});
}

// ---- 起動 ----

let titleTimer = 0;
// タイトルの入力を反映する前（400 ms 待っている間）なら true
let titlePending = false;
// 最後に始めたタイトルの反映（枠の読み込みまで）の完了
let titleApplied = Promise.resolve();
let started = false;

function applyTitle() {
  titlePending = false;
  titleApplied = load({ title: $("title").value }).then(waitFrameLoaded);
  return titleApplied;
}

// 待っているタイトルの反映があればすぐに行い、反映中のものも含めて枠の読み込みまで待つ
async function flushTitle() {
  if (titlePending) {
    clearTimeout(titleTimer);
    applyTitle();
  }
  await titleApplied;
}

function start() {
  if (started) return;
  started = true;
  $("template").addEventListener("change", () => load({ template: $("template").value }));
  $("title").addEventListener("input", () => {
    clearTimeout(titleTimer);
    titlePending = true;
    titleTimer = setTimeout(applyTitle, 400);
  });
  $("save-image").addEventListener("click", saveImage);
  $("copy-image").addEventListener("click", copyImage);
  $("save-html").addEventListener("click", saveHtml);
  $("reset-widths").addEventListener("click", resetWidths);
  $("open-templates").addEventListener("click", openTemplatesFolder);
  window.addEventListener("focus", refreshTemplates);
  for (const radio of document.querySelectorAll('input[name="key-notation"]')) {
    radio.addEventListener("change", () => changeKeyNotation(radio.value));
  }
  $("toast").addEventListener("click", () => ($("toast").hidden = true));
  load({});
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start);
} else {
  start();
}
