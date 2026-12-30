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
  too_large: "画像が大きすぎます。大きさを 1x にするか、曲を減らしてください。",
  bad_offset: "経過は M:SS か H:MM:SS（ずらすなら +0:30 や -15）で、0:00 以降の、前の曲より後の時間にしてください。",
  bad_value: "BPM は 0 より大きい数で入力してください。",
  bad_format: "書き出しの形式が正しくありません。",
  open_failed: "ウィンドウを開けませんでした。",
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
  // 受け付けられた編集の数と、そのうち画像（枠）に入っている分。違えば画像は古い
  editRev: 0,
  shownRev: 0,
  // 送る前の編集（順番に 1 つずつ送る）
  editQueue: [],
  // 編集を送っている途中なら、その完了（送り終えたら null）
  editing: null,
  // 反映していない入力があるかを、アプリに最後に知らせた値（まだなら null）と、知らせている途中か
  typingSent: null,
  typingSending: false,
  // 受け付けられなかった編集の理由。直すか、書き出しを 1 回止めて知らせるまで持つ
  rejected: null,
  // 最後に受け取った編集表の行
  rows: [],
  // 確定済みの編集の履歴。入力中の欄の履歴は WebView2 が持つ
  canUndo: false,
  canRedo: false,
  // テキストの形式（{id, label}）
  formats: [],
  // 画像のタブを離れたときのスクロールの位置
  imageScroll: 0,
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

// 最後に始めた読み直し（テンプレート、列、タイトルなど）の完了
let loading = Promise.resolve(true);
// 順番を待っている読み直し。1 つずつ動かす（並べて動かすと、設定に保存する順が入れ替わりうるため）
const loadQueue = [];
let loadRunning = false;

// 画像と編集表を読み直す。失敗したときだけ false。
// previous は、直前に呼んだ update_preview_layout の結果（保存できたかを一緒に知らせるため）
function load(options = {}, previous) {
  const token = ++state.request;
  const last = loadQueue.at(-1);
  if (last && !last.previous && !previous && canMerge(last.options, options)) {
    // キーを押し続けたときなどに、もう見ない分まで順に作らない
    last.options = { ...last.options, ...options };
    last.token = token;
  } else {
    const item = { options, previous, token };
    item.done = new Promise((resolve) => (item.resolve = resolve));
    loadQueue.push(item);
  }
  loading = loadQueue.at(-1).done;
  if (!loadRunning) runLoads();
  return loading;
}

// 待っている読み直しとまとめてよいか。同じ項目を変えるものどうしと、何も変えない読み直しだけ。
// 隠す列はその時のテンプレートの分として保存されるので、テンプレートの変更とはまとめない
function canMerge(waiting, next) {
  const names = (options) => Object.keys(options).sort().join();
  return !names(waiting) || !names(next) || names(waiting) === names(next);
}

async function runLoads() {
  loadRunning = true;
  while (loadQueue.length) {
    const item = loadQueue.shift();
    let done = false;
    try {
      done = await loadPreview(item);
    } catch (error) {
      // 1 つが失敗しても、待っている分を続ける
      console.error(error);
    }
    item.resolve(done);
  }
  loadRunning = false;
}

// 受け取ったアートワーク（番号の順の blob: の URL）。枠を作り直すたびに画像の文字列を運び、読み直させないため。
// 別の曲で開き直すとページごと読み直されるので、そのときに空になる
const artworkUrls = [];

