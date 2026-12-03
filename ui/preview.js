// セトリ編集・画像化のウィンドウ。Rust 側の関数は Tauri の invoke で呼ぶ（app.rs の PREVIEW_COMMANDS、
// capabilities/preview.json と一致させる）。
// HTML と編集の結果は Rust 側で作る。ここでは入力の受け渡し、表と枠の表示、撮影する範囲だけを扱う。
// 表と枠は受け取った値を描くだけにし、状態（タブ、送信中の編集、書き出し中か）はこのファイルの state で持つ。
"use strict";

// common.js の COMMON_REASONS に、この画面だけの文を足す
const REASONS = {
  ...COMMON_REASONS,
  no_preview: "曲が選ばれていません。メインの画面で曲を選び直してください。",
  template_missing: "テンプレートが見つかりません。",
  export_failed: "セトリを作れませんでした。",
  capture_failed: "画像を撮れませんでした。",
  too_large: "画像が大きすぎます。倍率を 1x にするか、曲を減らしてください。",
  bad_offset: "経過は M:SS か H:MM:SS で、前の曲より後の時間にしてください。",
  bad_value: "BPM は 0 より大きい数で入力してください。",
  bad_format: "書き出しの形式が正しくありません。",
  open_failed: "テンプレートのフォルダを開けませんでした。",
};

// 編集表の列（Rust の edits.rs の EDIT_FIELDS と同じ並び）
const EDIT_FIELDS = ["title", "artist", "album", "genre", "label", "comment", "bpm", "key"];

