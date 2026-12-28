// Rewind（1 年のまとめ）のウィンドウ。Rust 側の関数は Tauri の invoke で呼ぶ（app/mod.rs の RANKING_COMMANDS、
// capabilities と一致させる）。集計、HTML、テキストは Rust 側で作る。ここでは入力の受け渡し、まとめと一覧と枠の表示、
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
  no_ranking: "まだ集計がありません。F5 で読み直してください。",
  template_missing: "テンプレートが見つかりません。",
  capture_failed: "画像を撮れませんでした。",
  too_large: "画像が大きすぎます。大きさを 1x にしてください。",
  open_failed: "ウィンドウを開けませんでした。",
  source_changed: "メインの画面で別のデータを開いています。F5 で読み直してください。",
};

const state = {
  // 書き出し（画像、テキスト）の最中なら true。その間は書き出しのボタンと選ぶ欄を止める
  busy: false,
  // 最後に受け取った要求の番号。古い応答は捨てる
  request: 0,
  // "summary"（まとめ）、"list"（よく掛けた曲）、"image"（画像）
  tab: "summary",
  // 今の期間（"recent" か "2025" の形）
  period: "recent",
  // 最後に頼んだ期間。読み終える前や失敗の後の F5 でも、選んだ期間を読むため
  wanted: "recent",
  // 画像の枠の既定の幅（テンプレートの幅）
  width: 0,
  // タブを離れたときのスクロールの位置（タブごと）
  scroll: { summary: 0, list: 0, image: 0 },
  // 最後に受け取った集計（get_ranking の応答）
  data: null,
  // カレンダーで Tab が止まる日の番号（履歴のある日の中で）
  day: 0,
  // 画像についての一言（曲が少なくて図案がうまく出ないときなど）
  note: null,
};

const TABS = ["summary", "list", "image"];
const CONTROLS = ["period", "count", "template", "heatmap", "djs"];
const EXPORT_BUTTONS = ["copy-text", "save-image", "copy-image"];

// ---- 読み込み ----

// 設定を保存できなかったことは、この表示の間に 1 回だけ知らせる
const UNSAVED_MESSAGE = "設定を保存できませんでした。選んだ内容は次の起動で元に戻ります。";
let unsavedWarned = false;

function warnIfUnsaved(result) {
  if (result.saved !== false || unsavedWarned) return;
  unsavedWarned = true;
  showToast(UNSAVED_MESSAGE, [], true);
}

// 集計は 1 つずつ行う（途中で期間を変えたら、最後の期間だけを続けて集計する）
const getRanking = newestOnly((period) => call("get_ranking", { period }));

// 最後に始めた集計と、設定（テンプレート、件数など）の変更の完了。互いに前の分を待ち、書き出しは両方を待つ
let loaded = Promise.resolve();
let arranged = Promise.resolve();
// まだ済んでいない画像の設定の変更の数
let arranging = 0;
// 読み込みと設定の変更が失敗した回数。書き出しが、待っている間の失敗に気づくため
let failures = 0;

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
    failures++;
    // 一覧と画像は前の期間のままなので、選ぶ欄もそれに合わせる
    $("period").value = state.period;
    showToast(reasonText(data.reason), [], true);
    return;
  }
  state.period = data.period;
  state.data = data;
  renderControls(data);
  renderEntries(data.entries || []);
  renderSummary(data);
  renderInfo();
  showImage(data);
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
  $("heatmap").value = data.heatmap;
  $("djs").checked = data.djs;
  renderFields();
}

// そのタブとテンプレートで効かない設定は出さない
function renderFields() {
  const image = state.tab === "image";
  $("count-field").hidden = state.tab !== "list";
  $("image-fields").hidden = !image;
  $("heatmap-field").hidden = $("template").value !== "numbers";
  $("image-note").hidden = !image || !state.note;
  $("image-note").textContent = state.note ?? "";
}

