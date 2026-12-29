// テンプレートの管理のウィンドウ。Rust 側の関数は Tauri の invoke で呼ぶ（app/mod.rs の TEMPLATES_COMMANDS、
// capabilities/templates.json と一致させる）。依頼文、答えの読み取り、見本の HTML は Rust 側で作る。
// ここでは、一覧と見本の表示、入力の受け渡し、ダイアログ、直している間の見張りだけを扱う。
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
  ["画像に合わせる", "この会話に付けた画像の、色と雰囲気に合わせてください。"],
];

// ほかのアプリで直している間、ファイルが変わったかを確かめる間隔
const WATCH_MS = 1000;

const state = {
  // 選んでいるテンプレートの名前と、その見本を受け取ったときの情報（まだなら null）
  selected: null,
  shown: null,
  // 見本の枠に出している HTML
  html: null,
  // 最後に受け取った一覧
  groups: [],
  rejected: [],
  // 一覧を受け取ったときの、テンプレートのフォルダの様子
  stamp: "",
  // 選んでいる自分のテンプレートが、書き間違いなどで使えない理由（使えるなら null）
  broken: null,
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

// 枠を、入れ物の幅に収まるように縮める（大きくはしない。実際の大きさで見ている間は縮めない）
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
  const actual = box.classList.contains("is-actual");
  const scale = actual ? 1 : Math.min(1, box.clientWidth / wide);
  frame.style.height = `${height}px`;
  frame.style.transform = `scale(${scale})`;
  // transform は場所の大きさを変えないので、余った分を詰める
  frame.style.marginRight = `${wide * (scale - 1)}px`;
  frame.style.marginBottom = `${height * (scale - 1)}px`;
  frame.style.marginLeft = `${Math.max(0, (box.clientWidth - wide * scale) / 2)}px`;
  const zoom = box.querySelector(".tm-zoom");
  zoom.style.width = `${Math.max(box.clientWidth, wide * scale)}px`;
  zoom.style.height = `${height * scale}px`;
  zoom.title = actual ? "幅に合わせて表示" : scale < 1 ? "実際の大きさで表示" : "";
  zoom.setAttribute("aria-label", zoom.title || "見本");
  // もう実際の大きさなら、押しても変わらない
  zoom.disabled = !actual && scale === 1;
  box.scrollTop = top;
}

// 見本を押すと、幅に合わせた大きさと、実際の大きさを切り替える。マウスで押したときは、押した所を見せ続ける
function bindZoom(button, frame) {
  button.addEventListener("click", (event) => {
    const box = frame.parentElement;
    const rect = button.getBoundingClientRect();
    const view = box.getBoundingClientRect();
    const byMouse = event.detail > 0;
    const x = byMouse ? (event.clientX - rect.left) / rect.width : 0;
    const y = byMouse ? (event.clientY - rect.top) / rect.height : 0;
    box.classList.toggle("is-actual");
    fitSample(frame);
    box.scrollLeft = byMouse ? x * button.offsetWidth - (event.clientX - view.left) : 0;
    box.scrollTop = byMouse ? y * button.offsetHeight - (event.clientY - view.top) : 0;
  });
}

// keep なら、見ている位置を変えない（同じテンプレートを直しているとき）
function showSample(frame, html, width, keep) {
  frame.dataset.width = String(width);
  frame.onload = () => {
    const doc = frame.contentDocument;
    if (doc?.documentElement) doc.documentElement.style.overflow = "hidden";
    if (!keep) frame.parentElement.scrollTo(0, 0);
    fitSample(frame);
  };
  frame.srcdoc = html;
}

// ---- 一覧 ----

function matches(name, label, words) {
  const text = `${name} ${label}`.toLowerCase();
  return words.every((word) => text.includes(word));
}

function fileStem(fileName) {
  return fileName.replace(/\.html$/i, "");
}

// 絞り込みの後に見えている名前（一覧の順）
function visibleNames() {
  return [...$("list").querySelectorAll(".tm-item")].map((item) => item.dataset.name);
}