const state = {
  // 書き出し（画像、HTML、テキスト）の最中なら true。その間は書き出しのボタンを止める
  busy: false,
  // 最後に受け取った要求の番号。古い応答は捨てる
  request: 0,
  // "edit"（編集表）か "image"（画像）
  tab: "image",
  // 送る前の編集（順番に 1 つずつ送る）
  editQueue: [],
  // 編集を送っている途中なら、その完了（送り終えたら null）
  editing: null,
  // 最後に受け取った編集表の行
  rows: [],
  // テキストの形式（{id, label}）
  formats: [],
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
  state.formats = data.formats || [];
  renderControls(data);
  renderEditor(data.tracks || [], data.edited);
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
  const djName = $("dj-name");
  if (document.activeElement !== djName) djName.value = data.djName ?? "";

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

// ---- 編集表 ----

function editInput(row, field, value, edited) {
  const input = document.createElement("input");
  input.type = "text";
  input.spellcheck = false;
  input.value = value;
  input.dataset.index = String(row.index);
  input.dataset.field = field;
  input.dataset.original = value;
  input.classList.toggle("is-edited", edited);
  return input;
}

// 行の数が同じなら、入力欄を作り直さず値だけ書き換える（入力中の欄は触らない）
function renderEditor(rows, edited) {
  state.rows = rows;
  $("reset-edits").disabled = !edited;
  const body = $("edit-body");
  if (body.rows.length !== rows.length) {
    body.textContent = "";
    for (const row of rows) body.append(buildEditRow(row));
    return;
  }
  rows.forEach((row, i) => updateEditRow(body.rows[i], row));
}

function buildEditRow(row) {
  const tr = document.createElement("tr");
  const number = document.createElement("td");
  number.className = "num";
  number.textContent = String(row.index + 1);
  const offset = document.createElement("td");
  offset.className = "time";
  const clock = document.createElement("td");
  clock.className = "time clock";
  tr.append(number, offset, clock);
  for (const field of EDIT_FIELDS) {
    const cell = document.createElement("td");
    cell.className = `field-${field}`;
    cell.append(editInput(row, field, row.values[field] ?? "", row.edited.includes(field)));
    tr.append(cell);
  }
  updateEditRow(tr, row);
  return tr;
}

function updateEditRow(tr, row) {
  tr.classList.toggle("before-base", row.beforeBase);
  tr.classList.toggle("base", row.isBase);
  const offsetCell = tr.cells[1];
  let offsetInput = offsetCell.querySelector("input");
  if (row.offsetEditable && !offsetInput) {
    offsetCell.textContent = "";
    offsetInput = editInput(row, "offset", row.offset, false);
    offsetCell.append(offsetInput);
  } else if (!row.offsetEditable) {
    offsetCell.textContent = row.isBase ? `${row.offset}（基準）` : row.offset;
    offsetInput = null;
  }
  if (offsetInput && document.activeElement !== offsetInput) {
    offsetInput.value = row.offset;
    offsetInput.dataset.original = row.offset;
  }
  offsetCell.classList.toggle("is-shifted", row.shifted);
  tr.cells[2].textContent = row.clock;
  tr.cells[2].classList.toggle("is-shifted", row.shifted);
  EDIT_FIELDS.forEach((field, i) => {
    const input = tr.cells[3 + i].querySelector("input");
    const value = row.values[field] ?? "";
    if (document.activeElement !== input) input.value = value;
    input.dataset.original = value;
    input.classList.toggle("is-edited", row.edited.includes(field));
  });
}

// 入力欄の値が変わったら、編集として送る列に入れる
function onEditChange(event) {
  const input = event.target;
  if (!(input instanceof HTMLInputElement) || input.dataset.field === undefined) return;
  if (input.value === input.dataset.original) return;
  const index = Number(input.dataset.index);
  const field = input.dataset.field;
  queueEdit(field === "offset" ? { index, offset: input.value } : { index, field, value: input.value });
}

function onEditKey(event) {
  const input = event.target;
  if (!(input instanceof HTMLInputElement) || input.dataset.field === undefined) return;
  if (event.key === "Enter") {
    // 下の行の同じ列へ移る（離れたときに change が起きて反映される）
    event.preventDefault();
    const next = $("edit-body").querySelector(
      `input[data-index="${Number(input.dataset.index) + 1}"][data-field="${input.dataset.field}"]`,
    );
    if (next) next.focus();
    else input.blur();
  } else if (event.key === "Escape") {
    input.value = input.dataset.original;
    input.blur();
  }
}

function queueEdit(options) {
  state.editQueue.push(options);
  if (!state.editing) state.editing = sendEdits();
}

// 編集を 1 つずつ順に送る。送り終えたら画像を作り直す
async function sendEdits() {
  let changed = false;
  try {
    while (state.editQueue.length) {
      const options = state.editQueue.shift();
      const result = await call("edit_preview", options);
      if (!result.ok) {
        showToast(reasonText(result.reason), [], true);
        // 受け付けられなかった入力は、最後に受け取った値に戻す
        renderEditor(state.rows, !$("reset-edits").disabled);
        continue;
      }
      changed = true;
      renderEditor(result.tracks, result.edited);
    }
    if (changed) await load({});
  } finally {
    state.editing = null;
  }
}

// 送っている途中の編集があれば、送り終えるまで待つ
async function flushEdits() {
  while (state.editing) await state.editing;
}

function resetEdits() {
  queueEdit({ reset: true });
}

// ---- タブ ----

// 画像のタブを隠すときも、枠は画面の外で描き続ける（大きさを測れるように display:none にはしない）
function setTab(tab) {
  state.tab = tab;
  $("tab-edit").setAttribute("aria-selected", String(tab === "edit"));
  $("tab-image").setAttribute("aria-selected", String(tab === "image"));
  $("editor").hidden = tab !== "edit";
  $("stage").classList.toggle("is-offstage", tab !== "image");
  if (tab === "image") {
    fitFrame();
    drawGrips();
  }
}

// ---- 書き出し ----

function chosenScale() {
  return Number(document.querySelector('input[name="scale"]:checked')?.value || 1);
}

function nextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

// 枠のページ上の位置と大きさ。撮影の間は上のバーを流れの中に戻し、先頭まで戻す。
// 撮影はウィンドウの中身を一瞬切り替えるので、その前に今の見た目の静止画を重ね（freeze_preview）、
// 元の見た目に戻してから外す。保存ではダイアログを閉じるまで重ねたままにする
async function withClip(action) {
  const scrollX = window.scrollX;
  const scrollY = window.scrollY;
  await call("freeze_preview", true);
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
    await nextFrame();
    await call("freeze_preview", false);
  }
}

const EXPORT_BUTTONS = ["save-image", "copy-image", "save-html", "export-button"];

async function run(task) {
  if (state.busy) return;
  state.busy = true;
  for (const id of EXPORT_BUTTONS) $(id).disabled = true;
  try {
    // 入力中の欄があれば確定させ、送っている編集と、待っているタイトルと DJ 名を反映してから書き出す
    if (document.activeElement instanceof HTMLInputElement) document.activeElement.blur();
    await flushEdits();
    await flushHeader();
    await task();
  } finally {
    state.busy = false;
    for (const id of EXPORT_BUTTONS) $(id).disabled = false;
  }
}

// 画像は画像のタブで撮る（編集のタブにいたら切り替えて、描き終えるのを待つ）
async function showImageTab() {
  if (state.tab !== "image") setTab("image");
  await waitFrameLoaded();
  await nextFrame();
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
    await showImageTab();
    const result = await withClip((options) => call("save_preview_image", options));
    report(result, (r) => `画像を保存しました：${r.path}`);
  });
}

