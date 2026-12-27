// テンプレートの管理のウィンドウ。Rust 側の関数は Tauri の invoke で呼ぶ（app/mod.rs の TEMPLATES_COMMANDS、
// capabilities/templates.json と一致させる）。依頼文、答えの読み取り、見本の HTML は Rust 側で作る。
// ここでは、一覧と見本の表示、入力の受け渡し、ダイアログだけを扱う。
"use strict";

// common.js の COMMON_REASONS に、この画面だけの文を足す
const REASONS = {
  ...COMMON_REASONS,
  template_missing: "テンプレートが見つかりません。",
  export_failed: "見本を作れませんでした。",
  open_failed: "フォルダを開けませんでした。",
  read_failed: "ファイルを読めませんでした。",
  too_large: "ファイルが大きすぎます（1 MiB まで）。",
  not_utf8: "文字コードが UTF-8 ではないため読めません。",
  bad_name: "使えない名前です。64 文字までで、/ \\ : * ? \" < > | は使えません。",
  bundled_name: "同梱のテンプレートと同じ名前は使えません。",
  exists: "同じ名前のテンプレートがもうあります。",
  bad_template: "テンプレートとして使えません。",
  delete_failed: "削除できませんでした。",
};

// 変えたいことの例（ボタンの名前と、入力欄に足す文）
const EXAMPLES = [
  ["色", "全体の色を、濃い紺の地に白い文字、目立たせる色は水色にしてください。"],
  ["雰囲気", "夏の海辺のパーティーのフライヤーのような雰囲気にしてください。"],
  ["文字の大きさ", "曲名をもっと大きく、アーティスト名は小さく控えめにしてください。"],
  ["スマホ向けの縦長", "スマートフォンで見やすいように、幅を 720px にして、文字を大きめにしてください。"],
  ["出す項目", "BPM とキーも、最初から出してください。"],
  ["ロゴ風の題名", "タイトルを、ロゴのような大きい飾り文字にしてください。"],
  ["添付した画像に合わせる", "この会話に付けた画像の、色と雰囲気に合わせてください。"],
];

const HTML_ACTIONS = [
  ["HTML をコピー", () => exportHtml("copy")],
  ["HTML をファイルに保存…", () => exportHtml("save")],
];

const state = {
  // 選んでいるテンプレートの名前と、その見本を受け取ったときの情報（まだなら null）
  selected: null,
  shown: null,
  // 見本の枠に出している HTML
  html: null,
  // 最後に受け取った一覧
  groups: [],
  rejected: [],
  // 保存や削除の最中なら true
  busy: false,
  // 取り込みのダイアログ：確かめた答え（まだか、使えないなら null）、名前を手で直したか、選んだファイルの名前
  checked: null,
  nameTouched: false,
  fileName: "",
  // ファイルを選ぶダイアログを出している間 true
  picking: false,
};

// ---- 見本の枠 ----

// 枠を、入れ物の幅に収まるように縮める（大きくはしない。「実際の大きさ」を押している間は縮めない）
function fitSample(frame) {
  const box = frame.parentElement;
  const width = Number(frame.dataset.width) || 0;
  const doc = frame.contentDocument;
  if (!width || !doc?.body || !box.clientWidth) return;
  frame.style.width = `${width}px`;
  const wide = Math.max(width, Math.ceil(doc.documentElement.scrollWidth));
  frame.style.width = `${wide}px`;
  // scrollHeight は枠の高さより小さくならないので、いったん縮めてから測る
  const top = box.scrollTop;
  frame.style.height = "0px";
  const height = Math.ceil(doc.documentElement.scrollHeight);
  const scale = box.classList.contains("is-actual") ? 1 : Math.min(1, box.clientWidth / wide);
  frame.style.height = `${height}px`;
  frame.style.transform = `scale(${scale})`;
  // transform は場所の大きさを変えないので、余った分を詰める
  frame.style.marginRight = `${wide * (scale - 1)}px`;
  frame.style.marginBottom = `${height * (scale - 1)}px`;
  frame.style.marginLeft = `${Math.max(0, (box.clientWidth - wide * scale) / 2)}px`;
  box.scrollTop = top;
}