// 自分のテンプレートか（書き間違えて、使えないファイルになっているものも含む）
function isOwn(name) {
  if (state.broken !== null && name === state.selected) return true;
  return state.groups.some((group) => group.own && group.names.includes(name));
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
      item.classList.toggle("is-current", state.broken !== null && fileStem(file.name) === state.selected);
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

// 選んでいるテンプレートで、今できることに合わせる
function renderActions() {
  const own = isOwn(state.selected);
  const broken = state.broken !== null;
  $("rename").hidden = !own;
  $("delete").hidden = !own;
  // 使えない間は、中身を読まないとできないことを止める
  for (const id of ACTIONS) $(id).disabled = state.busy || (broken && id !== "edit-html" && id !== "import");
  $("broken").hidden = !broken;
  $("broken").textContent = broken
    ? `このままでは使えません（${state.broken}）。直して保存すると、見本が新しくなります。`
    : "";
  $("hand-note").textContent = own
    ? "エディターで直して保存すると、見本に反映されます。書き方は、同じフォルダの「書き方.txt」にあります。"
    : "コピーを作り、フォルダを開きます。エディターで直して保存すると、見本に反映されます。";
  $("edit-html").textContent = own ? "ファイルの場所を開く" : "コピーを作って編集";
}

// 押し続けて選択を動かしても、描くのは最後の 1 つだけにする
const showTemplate = newestOnly((name) => call("show_template", name));

// 読み直しで同じものを選び直すときは、一覧のスクロールの位置を変えない
async function select(name) {
  const moved = name !== state.selected;
  state.selected = name;
  if (state.broken !== null) {
    state.broken = null;
    renderList();
  }
  markSelected();
  if (moved) revealSelected();
  const data = await showTemplate(name);
  // 追い越されたか、待つ間に選び直された分は出さない
  if (!data || name !== state.selected) return;
  if (!data.ok) {
    showToast(reasonText(data.reason), [], true);
    return;
  }
  const same = state.shown?.name === data.name;
  state.shown = data;
  $("name").textContent = data.name;
  $("kind").textContent = [
    data.own ? "自分のテンプレート" : "同梱のテンプレート",
    `幅 ${data.width}px`,
    ...(data.replacesBundled ? ["同じ名前の同梱のものの代わりに使われています"] : []),
  ].join(" ・ ");
  renderActions();
  // 読み直しても中身が同じなら、描き直さない（見ている位置を保つため）
  if (state.html === data.html) return;
  state.html = data.html;
  showSample($("sample"), data.html, data.width, same);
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

// 一覧を読み直す。wanted を選ぶ（省くと、今の選択のまま）。
// watching は、ほかのアプリで直している間の読み直し
async function loadTemplates(wanted, watching = false) {
  const data = await call("get_templates");
  if (!data.ok) {
    showToast(reasonText(data.reason), [], true);
    return;
  }
  // 直していたものが使えなくなったら、選択を変えずに理由を出す（直せば元に戻る）
  const editing = !wanted && !data.focus && isOwn(state.selected);
  const listedOwn = data.groups.some((group) => group.own && group.names.includes(state.selected));
  const rejected = editing && !listedOwn && data.rejected.find((file) => fileStem(file.name) === state.selected);
  // エディターが保存で置き換える間は、ファイルが一瞬無くなる。次に見たときに決める
  if (watching && editing && !listedOwn && !rejected) return;
  state.stamp = data.stamp;
  const wasBroken = state.broken;
  if (rejected) state.broken = rejected.reason;
  // 中身が同じなら作り直さない。ウィンドウに戻るクリックの途中で作り直すと、押した項目が消えてクリックが効かない
  const list = JSON.stringify([data.groups, data.rejected]);
  if (list !== listed || state.broken !== wasBroken) {
    await pointerReleased();
    listed = list;
    state.groups = data.groups;
    state.rejected = data.rejected;
    renderList();
  }
  if (rejected && state.broken !== null) {
    renderActions();
    return;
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

// ---- カスタマイズ ----

const ACTIONS = ["copy-prompt", "import", "edit-html", "rename", "delete"];

// ボタンの処理を 1 つずつ行う。終わったら、押したボタン（隠れたら一覧）へフォーカスを戻す
async function run(task) {
  if (state.busy || !state.selected) return;
  state.busy = true;
  const focused = document.activeElement;
  renderActions();
  try {
    await task();
  } finally {
    state.busy = false;
    renderActions();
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
        ? "依頼文をコピーしました。ChatGPT などに貼り付けて送り、返ってきた答えを取り込んでください。"
        : "依頼文をコピーしました。貼り付けた後、「変えたいこと」の所を書いてから送ってください。",
    );
  });
}

// 自分のものはそのファイルを、同梱のものはコピーを作って、フォルダで示す
function editHtml() {
  return run(async () => {
    const result = await call("edit_template_html", { name: state.selected, own: isOwn(state.selected) });
    if (!result.ok) {
      showToast(reasonText(result.reason), [], true);
      return;
    }
    if (result.created) await loadTemplates(result.name);
    if (!result.opened) {
      showToast(reasonText("open_failed"), [], true);
    } else if (result.created) {
      showToast(savedText(result.name, "を作りました"), [], false);
    }
  });
}

function savedText(name, done) {
  return `「${name}」${done}。セトリ編集・画像化のテンプレートも「${name}」にしました。`;
}

// ---- 取り込み ----

const checkAnswer = newestOnly((text, base) => call("check_template", { text, base }));

function resetImport() {
  state.checked = null;
  $("review").hidden = true;
  $("import-box").hidden = true;
  $("import-empty").hidden = false;
  $("import-error").textContent = "";
  $("import-save").disabled = true;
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
      : "使えます。直したい所があれば、AI に続けて頼み、答えを貼り直してください。";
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
    showToast(savedText(result.name, "を保存しました"), [], false);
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
async function refresh(watching = false) {
  if (refreshing || state.busy || document.querySelector("dialog[open]")) return;
  refreshing = true;
  try {
    await loadTemplates(undefined, watching);
  } finally {
    refreshing = false;
  }
}

// ほかのアプリで自分のテンプレートを直している間、保存されたらすぐ見本に反映する。
// ウィンドウに戻れば refresh が読むので、離れている間だけ動かす
let watchTimer = 0;
function watch() {
  clearTimeout(watchTimer);
  watchTimer = setTimeout(async () => {
    const idle = !refreshing && !state.busy && !document.querySelector("dialog[open]");
    if (idle && isOwn(state.selected)) {
      const result = await call("template_files_stamp");
      if (result.ok && result.stamp !== state.stamp) await refresh(true);
    }
    if (!document.hasFocus()) watch();
  }, WATCH_MS);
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
  $("import").addEventListener("click", openImport);
  $("edit-html").addEventListener("click", editHtml);

  $("answer").addEventListener("input", onAnswerInput);
  $("import-name").addEventListener("input", () => (state.nameTouched = $("import-name").value !== ""));
  $("pick-file").addEventListener("click", pickFile);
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
  window.addEventListener("focus", () => {
    clearTimeout(watchTimer);
    refresh();
  });
  window.addEventListener("blur", watch);
  refresh();
}

onReady(start);