function copyImage() {
  return run(async () => {
    await showImageTab();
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

// ---- テキストの形式の書き出し（編集を当てた曲） ----

function openExportMenu() {
  const menu = $("export-menu");
  if (!menu.hidden) {
    closeExportMenu();
    return;
  }
  menu.textContent = "";
  for (const [action, heading] of [
    ["copy", "コピー"],
    ["save", "保存…"],
  ]) {
    const label = document.createElement("div");
    label.className = "menu-label";
    label.textContent = heading;
    menu.append(label);
    for (const format of state.formats) {
      const button = document.createElement("button");
      button.type = "button";
      button.setAttribute("role", "menuitem");
      button.textContent = action === "save" ? `${format.label}…` : format.label;
      button.addEventListener("click", () => {
        closeExportMenu();
        exportText(action, format);
      });
      menu.append(button);
    }
  }
  menu.hidden = false;
  $("export-button").setAttribute("aria-expanded", "true");
  menu.querySelector("button")?.focus();
}

function closeExportMenu() {
  if ($("export-menu").hidden) return;
  $("export-menu").hidden = true;
  $("export-button").setAttribute("aria-expanded", "false");
}

function exportText(action, format) {
  return run(async () => {
    // 呼ぶ名前は tests/ui.rs が拾えるよう、call("名前") の形で書く
    const result =
      action === "copy" ? await call("copy_preview_export", format.id) : await call("save_preview_export", format.id);
    report(result, (r) =>
      action === "copy" ? `${format.label}をコピーしました。` : `${format.label}を保存しました：${r.path}`,
    );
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

// フォルダを開いたら、ウィンドウへ戻ってきたときに 1 回だけ一覧を読み直す（置いたファイルを出すため）
let refreshTemplatesOnFocus = false;

async function openTemplatesFolder() {
  const result = await call("open_templates_folder");
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    return;
  }
  refreshTemplatesOnFocus = true;
}

// フォルダを開いた（openTemplatesFolder）後、ウィンドウへ戻ってきたときに 1 回だけ一覧を読み直す（置いたファイルを出すため）
function refreshTemplates() {
  if (!refreshTemplatesOnFocus) return;
  refreshTemplatesOnFocus = false;
  load({});
}

// ---- 起動 ----

let headerTimer = 0;
// タイトルか DJ 名の入力を反映する前（400 ms 待っている間）なら true
let headerPending = false;
// 最後に始めたタイトルと DJ 名の反映（枠の読み込みまで）の完了
let headerApplied = Promise.resolve();
let started = false;

function applyHeader() {
  headerPending = false;
  headerApplied = load({ title: $("title").value, djName: $("dj-name").value }).then(waitFrameLoaded);
  return headerApplied;
}

function scheduleHeader() {
  clearTimeout(headerTimer);
  headerPending = true;
  headerTimer = setTimeout(applyHeader, 400);
}

// 待っている反映があればすぐに行い、反映中のものも含めて枠の読み込みまで待つ
async function flushHeader() {
  if (headerPending) {
    clearTimeout(headerTimer);
    applyHeader();
  }
  await headerApplied;
}

function start() {
  if (started) return;
  started = true;
  $("template").addEventListener("change", () => load({ template: $("template").value }));
  $("title").addEventListener("input", scheduleHeader);
  $("dj-name").addEventListener("input", scheduleHeader);
  $("tab-edit").addEventListener("click", () => setTab("edit"));
  $("tab-image").addEventListener("click", () => setTab("image"));
  $("edit-body").addEventListener("change", onEditChange);
  $("edit-body").addEventListener("keydown", onEditKey);
  $("reset-edits").addEventListener("click", resetEdits);
  $("export-button").addEventListener("click", openExportMenu);
  document.addEventListener("mousedown", (event) => {
    if (!event.target.closest(".pv-export")) closeExportMenu();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeExportMenu();
  });
  window.addEventListener("blur", closeExportMenu);
  $("save-image").addEventListener("click", saveImage);
  $("copy-image").addEventListener("click", copyImage);
  $("save-html").addEventListener("click", saveHtml);
  $("reset-widths").addEventListener("click", resetWidths);
  $("open-templates").addEventListener("click", openTemplatesFolder);
  window.addEventListener("focus", refreshTemplates);
  $("toast").addEventListener("click", () => ($("toast").hidden = true));
  load({});
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start);
} else {
  start();
}