// 古い WebView2 には Uint8Array.fromBase64 が無い
function decodeBase64(text) {
  if (Uint8Array.fromBase64) return Uint8Array.fromBase64(text);
  const raw = atob(text);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

function keepArtwork(uris) {
  for (const uri of uris) {
    const type = uri.slice("data:".length, uri.indexOf(";"));
    const bytes = decodeBase64(uri.slice(uri.indexOf(",") + 1));
    artworkUrls.push(URL.createObjectURL(new Blob([bytes], { type })));
  }
}

// HTML の目印（Rust の ArtworkLoader::mark）を、画像の URL に置き換える
function fillArtwork(html) {
  return html.replace(/mixliner-artwork:(\d+);/g, (mark, index) => artworkUrls[index] ?? "");
}

async function loadPreview({ options, previous, token }) {
  const rev = state.editRev;
  const data = await call("get_preview", { ...options, artworkKnown: artworkUrls.length });
  // 描かない応答のアートワークも覚える（次からは送られてこない）
  if (data.ok) keepArtwork(data.artwork);
  if (token !== state.request) return true;
  if (!data.ok) {
    showToast(reasonText(data.reason), [], true);
    return false;
  }
  layout.resizable = Boolean(data.resizable);
  layout.templateWidth = data.width;
  layout.widths = data.columnWidths || {};
  trackCount = data.count;
  state.formats = data.formats || [];
  renderControls(data);
  // 読んでいる間に受け付けられた編集があれば、この応答の行は古いかもしれないので、表はそのままにする
  if (rev === state.editRev) renderEditor(data.tracks || [], data);
  state.shownRev = rev;
  showFrame(fillArtwork(data.html), data.width);
  const warnings = [...(data.warnings || [])];
  if (takeUnsaved(data) || (previous && takeUnsaved(previous))) warnings.push(UNSAVED_MESSAGE);
  if (warnings.length) showToast("注意", warnings, true);
  return true;
}

// 始めてある読み直しがすべて済むまで待つ
async function settleLoads() {
  let current;
  do {
    current = loading;
    await current;
  } while (current !== loading);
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

// 見出し（選べない行）で区切り、その下に名前を字下げして並べる。1 段のままなので、↑ ↓ で続けて切り替えられる。
// 見出しと名前はユーザーが付けたものを含むので、プロパティで入れる。
// 選択肢が変わったときだけ作り直す（開いている欄を閉じないため）
let shownTemplates = "";
function renderTemplates(groups, current) {
  const select = $("template");
  const signature = JSON.stringify(groups);
  if (signature !== shownTemplates) {
    shownTemplates = signature;
    select.textContent = "";
    for (const group of groups) {
      const box = document.createElement("optgroup");
      box.label = group.label;
      for (const name of group.names) {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name;
        box.append(option);
      }
      select.append(box);
    }
  }
  select.value = current;
  select.title = current;
  $("gallery-toggle").disabled = !select.options.length;
}

// 列の並びが同じなら、チェックだけを書き換える（操作した欄のフォーカスを残すため）
function renderColumns(columns) {
  const list = $("column-list");
  const boxes = [...list.querySelectorAll("input[type=checkbox]")];
  const same = boxes.length === columns.length && columns.every((column, i) => boxes[i].value === column.id);
  if (same) {
    columns.forEach((column, i) => (boxes[i].checked = !column.hidden));
    return;
  }
  list.textContent = "";
  for (const column of columns) {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.value = column.id;
    box.checked = !column.hidden;
    box.addEventListener("change", () => load({ hiddenColumns: hiddenColumns() }));
    label.append(box, ` ${column.label}`);
    list.append(label);
  }
}

function renderControls(data) {
  renderTemplates(data.templateGroups, data.template);
  renderRejected(data.rejectedTemplates);
  const title = $("title");
  // 入力をまだ送っていない間は、前の値で上書きしない
  if (!headerPending && document.activeElement !== title) title.value = data.title;
  // 既定の名前を欄の中に薄く出すと、入力済みに見える。空の欄は CSS で淡く色づける
  title.title = `空のままだと「${data.defaultTitle}」になります`;
  const djName = $("dj-name");
  if (!headerPending && document.activeElement !== djName) djName.value = data.djName ?? "";

  renderColumns(data.columns);
  $("columns").hidden = data.columns.length === 0 && !layout.resizable;
  $("reset-widths").hidden = !layout.resizable;
  setDisabled([["reset-widths", Object.keys(layout.widths).length === 0]], "columns-button");
}

// 幅は、書き出す画像の幅（倍率を掛けた後）
function updateInfo() {
  const width = Math.round(parseFloat($("frame").style.width) || layout.templateWidth);
  $("info").textContent = `${trackCount} 曲 ・ 幅 ${width * chosenScale()}px`;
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

let ensuring = null;

// 画像を今の編集の内容にし、描き終えるまで待つ。作り直せなければ false（理由は load が知らせる）。
// 編集のタブにいる間は画像を作り直さないので、画像を見せる前と、枠を使う書き出しの前に呼ぶ
function ensureFrame() {
  ensuring ??= updateFrame().finally(() => (ensuring = null));
  return ensuring;
}

async function updateFrame() {
  for (;;) {
    await flushEdits();
    // 待っているタイトルと DJ 名を先に送る（送る前に読み直すと、前の値で欄を上書きするため）
    await flushHeader();
    await settleLoads();
    if (state.shownRev !== state.editRev) {
      if (!(await load({}))) return false;
      continue;
    }
    await waitFrameLoaded();
    // 枠を待つ間に入った編集があれば、もう一度
    if (!state.editing && state.shownRev === state.editRev) return true;
  }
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
  // 列幅をドラッグしている間に枠が替わったら、つまみも作り直すのでドラッグをやめる
  abortResize?.();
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
  // scrollHeight は枠の高さより小さくならないので、いったん縮めてから測る。
  // 縮めるとページのスクロールが先頭へ戻るので、測った後に元の位置へ戻す
  const { scrollX, scrollY } = window;
  frame.style.height = "0px";
  frame.style.height = `${Math.ceil(doc.documentElement.scrollHeight)}px`;
  if (window.scrollX !== scrollX || window.scrollY !== scrollY) window.scrollTo(scrollX, scrollY);
  updateInfo();
}

// ---- 列幅のつまみ ----

const MIN_COLUMN = 24;
// ドラッグの途中なら、幅を当ても保存もせずにやめる関数。
// つかんでいるつまみが文書から外れると、つまみには終わりのイベントが届かないため、枠を替えるときに呼ぶ
let abortResize = null;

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
  // Esc で戻すための、始めた時点の幅
  const initial = { ...widths };
  let finished = false;
  grip.setPointerCapture(event.pointerId);
  grip.classList.add("is-active");
  document.body.classList.add("is-resizing");

  const move = (e) => {
    widths[id] = Math.max(MIN_COLUMN, Math.round(startWidth + e.clientX - startX));
    applyWidths(widths);
    fitFrame();
    moveGrips();
  };
  // 受け取りをやめて、見た目を戻す
  const detach = () => {
    finished = true;
    abortResize = null;
    grip.removeEventListener("pointermove", move);
    grip.removeEventListener("pointerup", end);
    grip.removeEventListener("pointercancel", end);
    grip.removeEventListener("lostpointercapture", end);
    document.removeEventListener("keydown", cancel);
    grip.classList.remove("is-active");
    document.body.classList.remove("is-resizing");
    if (grip.hasPointerCapture(event.pointerId)) grip.releasePointerCapture(event.pointerId);
  };
  // ドラッグを終える（pointerup、pointercancel、lostpointercapture、Esc のどれでも 1 回だけ）。
  // save が false なら、始めた時の幅に戻して保存しない
  const finish = async (save) => {
    if (finished) return;
    detach();
    if (!save) {
      applyWidths(initial);
      fitFrame();
      drawGrips();
      return;
    }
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
  const end = () => finish(true);
  const cancel = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  };
  abortResize = detach;
  grip.addEventListener("pointermove", move);
  grip.addEventListener("pointerup", end);
  grip.addEventListener("pointercancel", end);
  grip.addEventListener("lostpointercapture", end);
  document.addEventListener("keydown", cancel);
}

// 待っている読み直しの後で戻す（テンプレートの変更を追い越すと、前のテンプレートの幅を消すため）
function resetWidths() {
  loading = loading.then(clearWidths);
  return loading;
}

async function clearWidths() {
  const result = await call("update_preview_layout", { reset: true });
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    return false;
  }
  return load({}, result);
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

// 入力欄に新しい値を入れる。入力中の欄は、手を付けていない（元の値のまま）ときだけ入れ替えて全部を選び直す。
// Enter で移った先の欄に、ずらす前の経過が残らないようにするため。
// ほかのウィンドウへ移ると、フォーカスが残ったまま値が送られる。そのときの経過は、ずらした後の経過に入れ替える。
// 文字は、前後の空白を除くなど整えた値が返っても、戻って続きを打てるように、欄を離れるまでそのままにする
function refreshInput(input, value) {
  const { original, sent, field } = input.dataset;
  const active = document.activeElement === input;
  if (active && input.value === sent && field !== "offset") {
    input.dataset.original = sent;
    delete input.dataset.sent;
    return;
  }
  if (!active) {
    input.value = value;
  } else if ((input.value === original || input.value === sent) && input.value !== value) {
    input.value = value;
    input.select();
  }
  input.dataset.original = value;
  delete input.dataset.sent;
}

// 受け付けられなかった編集の欄を、最後に受け取った値に戻す（送ったときのままなら、フォーカスがあっても）。
// 残すと、反映されたように見えるため
function revertInput({ index, field = "offset", value, offset }) {
  const input = $("edit-body").querySelector(`input[data-index="${index}"][data-field="${field}"]`);
  const row = state.rows[index];
  if (!input || !row || input.value !== (value ?? offset)) return;
  input.value = field === "offset" ? row.offset : (row.values[field] ?? "");
  input.dataset.original = input.value;
  delete input.dataset.sent;
  if (document.activeElement === input) input.select();
}

// 行の数が同じなら、入力欄を作り直さず値だけ書き換える（入力中の欄は、手を付けていなければ書き換える）
function renderEditor(rows, history) {
  state.rows = rows;
  if (history) {
    state.canUndo = history.canUndo;
    state.canRedo = history.canRedo;
    setDisabled([["reset-edits", !history.edited]], `tab-${state.tab}`);
  }
  const body = $("edit-body");
  if (body.rows.length !== rows.length) {
    body.textContent = "";
    for (const row of rows) body.append(buildEditRow(row));
  } else {
    rows.forEach((row, i) => updateEditRow(body.rows[i], row));
  }
  updateHistoryButtons();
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
  tr.classList.toggle("before-zero", row.beforeZero);
  tr.classList.toggle("base", row.isBase);
  const offsetCell = tr.cells[1];
  let offsetInput = offsetCell.querySelector("input");
  if (row.offsetEditable && !offsetInput) {
    offsetCell.textContent = "";
    offsetInput = editInput(row, "offset", row.offset, false);
    if (row.isBase) offsetInput.title = "動画や録音の頭に間があるときは、この曲が始まる時間（0:10 など）にします。YouTube と CUE には、書き出すときに 0:00 の行を足します";
    offsetCell.append(offsetInput);
  } else if (!row.offsetEditable) {
    offsetCell.textContent = row.offset;
    offsetInput = null;
  }
  if (offsetInput) refreshInput(offsetInput, row.offset);
  offsetCell.classList.toggle("is-shifted", row.offsetChanged);
  tr.cells[2].textContent = row.clock;
  tr.cells[2].classList.toggle("is-shifted", row.shifted);
  EDIT_FIELDS.forEach((field, i) => {
    const input = tr.cells[3 + i].querySelector("input");
    refreshInput(input, row.values[field] ?? "");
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
  input.dataset.sent = input.value;
  queueEdit(field === "offset" ? { index, offset: input.value } : { index, field, value: input.value });
}

// 入力中は欄の中の文字を戻す。Enter や Tab で確定し次の欄に移った後は、編集表の操作を戻す。
// 欄の中で打ち始める前まで戻っても、直後の Ctrl+Y はその欄の文字に効かせる。
let nativeRedo = null;
function editingCell() {
  const input = document.activeElement;
  return input instanceof HTMLInputElement && input.dataset.field !== undefined && input.value !== input.dataset.original;
}

function updateHistoryButtons() {
  const typing = editingCell();
  const redo = nativeRedo !== null || (!typing && state.canRedo);
  setDisabled([["undo-edit", !typing && !state.canUndo], ["redo-edit", !redo]], `tab-${state.tab}`);
}

function onEditInput(event) {
  const redo = event.inputType === "historyUndo" || (event.inputType === "historyRedo" && document.queryCommandEnabled("redo"));
  nativeRedo = redo ? event.target : null;
  updateHistoryButtons();
  syncTyping();
}

function bindHistoryButton(action) {
  const button = $(`${action}-edit`);
  const inCell = () => editingCell() || (action === "redo" && nativeRedo === document.activeElement);
  // ボタンにフォーカスを移すと change で確定してしまう。入力中だけ欄に残し、キーと同じ履歴を使う。
  button.addEventListener("mousedown", (event) => {
    if (event.button === 0 && inCell()) event.preventDefault();
  });
  button.addEventListener("click", () => {
    if (inCell()) document.execCommand(action);
    else queueEdit({ [action]: true });
  });
}

function onHistoryKey(event) {
  if (state.tab !== "edit" || state.busy || $("reset-dialog").open || !$("export-menu").hidden) return;
  if (isImeKey(event) || !event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
  const key = event.key.toLowerCase();
  if (key !== "z" && key !== "y") return;
  const input = event.target;
  if (isTextField(input)) {
    if (!input.dataset.field || input.value !== input.dataset.original || (key === "y" && nativeRedo === input)) return;
  }
  event.preventDefault();
  const undo = key === "z";
  // 入力確定直後の応答待ちやキーの連打でも、送った編集に続けて順に処理する
  if (state.editing || !$(undo ? "undo-edit" : "redo-edit").disabled) {
    nativeRedo = null;
    queueEdit(undo ? { undo: true } : { redo: true });
  }
}

function onEditKey(event) {
  const input = event.target;
  if (!(input instanceof HTMLInputElement) || input.dataset.field === undefined) return;
  // 変換中の Enter（確定）と Esc（変換の取り消し）では、欄を動かさない
  if (isImeKey(event)) return;
  if (event.altKey || event.ctrlKey || event.metaKey) return;
  const up = event.key === "ArrowUp" || (event.key === "Enter" && event.shiftKey);
  if (up || ((event.key === "ArrowDown" || event.key === "Enter") && !event.shiftKey)) {
    // 上下の行の同じ列へ移る（離れたときに change が起きて反映される）。Tab と同じく、移った先は全部選ぶ
    event.preventDefault();
    const next = $("edit-body").querySelector(
      `input[data-index="${Number(input.dataset.index) + (up ? -1 : 1)}"][data-field="${input.dataset.field}"]`,
    );
    if (next) {
      next.focus();
      next.select();
    } else if (event.key === "Enter") {
      input.blur();
    }
  } else if (event.key === "Escape") {
    // 入力を取り消す。欄からは離れない
    event.preventDefault();
    nativeRedo = null;
    input.value = input.dataset.original;
    input.select();
    updateHistoryButtons();
    syncTyping();
  }
}

function queueEdit(options) {
  state.editQueue.push(options);
  if (!state.editing) state.editing = sendEdits();
}

// 編集を 1 つずつ順に送る。画像のタブなら、送り終えたところで画像を作り直す
// （編集のタブでは見えないので、画像のタブへ移るときに ensureFrame がまとめて作り直す）。
// 作り直している間に入った編集も、残さずに送る
async function sendEdits() {
  try {
    do {
      const before = state.editRev;
      while (state.editQueue.length) await sendEdit(state.editQueue.shift());
      if (state.editRev !== before && state.tab === "image") await load({});
    } while (state.editQueue.length);
  } finally {
    state.editing = null;
    syncTyping();
  }
}

async function sendEdit(options) {
  const result = await call("edit_preview", options);
  if (!result.ok) {
    state.rejected = result.reason;
    showToast(reasonText(result.reason), [], true);
    revertInput(options);
    renderEditor(state.rows);
    return;
  }
  state.rejected = null;
  state.editRev++;
  renderEditor(result.tracks, result);
}

// 編集表に、まだ反映していない入力があるか
function hasPendingInput() {
  if (state.editing) return true;
  return [...$("edit-body").querySelectorAll("input")].some((input) => input.value !== input.dataset.original);
}

// 反映していない入力があるかを知らせる（閉じる前に、アプリの側が確かめるため）。
// 順番が入れ替わらないように 1 つずつ送り、送る間に変わっていたら送り直す
async function syncTyping() {
  if (state.typingSending) return;
  state.typingSending = true;
  try {
    while (hasPendingInput() !== state.typingSent) {
      const typing = hasPendingInput();
      const result = await call("set_preview_typing", typing);
      if (!result.ok) return;
      state.typingSent = typing;
    }
  } finally {
    state.typingSending = false;
  }
}

// 送っている途中の編集があれば、送り終えるまで待つ
async function flushEdits() {
  while (state.editing) await state.editing;
}

// まとめて元に戻すときは、確かめてから 1 操作として記録する
async function resetEdits() {
  if ((await askDialog($("reset-dialog"), $("reset-cancel"))) !== "reset") return;
  queueEdit({ reset: true });
}

// ---- タブ ----

// 画像のタブを隠すときも、枠は画面の外で描き続ける（大きさを測れるように display:none にはしない）
function setTab(tab) {
  closeGallery();
  if (state.tab === "image" && tab !== "image") state.imageScroll = window.scrollY;
  const back = tab === "image" && state.tab !== "image";
  state.tab = tab;
  for (const id of ["edit", "image"]) {
    $(`tab-${id}`).setAttribute("aria-selected", String(tab === id));
    // Tab キーでは選んでいるタブだけに止まる。隣へは ← → で移る
    $(`tab-${id}`).tabIndex = tab === id ? 0 : -1;
  }
  $("editor").hidden = tab !== "edit";
  // 画像だけの設定は、編集のタブでは出さない
  closeColumns();
  $("image-fields").hidden = tab !== "image";
  $("stage").classList.toggle("is-offstage", tab !== "image");
  if (tab === "image") {
    fitFrame();
    drawGrips();
    if (back) window.scrollTo(window.scrollX, state.imageScroll);
    // 編集のタブで直した分を画像に入れる
    if (state.shownRev !== state.editRev) ensureFrame();
  }
}

// タブの ← →
function onTabKey(event) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  event.preventDefault();
  const tab = event.key === "ArrowLeft" ? "edit" : "image";
  if (state.tab !== tab) setTab(tab);
  $(`tab-${tab}`).focus();
}

// ---- 書き出し ----

function chosenScale() {
  return Number($("scale").value);
}

function nextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

// 枠のページ上の位置と大きさ。撮影の間は上のバーを流れの中に戻し、先頭まで戻す。
// 撮影はウィンドウの中身を一瞬切り替えるので、その前に今の見た目の静止画を重ね（freeze_preview）、
// 元の見た目に戻してから外す。保存ではダイアログを閉じるまで重ねたままにする
async function withClip(action) {
  // 選択の色が画像に写らないよう、ページと枠の中の選択を外す
  window.getSelection()?.removeAllRanges();
  $("frame").contentWindow?.getSelection()?.removeAllRanges();
  const scrollX = window.scrollX;
  const scrollY = window.scrollY;
  await call("freeze_preview", true);
  // 撮る間は表示の幅が枠まで広がる。上のバーの折り返しが変わって枠がずれないよう、今の幅にとどめる
  document.body.style.width = `${document.documentElement.clientWidth}px`;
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
    document.body.style.width = "";
    window.scrollTo(scrollX, scrollY);
    await nextFrame();
    await call("freeze_preview", false);
  }
}

const EXPORT_BUTTONS = ["save-image", "copy-image", "share-image", "export-button"];

async function run(task) {
  if (state.busy) return;
  state.busy = true;
  closeGallery();
  closeColumns();
  // ボタンを止めるとフォーカスが外れるので、終わったら押したボタンへ戻す
  const focused = document.activeElement;
  for (const id of EXPORT_BUTTONS) $(id).disabled = true;
  try {
    // 入力中の欄があれば確定させ、送っている編集と、待っているタイトルと DJ 名を反映してから書き出す
    if (document.activeElement instanceof HTMLInputElement) document.activeElement.blur();
    await flushEdits();
    // 直前に直した値が受け付けられていなければ、書き出しを 1 回止めて知らせる
    // （そのまま進むと、書き出しの知らせがエラーの知らせを消し、直っていないことに気づけないため）
    if (state.rejected !== null) {
      const reason = state.rejected;
      state.rejected = null;
      showToast("直した値が受け付けられなかったので、書き出しを止めました。元の値のままでよければ、もう一度押してください。", [
        reasonText(reason),
      ], true);
      return;
    }
    await flushHeader();
    // テンプレートや列を変えた直後なら、その内容になってから書き出す
    await settleLoads();
    await task();
  } finally {
    state.busy = false;
    for (const id of EXPORT_BUTTONS) $(id).disabled = false;
    if (EXPORT_BUTTONS.includes(focused?.id) && document.activeElement === document.body) {
      focused.focus({ preventScroll: true });
    }
  }
}

// 画像は画像のタブで撮る（編集のタブにいたら切り替えて、描き終えるのを待つ）。最新の画像を出せなければ false
async function showImageTab() {
  if (state.tab !== "image") setTab("image");
  if (!(await ensureFrame())) return false;
  await nextFrame();
  return true;
}

function saveImage() {
  return run(async () => {
    if (!(await showImageTab())) return;
    const result = await withClip((options) => call("save_preview_image", options));
    report(result, (r) => `画像を保存しました：${r.path}`);
  });
}

// 見本も元の枠と同じ sandbox の中に置く。全体が縦に長いときは先頭だけを見せる。
function shareThumbnail() {
  const frame = $("frame");
  const sample = frame.cloneNode(false);
  sample.removeAttribute("id");
  sample.scrolling = "no";
  const scale = 120 / Math.max(1, frame.offsetWidth);
  sample.style.transform = `scale(${scale})`;
  sample.style.top = `${Math.max(0, (64 - frame.offsetHeight * scale) / 2)}px`;
  // 列幅は読み込み後に当てるので、srcdoc だけには含まれない。
  if (layout.applied) {
    sample.onload = () => {
      const doc = sample.contentDocument;
      const source = frameDoc();
      if (!source || !doc?.body) return;
      for (const selector of ["body", "table", "thead th[data-col]"]) {
        const originals = source.querySelectorAll(selector);
        doc.querySelectorAll(selector).forEach((item, i) => {
          if (originals[i]) item.style.cssText = originals[i].style.cssText;
        });
      }
    };
  }
  return sample;
}

function copyPreviewImage() {
  return withClip((options) => call("copy_preview_image", options));
}

function copyImage() {
  return run(async () => {
    if (!(await showImageTab())) return;
    report(await copyPreviewImage(), () => "画像をコピーしました。");
  });
}

function showShare() {
  return run(async () => {
    if (!(await showImageTab())) return;
    const draft = ImageShare.setlist($("title").value, trackCount);
    await ImageShare.show(draft, state.editRev, [{ thumbnail: shareThumbnail() }], copyPreviewImage);
    // 投稿先から戻ったときは、見本とコピーする画像が変わらないように閉じてから読み直す。
    if (refreshAfterShare) {
      refreshAfterShare = false;
      await refreshTemplates();
    }
  });
}

function saveHtml() {
  return run(async () => {
    // 列の幅は枠の中で測るので、枠を最新にしてから読む
    if (!(await ensureFrame())) return;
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

// ---- ボタンの下に開くもの（ほかの形式、表示する項目） ----

// 開いた面がウィンドウの右からはみ出すなら、その分だけ左へ寄せる
function keepInside(panel) {
  panel.style.left = "";
  const over = panel.getBoundingClientRect().right - (document.documentElement.clientWidth - 4);
  if (over > 0) panel.style.left = `${-Math.ceil(over)}px`;
}

// 表示する項目は、続けて変えられるように、選んでも閉じない
function toggleColumns(event) {
  const panel = $("columns-panel");
  if (!panel.hidden) {
    closeColumns();
    return;
  }
  panel.hidden = false;
  keepInside(panel);
  $("columns-button").setAttribute("aria-expanded", "true");
  // キーで押したクリックは detail が 0
  const first = event.detail === 0 ? panel.querySelector("input, button:not(:disabled)") : null;
  (first ?? panel).focus({ preventScroll: true });
}

function closeColumns() {
  const panel = $("columns-panel");
  if (panel.hidden) return;
  const hadFocus = panel.contains(document.activeElement);
  panel.hidden = true;
  $("columns-button").setAttribute("aria-expanded", "false");
  if (hadFocus) $("columns-button").focus({ preventScroll: true });
}

function onColumnsKey(event) {
  if (event.key !== "Escape" || $("columns-panel").hidden) return;
  event.preventDefault();
  closeColumns();
}

// Tab で外へ出たら閉じる（ウィンドウを離れたときは移り先が無いので、開いたままにする）
function onColumnsLeave(event) {
  if (event.relatedTarget && !$("columns").contains(event.relatedTarget)) closeColumns();
}

// ---- 画像のほかの形式の書き出し（編集を当てた曲） ----

function openExportMenu(event) {
  const menu = $("export-menu");
  if (!menu.hidden) {
    closeExportMenu();
    return;
  }
  menu.textContent = "";
  for (const [action, heading] of [
    ["copy", "コピー"],
    ["save", "ファイルに保存"],
  ]) {
    if (menu.children.length) {
      const separator = document.createElement("div");
      separator.className = "menu-sep";
      menu.append(separator);
    }
    menu.append(menuLabel(heading));
    for (const format of state.formats) {
      const text = action === "save" ? `${format.label}…` : format.label;
      menu.append(menuButton(text, false, () => exportText(action, format), closeExportMenu));
    }
  }
  menu.append(menuButton("HTML セトリ…", false, saveHtml, closeExportMenu));
  menu.hidden = false;
  keepInside(menu);
  $("export-button").setAttribute("aria-expanded", "true");
  // キーで押したクリックは detail が 0
  focusMenu(menu, event.detail === 0);
}

function closeExportMenu() {
  const menu = $("export-menu");
  if (menu.hidden) return;
  const hadFocus = menu.contains(document.activeElement);
  menu.hidden = true;
  $("export-button").setAttribute("aria-expanded", "false");
  if (hadFocus) $("export-button").focus({ preventScroll: true });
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

// ---- テンプレートを見本から選ぶ ----

// 管理の画面と同じ架空の 12 曲。設定や編集内容に触れる get_preview は選択が決まるまで呼ばない。
// 画面の近くの見本だけを用意し、外れた枠は破棄する。閉じた後や絞り込み前の応答は使わない。
const gallery = { visible: new Set(), waiting: new Set(), loading: 0, observer: null, sizes: null };

function fitSample(box) {
  const frame = box.querySelector("iframe");
  if (!frame || !box.clientWidth) return;
  const scale = box.clientWidth / Number(frame.width);
  frame.style.transform = `scale(${scale})`;
  frame.height = Math.ceil(box.clientHeight / scale);
}

async function showSample(item) {
  gallery.loading++;
  const box = item.firstElementChild;
  try {
    const result = await call("show_template", item.value);
    if (!gallery.visible.has(item)) return;
    if (!result.ok) {
      box.textContent = reasonText(result.reason);
      return;
    }
    const frame = document.createElement("iframe");
    frame.setAttribute("sandbox", "allow-same-origin");
    frame.tabIndex = -1;
    frame.title = item.value;
    frame.scrolling = "no";
    frame.width = result.width;
    // 1px の点を繰り返すフィルターは縮小してから描くと文字が消える。原寸で描いた枠を縮める。
    if (result.html.includes("<feTile")) frame.style.willChange = "transform";
    frame.srcdoc = result.html;
    box.replaceChildren(frame);
    item.lastElementChild.textContent = `${item.dataset.group}　${result.width}px`;
    gallery.sizes.observe(box);
    fitSample(box);
  } finally {
    gallery.loading--;
    fillSamples();
  }
}

function fillSamples() {
  while (gallery.loading < 3 && gallery.waiting.size) {
    const item = gallery.waiting.values().next().value;
    gallery.waiting.delete(item);
    showSample(item);
  }
}

function filterGallery() {
  const normalize = (value) => value.normalize("NFKC").toLowerCase().trim();
  const words = normalize($("gallery-search").value).split(/\s+/);
  const group = $("gallery-group").value;
  const grid = $("gallery-grid");
  let count = 0;
  for (const item of grid.children) {
    const name = normalize(`${item.value} ${item.dataset.group}`);
    item.hidden = (group && item.dataset.group !== group) || !words.every((word) => name.includes(word));
    if (!item.hidden) count++;
  }
  grid.scrollTop = 0;
  $("gallery-empty").hidden = count !== 0;
  $("gallery-count").textContent = `${count} / ${grid.childElementCount} 種`;
}

function openGallery() {
  if (state.busy || state.tab !== "image") return;
  closeColumns();
  const grid = $("gallery-grid");
  const group = $("gallery-group");
  const previous = group.value;
  group.replaceChildren(new Option("すべての分類", ""));
  for (const section of $("template").children) {
    group.append(new Option(section.label, section.label, false, section.label === previous));
    for (const option of section.children) {
      const item = document.createElement("button");
      item.type = "button";
      item.value = option.value;
      item.dataset.group = section.label;
      item.setAttribute("aria-pressed", String(option.selected));
      const box = document.createElement("span");
      box.className = "pv-sample";
      box.setAttribute("aria-hidden", "true");
      const name = document.createElement("strong");
      name.textContent = item.title = option.value;
      const label = document.createElement("small");
      label.textContent = section.label;
      item.append(box, name, label);
      grid.append(item);
      gallery.observer.observe(item);
    }
  }
  $("gallery").hidden = false;
  $("gallery-toggle").setAttribute("aria-expanded", "true");
  $("stage").inert = true;
  filterGallery();
  $("gallery-search").focus({ preventScroll: true });
  $("gallery-search").select();
}

function closeGallery() {
  if ($("gallery").hidden) return;
  if ($("gallery").contains(document.activeElement)) $("gallery-toggle").focus({ preventScroll: true });
  $("gallery").hidden = true;
  $("gallery-toggle").setAttribute("aria-expanded", "false");
  $("stage").inert = false;
  gallery.observer.disconnect();
  gallery.sizes.disconnect();
  gallery.waiting.clear();
  gallery.visible.clear();
  $("gallery-grid").replaceChildren();
}

function bindGallery() {
  const grid = $("gallery-grid");
  gallery.sizes = new ResizeObserver((entries) => entries.forEach(({ target }) => fitSample(target)));
  gallery.observer = new IntersectionObserver((entries) => {
    for (const { target, isIntersecting } of entries) {
      if (!target.isConnected) continue;
      if (isIntersecting) {
        gallery.visible.add(target);
        gallery.waiting.add(target);
      } else {
        gallery.visible.delete(target);
        gallery.waiting.delete(target);
        gallery.sizes.unobserve(target.firstElementChild);
        target.firstElementChild.replaceChildren();
      }
    }
    fillSamples();
  }, { root: grid, rootMargin: "120px 0px" });
  $("gallery-toggle").addEventListener("click", () => $("gallery").hidden ? openGallery() : closeGallery());
  $("gallery-close").addEventListener("click", closeGallery);
  $("gallery-search").addEventListener("input", filterGallery);
  $("gallery-search").addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || isImeKey(event)) return;
    const items = grid.querySelectorAll("button:not([hidden])");
    if (items.length === 1) items[0].click();
  });
  $("gallery-clear").addEventListener("click", () => {
    $("gallery-search").value = "";
    $("gallery-group").value = "";
    filterGallery();
    $("gallery-search").focus();
  });
  $("gallery-group").addEventListener("change", filterGallery);
  grid.addEventListener("click", (event) => {
    const item = event.target.closest("button");
    if (!item) return;
    closeGallery();
    $("template").value = item.value;
    load({ template: item.value });
  });
  document.addEventListener("keydown", (event) => {
    if ($("gallery").hidden || isImeKey(event) || event.defaultPrevented) return;
    if (event.key === "Escape") {
      event.preventDefault();
      closeGallery();
    }
  });
}

// ---- テンプレートの管理 ----

// 今のテンプレートを選んだ状態で、管理のウィンドウを開く
async function manageTemplate() {
  closeGallery();
  const result = await call("manage_template", $("template").value);
  if (!result.ok) showToast(reasonText(result.reason), [], true);
}

// ウィンドウへ戻ってきたとき、テンプレートが足されたり変わったりしていれば読み直す
let refreshAfterShare = false;
async function refreshTemplates() {
  if (document.querySelector(".share-dialog[open]")) {
    refreshAfterShare = true;
    return;
  }
  const result = await call("templates_changed");
  if (result.ok && result.changed) {
    closeGallery();
    load({});
  }
}

// ---- 起動 ----

let headerTimer = 0;
// タイトルか DJ 名の入力を反映する前（400 ms 待っている間）なら true
let headerPending = false;
// 最後に始めたタイトルと DJ 名の反映（枠の読み込みまで）の完了
let headerApplied = Promise.resolve();
function applyHeader() {
  headerPending = false;
  headerApplied = load({ title: $("title").value, djName: $("dj-name").value }).then(waitFrameLoaded);
  return headerApplied;
}

// 変換中は、確定（compositionend）してから反映する（途中の文字で画像を作り直さない）
function scheduleHeader(event) {
  clearTimeout(headerTimer);
  headerPending = true;
  if (event.isComposing) return;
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

// 上のバーの高さ（幅が狭いと折り返して変わる）を CSS に渡す。編集の表の高さと、隠れない位置までのスクロールに使う
function watchBarHeight() {
  const bar = document.querySelector(".pv-bar");
  new ResizeObserver(() => {
    document.documentElement.style.setProperty("--bar-height", `${bar.offsetHeight}px`);
  }).observe(bar);
}

function start() {
  guardBrowserBehavior();
  watchBarHeight();
  // 描画プロセスが落ちて読み直されたときに、前の画面で知らせた「入力中」が残らないようにする
  syncTyping();
  setTab(state.tab);
  $("template").addEventListener("change", () => {
    closeGallery();
    load({ template: $("template").value });
  });
  bindGallery();
  for (const id of ["title", "dj-name"]) {
    $(id).addEventListener("input", scheduleHeader);
    $(id).addEventListener("compositionend", scheduleHeader);
  }
  $("tab-edit").addEventListener("click", () => setTab("edit"));
  $("tab-image").addEventListener("click", () => setTab("image"));
  document.querySelector(".pv-tabs").addEventListener("keydown", onTabKey);
  $("edit-body").addEventListener("input", onEditInput);
  $("edit-body").addEventListener("focusout", () => {
    nativeRedo = null;
    updateHistoryButtons();
  });
  $("edit-body").addEventListener("change", onEditChange);
  $("edit-body").addEventListener("keydown", onEditKey);
  document.addEventListener("keydown", onHistoryKey);
  bindHistoryButton("undo");
  bindHistoryButton("redo");
  $("reset-edits").addEventListener("click", resetEdits);
  $("reset-cancel").addEventListener("click", () => $("reset-dialog").close());
  $("export-button").addEventListener("click", openExportMenu);
  $("export-menu").addEventListener("keydown", (event) => menuListKey(event, $("export-menu"), closeExportMenu));
  $("export-menu").addEventListener("mouseleave", () => {
    if (!$("export-menu").hidden) focusMenu($("export-menu"), false);
  });
  document.addEventListener("mousedown", (event) => {
    if (!$("export-button").parentElement.contains(event.target)) closeExportMenu();
    if (!$("columns").contains(event.target)) closeColumns();
  });
  $("columns-button").addEventListener("click", toggleColumns);
  $("columns").addEventListener("keydown", onColumnsKey);
  $("columns").addEventListener("focusout", onColumnsLeave);
  $("scale").addEventListener("change", updateInfo);
  window.addEventListener("blur", closeExportMenu);
  window.addEventListener("resize", () => {
    closeExportMenu();
    closeColumns();
  });
  $("save-image").addEventListener("click", saveImage);
  $("copy-image").addEventListener("click", () => copyImage());
  $("share-image").addEventListener("click", showShare);
  $("reset-widths").addEventListener("click", resetWidths);
  $("manage-template").addEventListener("click", manageTemplate);
  window.addEventListener("focus", refreshTemplates);
  bindToast();
  load({});
}

onReady(start);