// 数（セット、曲の種類）は「よく掛けた曲」の数え方なので、ほかのタブでは出さない（DJ した回数と混ざるため）
function renderInfo() {
  const { data } = state;
  if (!data) return;
  const parts = [data.source, data.periodLabel];
  if (state.tab === "list") parts.push(`${data.setCount} セット`, `${data.trackCount} 曲`);
  $("info").textContent = parts.join(" ・ ");
}

// ---- まとめ ----

// まとめに出す順位の数
const TOP_ROWS = 5;

function element(name, className, text) {
  const node = document.createElement(name);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

// 数字を大きく、単位を小さくする（「4 時間 12 分」など）
function figure(text) {
  const dd = element("dd");
  for (const part of text.split(/([\d,]+)/)) {
    if (part) dd.append(/\d/.test(part) ? element("b", "", part) : element("span", "", part));
  }
  return dd;
}

function numberText(value) {
  return value.toLocaleString("ja-JP");
}

// 「2026-08-15」を、年の期間なら「8/15」、直近 1 年なら「2026/8/15」に
function dateText(date) {
  const [year, month, day] = date.split("-").map(Number);
  return state.data.period === "recent" ? `${year}/${month}/${day}` : `${month}/${day}`;
}

function dayText(day) {
  const weekday = CALENDAR_WEEKDAYS[weekdayOf(parseDay(day.date))];
  const time = day.djs > 0 ? day.time : "20 分未満";
  return [`${day.date}（${weekday}）`, time, `${numberText(day.songs)} 曲`].join(" ・ ");
}

function renderSummary(data) {
  const { rewind } = data;
  $("rw-heading").textContent = rewind.heading;
  $("rw-none").hidden = rewind.songs > 0 || rewind.calendar.days.length > 0;
  renderTotals(rewind);
  renderCalendar(rewind.calendar);
  const songs = (data.entries || []).map((e) => ({ rank: e.rank, name: e.title, sub: e.artist, count: numberText(e.sets) }));
  renderTop("top-songs", songs);
  renderTop("top-artists", rewind.artists.map((e) => ({ rank: e.rank, name: e.name, count: numberText(e.songs) })));
  $("rw-tops").hidden = songs.length === 0;
  renderRecords(rewind.records, rewind.djs);
  renderCareer(rewind.career, data);
}

// 0 のものは出さない
function renderTotals(rewind) {
  const totals = [
    ["DJ した回数", rewind.djs, `${numberText(rewind.djs)} 回`],
    ["時間", rewind.djs, rewind.time],
    ["曲数", rewind.songs, `${numberText(rewind.songs)} 曲`],
    ["DJ した日", rewind.djDays, `${numberText(rewind.djDays)} 日`],
  ].filter(([, value]) => value > 0);
  $("rw-totals").replaceChildren(
    ...totals.map(([label, , text]) => {
      const item = element("div");
      item.append(element("dt", "", label), figure(text));
      return item;
    }),
  );
  $("rw-totals").hidden = totals.length === 0;
  const { previous } = rewind;
  $("rw-previous").hidden = !previous;
  $("rw-previous").textContent = previous
    ? `${previous.label}は ${numberText(previous.djs)} 回 ・ ${previous.time}`
    : "";
}

function renderTop(id, rows) {
  const section = $(id);
  section.hidden = rows.length === 0;
  section.querySelector("ol").replaceChildren(
    ...rows.slice(0, TOP_ROWS).map((row) => {
      const item = element("li");
      const name = element("span", "rw-name", row.name ?? "");
      name.title = [row.name, row.sub].filter(Boolean).join(" ・ ");
      if (row.sub) name.append(element("small", "", row.sub));
      item.append(element("span", "rw-rank", String(row.rank)), name);
      if (row.count) item.append(element("span", "rw-count", row.count));
      return item;
    }),
  );
}

function renderRecords(records, djs) {
  const { longest, mostSongs, month, weekday, streak } = records;
  const items = [];
  if (longest) items.push(["いちばん長い DJ", longest.time, dateText(longest.date)]);
  if (mostSongs) items.push(["曲がいちばん多い日", `${numberText(mostSongs.songs)} 曲`, dateText(mostSongs.date)]);
  // 1 回だけでは、多いも少ないも無い
  if (month && djs > 1) {
    const year = state.data.period === "recent" ? `${month.year} 年 ` : "";
    items.push(["いちばん多い月", `${year}${month.month} 月`, `${month.djs} 回`]);
  }
  if (weekday && djs > 1) {
    items.push(["いちばん多い曜日", `${CALENDAR_WEEKDAYS[weekday.weekday]}曜`, `${weekday.djs} 回`]);
  }
  if (streak && streak.weeks > 1) {
    items.push(["続けて DJ した週", `${streak.weeks} 週`, `${dateText(streak.first)}〜${dateText(streak.last)}`]);
  }
  $("records").replaceChildren(
    ...items.map(([label, value, note]) => {
      const item = element("div");
      const dd = element("dd", "", value);
      dd.append(element("small", "", note));
      item.append(element("dt", "", label), dd);
      return item;
    }),
  );
  $("rw-records").hidden = items.length === 0;
  $("rw-records-title").textContent = state.data.period === "recent" ? "この 1 年の記録" : `${state.data.period} 年の記録`;
}

// 全期間の活動。年の行を押すと、その年に替わる
function renderCareer(career, data) {
  $("rw-career").hidden = !career;
  if (!career) return;
  const [year, month] = career.first.split("-").map(Number);
  $("career-line").textContent =
    `${year} 年 ${month} 月から ・ 通算 ${numberText(career.djs)} 回 ・ ${career.time}`;
  const list = $("career-years");
  const focused = document.activeElement?.closest?.("#career-years button")?.dataset.year;
  const most = Math.max(1, ...career.years.map((y) => y.djs));
  list.replaceChildren(
    ...career.years.map((total) => {
      const button = element("button");
      button.type = "button";
      button.dataset.year = String(total.year);
      button.disabled = !data.years.includes(total.year);
      if (String(total.year) === data.period) button.setAttribute("aria-current", "true");
      const bar = element("span", "rw-bar");
      bar.style.setProperty("--share", String(total.djs / most));
      const count = element("span", "rw-count", `${numberText(total.djs)} 回`);
      if (total.djs > 0) button.title = total.time;
      button.append(element("span", "", String(total.year)), bar, count);
      return button;
    }),
  );
  if (focused) list.querySelector(`[data-year="${focused}"]`)?.focus({ preventScroll: true });
}

// ---- カレンダー ----

function calendarDays() {
  return state.data?.rewind.calendar.days ?? [];
}

function dayButton(day) {
  return $("calendar").querySelector(`button[data-date="${day.date}"]`);
}

function renderCalendar(calendar) {
  const box = $("calendar");
  const focusedDate = box.contains(document.activeElement) ? document.activeElement.dataset.date : null;
  drawCalendar(box, calendar, dayText);
  const { days } = calendar;
  // 読み直しても同じ日に止まる。無くなっていれば最後の日
  const kept = days.findIndex((day) => day.date === focusedDate);
  state.day = kept >= 0 ? kept : days.length - 1;
  if (days.length) {
    const button = dayButton(days[state.day]);
    button.tabIndex = 0;
    if (focusedDate) button.focus({ preventScroll: true });
  }
  showDayNote(null);
}

// 下の行。日を指していなければ、フォーカスのある日、それも無ければ日数
function showDayNote(date) {
  const days = calendarDays();
  const focused = document.activeElement?.closest?.("#calendar button")?.dataset.date;
  const day = days.find((d) => d.date === (date ?? focused));
  $("cal-note").textContent = day ? dayText(day) : `履歴のある日 ${numberText(days.length)} 日`;
}

function focusDay(index) {
  const days = calendarDays();
  if (days[state.day]) dayButton(days[state.day]).tabIndex = -1;
  state.day = index;
  const button = dayButton(days[index]);
  button.tabIndex = 0;
  button.focus({ preventScroll: true });
  button.scrollIntoView({ block: "nearest" });
}

function onCalendarKey(event) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const days = calendarDays();
  if (!days.length) return;
  const next = calendarStep(days, state.day, event.key);
  if (next === null) return;
  event.preventDefault();
  if (next !== state.day) focusDay(next);
}