// 見本を、幅に合わせるか、実際の大きさで見せるか
function bindZoom(button, frame) {
  button.addEventListener("click", () => {
    const actual = frame.parentElement.classList.toggle("is-actual");
    button.setAttribute("aria-pressed", String(actual));
    fitSample(frame);
  });
}

function showSample(frame, html, width) {
  frame.dataset.width = String(width);
  frame.onload = () => {
    const doc = frame.contentDocument;
    if (doc?.documentElement) doc.documentElement.style.overflow = "hidden";
    frame.parentElement.scrollTo(0, 0);
    fitSample(frame);
  };
  frame.srcdoc = html;
}

// ---- 一覧 ----

function matches(name, label, words) {
  const text = `${name} ${label}`.toLowerCase();
  return words.every((word) => text.includes(word));
}

// 絞り込みの後に見えている名前（一覧の順）
function visibleNames() {
  return [...$("list").querySelectorAll(".tm-item")].map((item) => item.dataset.name);
}

// 名前と見出しはユーザーが付けたものを含むので、textContent で入れる
function renderList() {
  const list = $("list");
  const top = list.scrollTop;
  const words = $("filter").value.toLowerCase().split(/\s+/).filter(Boolean);
  list.textContent = "";
  const heading = (text) => {
    const p = document.createElement("p");
    p.className = "tm-group";
    p.setAttribute("role", "presentation");
    p.textContent = text;
    list.append(p);
  };
  for (const group of state.groups) {
    const names = group.names.filter((name) => matches(name, group.label, words));
    if (!names.length) continue;
    heading(group.label);
    for (const name of names) {
      const item = document.createElement("div");
      item.className = "tm-item";
      item.id = `item-${list.childElementCount}`;
      item.dataset.name = name;
      item.setAttribute("role", "option");
      item.setAttribute("aria-selected", String(name === state.selected));
      item.textContent = name;
      item.title = name;
      list.append(item);
    }
  }
  const rejected = state.rejected.filter((file) => matches(file.name, "使えないファイル", words));
  if (rejected.length) {
    heading("使えないファイル");
    for (const file of rejected) {
      const item = document.createElement("div");
      item.className = "tm-rejected";
      item.textContent = file.name;
      const reason = document.createElement("small");
      reason.textContent = file.reason;
      item.append(reason);
      list.append(item);
    }
  }
  if (!list.childElementCount) {
    const empty = document.createElement("div");
    empty.className = "tm-empty";
    empty.textContent = "当てはまるものがありません";
    list.append(empty);
  }
  list.scrollTop = top;
  markSelected();
}

function markSelected() {
  let active = "";
  for (const item of $("list").querySelectorAll(".tm-item")) {
    const selected = item.dataset.name === state.selected;
    item.setAttribute("aria-selected", String(selected));
    if (selected) active = item.id;
  }
  if (active) $("list").setAttribute("aria-activedescendant", active);
  else $("list").removeAttribute("aria-activedescendant");
}

function revealSelected() {
  $("list").querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
}

// 押し続けて選択を動かしても、描くのは最後の 1 つだけにする
const showTemplate = newestOnly((name) => call("show_template", name));

// 読み直しで同じものを選び直すときは、一覧のスクロールの位置を変えない
async function select(name) {
  const moved = name !== state.selected;
  state.selected = name;
  markSelected();
  if (moved) revealSelected();
  const data = await showTemplate(name);
  // 追い越されたか、待つ間に選び直された分は出さない
  if (!data || name !== state.selected) return;
  if (!data.ok) {
    showToast(reasonText(data.reason), [], true);
    return;
  }
  state.shown = data;
  $("name").textContent = data.name;
  $("kind").textContent = [
    data.own ? "自分のテンプレート" : "同梱のテンプレート",
    `幅 ${data.width}px`,
    ...(data.replacesBundled ? ["同じ名前の同梱のものの代わりに使われています"] : []),
  ].join(" ・ ");
  $("rename").hidden = !data.own;
  $("delete").hidden = !data.own;
  // 読み直しても中身が同じなら、描き直さない（見ている位置を保つため）
  if (state.html === data.html) return;
  state.html = data.html;
  showSample($("sample"), data.html, data.width);
}

// マウスのボタンが離れ、click が届くまで待つ（押していなければすぐ）
let pointerHeld = false;
function pointerReleased() {
  if (!pointerHeld) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => setTimeout(resolve);
    window.addEventListener("pointerup", done, { once: true });
    window.addEventListener("pointercancel", done, { once: true });
    window.addEventListener("blur", done, { once: true });
  });
}

// 最後に描いた一覧の中身
let listed = "";

// 一覧を読み直す。wanted を選ぶ（省くと、今の選択のまま）
async function loadTemplates(wanted) {
  const data = await call("get_templates");
  if (!data.ok) {
    showToast(reasonText(data.reason), [], true);
    return;
  }
  // 中身が同じなら作り直さない。ウィンドウに戻るクリックの途中で作り直すと、押した項目が消えてクリックが効かない
  const list = JSON.stringify([data.groups, data.rejected]);
  if (list !== listed) {
    await pointerReleased();
    listed = list;
    state.groups = data.groups;
    state.rejected = data.rejected;
    renderList();
  }
  // 待つ間に選び直されていれば、それを使う
  const names = data.groups.flatMap((group) => group.names);
  const target = [data.focus, wanted, state.selected, data.current, "default"].find((name) => names.includes(name));
  // 絞り込みで隠れるものを選ぶときは、絞り込みを外す
  if ((data.focus || wanted) && $("filter").value && !visibleNames().includes(target)) {
    $("filter").value = "";
    renderList();
  }
  if (!target) return;
  const selecting = select(target);
  // ほかのウィンドウから選ばれたものや、保存したものは、もう選んであっても見える所へ出す
  if (data.focus || wanted) revealSelected();
  await selecting;
}

function onListKey(event) {
  if (event.altKey || event.ctrlKey || isImeKey(event)) return;
  const names = visibleNames();
  if (!names.length) return;
  const last = names.length - 1;
  const at = names.indexOf(state.selected);
  const page = Math.max(1, Math.floor($("list").clientHeight / 28) - 1);
  const target = {
    ArrowDown: Math.min(last, at + 1),
    ArrowUp: Math.max(0, at - 1),
    PageDown: Math.min(last, at + page),
    PageUp: Math.max(0, at - page),
    Home: 0,
    End: last,
  }[event.key];
  if (target === undefined) return;
  event.preventDefault();
  if (names[target] !== state.selected) {
    select(names[target]);
  } else if (target === last && event.key !== "ArrowUp" && event.key !== "PageUp" && event.key !== "Home") {
    // 最後の項目の下にある「使えないファイル」まで見せる
    $("list").scrollTop = $("list").scrollHeight;
  }
}

// 絞り込みを変えたら、結果を先頭から見せる。空にしたら、選んでいるものを見せる
function onFilterInput() {
  renderList();
  $("list").scrollTop = 0;
  if (!$("filter").value) revealSelected();
}

function onFilterKey(event) {
  if (isImeKey(event)) return;
  if (event.key === "Escape" && $("filter").value) {
    event.preventDefault();
    $("filter").value = "";
    onFilterInput();
  } else if (event.key === "ArrowDown" || event.key === "Enter") {
    event.preventDefault();
    const names = visibleNames();
    $("list").focus();
    if (names.length && !names.includes(state.selected)) select(names[0]);
  }
}

// ---- 頼み方 ----

const ACTIONS = ["copy-prompt", "save-prompt", "import", "rename", "delete", "html-button"];

// ボタンの処理を 1 つずつ行う。終わったら、押したボタン（隠れたら一覧）へフォーカスを戻す
async function run(task) {
  if (state.busy || !state.selected) return;
  state.busy = true;
  const focused = document.activeElement;
  for (const id of ACTIONS) $(id).disabled = true;
  try {
    await task();
  } finally {
    state.busy = false;
    for (const id of ACTIONS) $(id).disabled = false;
    if (document.activeElement === document.body) focused?.focus({ preventScroll: true });
    if (document.activeElement === document.body) $("list").focus({ preventScroll: true });
  }
}

function addExample(text) {
  const box = $("request");
  const before = box.value.trimEnd();
  box.value = before ? `${before}\n${text}` : text;
  box.focus();
  box.setSelectionRange(box.value.length, box.value.length);
  box.scrollTop = box.scrollHeight;
}