// メインの画面でその日の履歴を開く
async function openDay(date) {
  const day = calendarDays().find((d) => d.date === date);
  if (!day) return;
  const result = await call("open_ranking_day", day.key);
  if (!result.ok) showToast(reasonText(result.reason), [], true);
}

function bindCalendar() {
  const box = $("calendar");
  const dateOf = (event) => event.target.closest("button")?.dataset.date ?? null;
  box.addEventListener("keydown", onCalendarKey);
  box.addEventListener("mousemove", (event) => {
    if (isRealMove(event)) showDayNote(dateOf(event));
  });
  box.addEventListener("mouseleave", () => showDayNote(null));
  box.addEventListener("focusin", (event) => {
    const date = dateOf(event);
    const index = calendarDays().findIndex((day) => day.date === date);
    // マウスで押した日からも、矢印キーで続けて動ける
    if (index >= 0 && index !== state.day) focusDay(index);
    showDayNote(date);
  });
  box.addEventListener("focusout", () => setTimeout(() => showDayNote(null)));
  box.addEventListener("click", (event) => {
    const date = dateOf(event);
    if (date) openDay(date);
  });
}

// ---- 一覧 ----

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

// ---- 設定（テンプレート、件数など） ----

// 応答の HTML と一言を出す
function showImage(result) {
  state.note = result.note ?? null;
  renderFields();
  showFrame(result.html, result.width);
}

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
    failures++;
    showToast(reasonText(result.reason), [], true);
    return;
  }
  showImage(result);
  warnIfUnsaved(result);
}

// ---- タブ ----

function setTab(tab) {
  if (state.tab !== tab) state.scroll[state.tab] = window.scrollY;
  const changed = state.tab !== tab;
  state.tab = tab;
  for (const id of TABS) {
    $(`tab-${id}`).setAttribute("aria-selected", String(tab === id));
    // Tab キーでは選んでいるタブだけに止まる。隣へは ← → で移る
    $(`tab-${id}`).tabIndex = tab === id ? 0 : -1;
  }
  $("summary").hidden = tab !== "summary";
  $("list").hidden = tab !== "list";
  $("copy-text").hidden = tab !== "list";
  renderFields();
  renderInfo();
  $("stage").classList.toggle("is-offstage", tab !== "image");
  if (tab === "image") fitFrame();
  if (changed) window.scrollTo(window.scrollX, state.scroll[tab]);
}

// タブの ← →
function onTabKey(event) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  event.preventDefault();
  const index = TABS.indexOf(state.tab) + (event.key === "ArrowLeft" ? -1 : 1);
  const tab = TABS[Math.min(TABS.length - 1, Math.max(0, index))];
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
    const before = failures;
    await Promise.all([loaded, arranged]);
    // 変えられなかったら、前の内容のまま書き出さない（知らせは出ている）
    if (failures === before) await task();
  } finally {
    state.busy = false;
    for (const id of [...EXPORT_BUTTONS, ...CONTROLS]) $(id).disabled = false;
    if ([...EXPORT_BUTTONS, ...CONTROLS].includes(focused?.id) && document.activeElement === document.body) {
      focused.focus({ preventScroll: true });
    }
  }
}

// 画像は画像のタブで撮る（ほかのタブにいたら切り替えて、描き終えるのを待つ）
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
  $("template").addEventListener("change", () => {
    updateLayout({ template: $("template").value });
    renderFields();
  });
  $("heatmap").addEventListener("change", () => updateLayout({ heatmap: $("heatmap").value }));
  $("djs").addEventListener("change", () => updateLayout({ djs: $("djs").checked }));
  for (const id of TABS) $(`tab-${id}`).addEventListener("click", () => setTab(id));
  bindCalendar();
  $("all-songs").addEventListener("click", () => {
    setTab("list");
    $("tab-list").focus({ preventScroll: true });
  });
  $("career-years").addEventListener("click", (event) => {
    const year = event.target.closest("button")?.dataset.year;
    if (!year || state.busy || year === $("period").value) return;
    $("period").value = year;
    load(year);
  });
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