function promptOptions() {
  return { name: state.selected, request: $("request").value };
}

function copyPrompt() {
  return run(async () => {
    const written = $("request").value.trim() !== "";
    report(await call("copy_template_prompt", promptOptions()), () =>
      written
        ? "依頼文をコピーしました。ChatGPT などに貼り付けて送り、返ってきた答えを 3 で取り込んでください。"
        : "依頼文をコピーしました。貼り付けた後、「変えたいこと」の所を書いてから送ってください。",
    );
  });
}

function savePrompt() {
  return run(async () => {
    report(await call("save_template_prompt", promptOptions()), (r) => `依頼文を保存しました：${r.path}`);
  });
}

function exportHtml(action) {
  return run(async () => {
    // 呼ぶ名前は tests/ui.rs が拾えるよう、call("名前") の形で書く
    const result =
      action === "copy"
        ? await call("copy_template_html", state.selected)
        : await call("save_template_html", state.selected);
    report(result, (r) => (action === "copy" ? "HTML をコピーしました。" : `HTML を保存しました：${r.path}`));
  });
}

function openHtmlMenu(event) {
  const menu = $("html-menu");
  if (!menu.hidden) {
    closeHtmlMenu();
    return;
  }
  menu.textContent = "";
  for (const [label, action] of HTML_ACTIONS) menu.append(menuButton(label, false, action, closeHtmlMenu));
  menu.hidden = false;
  // 右をボタンにそろえると左が切れるなら、左をそろえる
  menu.classList.remove("is-left");
  const edge = document.querySelector(".tm-view").getBoundingClientRect().left;
  menu.classList.toggle("is-left", menu.getBoundingClientRect().left < edge);
  $("html-button").setAttribute("aria-expanded", "true");
  focusMenu(menu, event.detail === 0);
}

function closeHtmlMenu() {
  const menu = $("html-menu");
  if (menu.hidden) return;
  const hadFocus = menu.contains(document.activeElement);
  menu.hidden = true;
  $("html-button").setAttribute("aria-expanded", "false");
  if (hadFocus) $("html-button").focus({ preventScroll: true });
}

// ---- 取り込み ----

const checkAnswer = newestOnly((text, base) => call("check_template", { text, base }));

function resetImport() {
  state.checked = null;
  $("review").hidden = true;
  $("import-box").hidden = true;
  $("import-zoom").hidden = true;
  $("import-empty").hidden = false;
  $("import-error").textContent = "";
  $("import-save").disabled = true;
  $("clear-answer").disabled = $("answer").value === "";
}

function renderReview(data) {
  const usable = !data.problem;
  const points = usable ? data.warnings : [data.problem];
  $("review").hidden = false;
  $("review").classList.toggle("is-error", !usable);
  $("review-title").textContent = !usable
    ? "このままでは使えません"
    : points.length
      ? "使えますが、気になる点があります"
      : "使えます。見本を見て、よければ保存してください。直したい所があれば、AI に続けて頼み、答えを貼り直せます。";
  const list = $("review-list");
  list.textContent = "";
  for (const point of points) {
    const item = document.createElement("li");
    item.textContent = point;
    list.append(item);
  }
  list.hidden = points.length === 0;
  $("copy-fix").hidden = !data.fixable;
}

async function reviewAnswer() {
  const text = $("answer").value;
  if (!text.trim()) {
    resetImport();
    return;
  }
  // 確かめ終わるまでは保存させない（前に貼ったものの結果で保存しないため）
  state.checked = null;
  $("import-save").disabled = true;
  $("clear-answer").disabled = false;
  $("import-error").textContent = "";
  const data = await checkAnswer(text, state.selected);
  if (!data || $("answer").value !== text) return;
  if (!data.ok) {
    resetImport();
    $("import-error").textContent = reasonText(data.reason);
    return;
  }
  renderReview(data);
  const usable = !data.problem;
  $("import-box").hidden = !usable;
  $("import-zoom").hidden = !usable;
  $("import-empty").hidden = usable;
  if (usable) {
    showSample($("import-sample"), data.html, data.width);
    // ファイルから選んだときは、そのファイルの名前を案にする（使えない名前なら保存のときに知らせる）
    if (!state.nameTouched) $("import-name").value = state.fileName || data.name;
    state.checked = text;
  }
  $("import-save").disabled = !usable;
}

let answerTimer = 0;
function onAnswerInput() {
  clearTimeout(answerTimer);
  // 貼った直後に確かめる。手で直している間は、打ち終わるのを待つ
  state.checked = null;
  $("import-save").disabled = true;
  answerTimer = setTimeout(reviewAnswer, 200);
}

function openImport() {
  if (state.busy || !state.selected) return;
  $("answer").value = "";
  $("import-name").value = "";
  state.nameTouched = false;
  state.fileName = "";
  resetImport();
  $("import-dialog").showModal();
  $("answer").focus();
}

async function pickFile() {
  // ダブルクリックでダイアログが 2 つ開かないようにする
  if (state.picking) return;
  state.picking = true;
  const data = await call("pick_template_file").finally(() => (state.picking = false));
  if (!data.ok) {
    if (data.reason !== "cancelled") $("import-error").textContent = reasonText(data.reason);
    return;
  }
  $("answer").value = data.text;
  state.fileName = data.name ?? "";
  await reviewAnswer();
}

async function saveImport() {
  if (state.checked === null || state.busy) return;
  const text = state.checked;
  const options = { name: $("import-name").value, text };
  state.busy = true;
  $("import-save").disabled = true;
  $("import-error").textContent = "";
  try {
    let result = await call("save_template", options);
    if (result.reason === "exists") {
      $("overwrite-name").textContent = options.name.trim();
      const answer = await askDialog($("overwrite-dialog"), $("overwrite-cancel"));
      if (answer !== "overwrite") {
        // 名前を変えて保存し直せるようにする
        $("import-name").select();
        return;
      }
      result = await call("save_template", { ...options, overwrite: true });
    }
    if (!result.ok) {
      $("import-error").textContent = reasonText(result.reason);
      $("import-name").focus();
      return;
    }
    $("import-dialog").close();
    await loadTemplates(result.name);
    showToast(
      `「${result.name}」を保存しました。セトリ編集・画像化のテンプレートも「${result.name}」にしました。`,
      [],
      false,
    );
  } finally {
    state.busy = false;
    $("import-save").disabled = state.checked === null;
  }
}

function copyFix() {
  return call("copy_fix_prompt", $("answer").value).then((result) => {
    // ダイアログの上には知らせ（トースト）が出ないので、ボタンの文字で知らせる
    const button = $("copy-fix");
    const label = "AI に直してもらう文をコピー";
    button.textContent = result.ok ? "コピーしました。同じ会話に貼って送ってください" : reasonText(result.reason);
    setTimeout(() => (button.textContent = label), 4000);
  });
}

// ---- 名前の変更と削除 ----

async function renameTemplate() {
  if (state.busy || !state.shown?.own) return;
  $("rename-name").value = state.shown.name;
  $("rename-error").textContent = "";
  $("rename-dialog").showModal();
  $("rename-name").select();
}

async function submitRename() {
  if (state.busy) return;
  state.busy = true;
  try {
    const result = await call("rename_template", { name: state.shown.name, to: $("rename-name").value });
    if (!result.ok) {
      $("rename-error").textContent = reasonText(result.reason);
      $("rename-name").focus();
      return;
    }
    $("rename-dialog").close();
    await loadTemplates(result.name);
  } finally {
    state.busy = false;
  }
}

async function deleteTemplate() {
  if (state.busy || !state.shown?.own) return;
  const { name, replacesBundled } = state.shown;
  $("delete-name").textContent = name;
  $("delete-note").hidden = !replacesBundled;
  if ((await askDialog($("delete-dialog"), $("delete-cancel"))) !== "delete") return;
  await run(async () => {
    // 消した後は、一覧で隣にあったものを選ぶ
    const names = visibleNames();
    const at = names.indexOf(name);
    const next = replacesBundled ? name : (names[at + 1] ?? names[at - 1]);
    const result = await call("delete_template", name);
    if (!result.ok) {
      showToast(reasonText(result.reason), [], true);
      return;
    }
    await loadTemplates(next);
    showToast(`「${name}」を削除しました。`, [], false);
  });
}

// ---- 起動 ----

async function openFolder() {
  const result = await call("open_templates_folder");
  if (!result.ok) showToast(reasonText(result.reason), [], true);
}

// ウィンドウへ戻ってきたら読み直す（フォルダに置いたファイルや、ほかのウィンドウから選ばれた名前を出すため）。
// ダイアログを開いている間は、閉じてから読む
let refreshing = false;
async function refresh() {
  if (refreshing || state.busy || document.querySelector("dialog[open]")) return;
  refreshing = true;
  try {
    await loadTemplates();
  } finally {
    refreshing = false;
  }
}

function start() {
  guardBrowserBehavior();
  bindToast();
  for (const [label, text] of EXAMPLES) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.title = text;
    button.addEventListener("click", () => addExample(text));
    $("examples").append(button);
  }
  $("filter").addEventListener("input", onFilterInput);
  $("filter").addEventListener("keydown", onFilterKey);
  $("list").addEventListener("keydown", onListKey);
  $("list").addEventListener("click", (event) => {
    const item = event.target.closest(".tm-item");
    if (item) select(item.dataset.name);
  });
  bindZoom($("zoom"), $("sample"));
  bindZoom($("import-zoom"), $("import-sample"));
  $("open-folder").addEventListener("click", openFolder);
  $("copy-prompt").addEventListener("click", copyPrompt);
  $("save-prompt").addEventListener("click", savePrompt);
  $("import").addEventListener("click", openImport);
  $("html-button").addEventListener("click", openHtmlMenu);
  $("html-menu").addEventListener("keydown", (event) => menuListKey(event, $("html-menu"), closeHtmlMenu));
  $("html-menu").addEventListener("mouseleave", () => {
    if (!$("html-menu").hidden) focusMenu($("html-menu"), false);
  });
  document.addEventListener("mousedown", (event) => {
    if (!$("html-button").parentElement.contains(event.target)) closeHtmlMenu();
  });
  window.addEventListener("blur", closeHtmlMenu);
  window.addEventListener("resize", closeHtmlMenu);

  $("answer").addEventListener("input", onAnswerInput);
  $("import-name").addEventListener("input", () => (state.nameTouched = $("import-name").value !== ""));
  $("pick-file").addEventListener("click", pickFile);
  $("clear-answer").addEventListener("click", () => {
    $("answer").value = "";
    state.fileName = "";
    if (!state.nameTouched) $("import-name").value = "";
    resetImport();
    $("answer").focus();
  });
  $("copy-fix").addEventListener("click", copyFix);
  $("import-cancel").addEventListener("click", () => $("import-dialog").close());
  // 保存できたときだけ閉じるので、フォームの既定の動き（閉じる）は止める
  $("import-dialog").querySelector("form").addEventListener("submit", (event) => {
    event.preventDefault();
    saveImport();
  });
  $("overwrite-cancel").addEventListener("click", () => $("overwrite-dialog").close());
  $("rename").addEventListener("click", renameTemplate);
  $("rename-cancel").addEventListener("click", () => $("rename-dialog").close());
  $("rename-dialog").querySelector("form").addEventListener("submit", (event) => {
    event.preventDefault();
    submitRename();
  });
  $("delete").addEventListener("click", deleteTemplate);
  $("delete-cancel").addEventListener("click", () => $("delete-dialog").close());
  for (const dialog of document.querySelectorAll("dialog")) {
    dialog.addEventListener("close", () => {
      if (dialog.id === "import-dialog") clearTimeout(answerTimer);
      // 開いている間に見送った読み直しを行う（削除と上書きは、この後の処理が読み直す）
      if (dialog.returnValue === "") refresh();
    });
  }

  const observer = new ResizeObserver((entries) => {
    for (const entry of entries) fitSample(entry.target.firstElementChild);
  });
  observer.observe($("sample-box"));
  observer.observe($("import-box"));
  window.addEventListener("keydown", (event) => {
    if (event.key === "F5") refresh();
  });
  window.addEventListener("pointerdown", () => (pointerHeld = true), true);
  for (const type of ["pointerup", "pointercancel", "blur"]) {
    window.addEventListener(type, () => (pointerHeld = false), true);
  }
  window.addEventListener("focus", refresh);
  refresh();
}

onReady(start);
