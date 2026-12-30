// Rewind（1 年のまとめ）。集計と設定の保存、撮影を Rust に頼み、3 枚組は rewind-art.js で描く。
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
  capture_failed: "画像を撮れませんでした。",
  too_large: "画像が大きすぎるため、書き出せませんでした。",
  open_failed: "ウィンドウを開けませんでした。",
  source_changed: "メインの画面で別のデータを開いています。F5 で読み直してください。",
  dj_name_changed: "設定の DJ 名が変更されています。F5 で読み直してください。",
};

const state = {
  // 書き出し（画像、テキスト）の最中なら true。その間は書き出しのボタンと選ぶ欄を止める
  busy: false,
  // 最後に受け取った要求の番号。古い応答は捨てる
  request: 0,
  // "image"（まとめ画像）、"summary"（データ）、"list"（よく掛けた曲）
  tab: "image",
  // 今の期間（"recent" か "2025" の形）
  period: "recent",
  // 最後に頼んだ期間。読み終える前や失敗の後の F5 でも、選んだ期間を読むため。
  // "auto" は選ぶ前（年末年始ならその年、ほかは直近 1 年。app/ranking.rs の read_wanted_period）
  wanted: "auto",
  // 初回は保存した対象（既定はすべて）。以降は対象の配列か、メインに合わせる null。
  sources: "saved",
  histories: [],
  // 描画用の集計と、表示する範囲（0 は全景、1〜3 は各画像）
  art: null,
  // このウィンドウで選んだ名前。null は未回答、空文字は「名前なし」を明示的に選んだ状態。
  djChoice: null,
  part: 0,
  // 全景をクリックして拡大したとき、もう一度押せば全景に戻す
  fromWhole: false,
  // タブを離れたときのスクロールの位置（タブごと）
  scroll: { summary: 0, list: 0, image: 0 },
  // 最後に受け取った集計（get_ranking の応答）
  data: null,
  // カレンダーで Tab が止まる日の番号（履歴のある日の中で）
  day: 0,
};

const TABS = ["image", "summary", "list"];
const CONTROLS = ["period", "choose-sources", "count", "heatmap", "djs", "edit-dj", "zoom", "zoom-image"];
const IMAGE_ACTIONS = ["save-image", "copy-image", "share-image", "save-set"];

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
// 途中の成功の後に最後の要求が失敗した場合も、Rust が書き出しに使う最後の成功と表示をそろえる。
let lastResult = null;
let loadNotice = null;
const getRanking = newestOnly(async (options) => {
  const data = await call("get_ranking", options);
  if (data.ok) {
    lastResult = data;
    warnIfUnsaved(data);
  }
  return data;
});

// 最後に始めた集計と、設定（背景、件数など）の変更の完了。互いに前の分を待ち、書き出しは両方を待つ
let loaded = Promise.resolve();
let arranged = Promise.resolve();
// まだ済んでいない画像の設定の変更の数
let arranging = 0;
// 読み込みと設定の変更が失敗した回数。書き出しが、待っている間の失敗に気づくため
let failures = 0;

// period を省くと、最後に頼んだ期間を読み直す（F5）
function load(period, sources = state.sources, flags = {}) {
  if (period !== undefined) state.wanted = period;
  state.sources = sources;
  loaded = loadPeriod(state.wanted, sources, flags, arranged);
  return loaded;
}

async function loadPeriod(period, sources, flags, before) {
  await before;
  const token = ++state.request;
  const timer = setTimeout(() => {
    if (token === state.request) $("info").textContent = "集計中…";
  }, 200);
  const options = { period, ...flags };
  if (sources) options.sources = sources;
  const data = await getRanking(options);
  clearTimeout(timer);
  if (token !== state.request) return;
  if (data.histories) state.histories = data.histories;
  // 保存した対象が見つからないときは、候補が 1 つでも選び直せるようにする。
  $("choose-sources").hidden = data.current === null || (state.histories.length < 2 && data.reason !== "history_missing");
  if (!data.ok) {
    failures++;
    if (lastResult && lastResult !== state.data) showRanking(lastResult);
    // 取り込んだデータでは、ソフトの選択を保存したままそのデータだけを読む。
    state.sources = data.current === null ? "saved" : (state.data || data).selectedSources ?? null;
    $("period").value = state.period;
    if (state.data) renderInfo();
    else $("info").textContent = "";
    const message = data.failedSource ? `${data.failedSource} の集計に失敗しました。` : "";
    showToast(message + reasonText(data.reason), state.data ? ["前の集計を表示しています。"] : [], true);
    loadNotice = $("toast").firstElementChild;
    return;
  }
  showRanking(data);
}

function showRanking(data) {
  // 読み直しで解消した警告だけを閉じる。別の操作で出た通知は消さない。
  if (loadNotice && $("toast").firstElementChild === loadNotice) $("toast").hidden = true;
  loadNotice = null;
  // 期間だけを変えたときは一時的な名前を引き継ぐ。別の履歴や設定済みの名前には使わない。
  if (data.art.dj || data.source !== state.data?.source || data.fromBundle !== state.data?.fromBundle) {
    state.djChoice = null;
  }
  state.period = data.period;
  state.sources = data.current === null ? "saved" : data.selectedSources ?? null;
  state.data = data;
  renderControls(data);
  renderEntries(data.entries || []);
  renderSummary(data);
  renderInfo();
  state.art = prepareArt(data, state.djChoice);
  renderArt();
  renderFields();
  resizePreview();
  if (data.warnings && data.warnings.length) {
    showToast("注意", data.warnings, true);
    loadNotice = $("toast").firstElementChild;
  }
}

// 集計対象は Rewind の中だけで選ぶ。取り込んだデータは元の履歴と重なるので候補に含めない。
async function chooseSources() {
  if (state.busy) return;
  await loaded;
  if (state.busy || $("sources-dialog").open) return;
  const list = $("sources-list");
  const all = $("sources-all");
  const chosen = state.sources ?? state.data?.breakdown.map((item) => item.source) ?? [];
  const boxes = state.histories.map(({ source, label }) => {
    const box = element("input");
    box.type = "checkbox";
    box.value = source;
    box.checked = chosen.includes(source);
    const row = element("label", "choice");
    row.append(box, label);
    return { box, row };
  });
  list.replaceChildren(...boxes.map(({ row }) => row));
  const checked = () => boxes.filter(({ box }) => box.checked).map(({ box }) => box.value);
  const sync = () => {
    const count = checked().length;
    all.indeterminate = count > 0 && count < boxes.length;
    all.checked = count > 0 && count === boxes.length;
    $("sources-apply").disabled = count === 0;
  };
  all.onchange = () => {
    for (const { box } of boxes) box.checked = all.checked;
    sync();
  };
  list.onchange = sync;
  sync();
  const choice = await askDialog($("sources-dialog"), all);
  if (choice === "apply" || choice === "main") {
    await load(undefined, choice === "apply" ? checked() : null, { rememberSources: true });
  }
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
  // 対象を変えた先に同じ年の履歴が無くても、選んだ年と 0 件の結果をそのまま出す。
  const years = [...data.years];
  if (data.period !== "recent" && !years.includes(Number(data.period))) {
    years.push(Number(data.period));
    years.sort((a, b) => b - a);
  }
  fillSelect(
    $("period"),
    [["recent", "直近 1 年"], ...years.map((year) => [String(year), `${year} 年`])],
    data.period,
  );
  // 選び直した直後なら、応答の値はその前のものなので、欄を戻さない
  if (arranging) return;
  renderSettings(data);
}

function renderSettings(data) {
  fillSelect($("count"), (data.counts || []).map((n) => [String(n), `上位 ${n} 曲`]), String(data.count));
  markScene(data.scene);
  $("heatmap").value = data.heatmap;
  $("djs").checked = data.djs;
}

function markScene(scene) {
  for (const button of $("scene").children) {
    button.setAttribute("aria-pressed", String(button.dataset.scene === scene));
  }
}

function renderFields() {
  const image = state.tab === "image";
  $("count-field").hidden = state.tab !== "list";
  $("image-fields").hidden = !image;
  $("edit-dj").hidden = !state.art || !!state.data.art.dj;
  $("edit-dj").textContent = state.art?.dj ? "DJ 名を変更…" : "DJ 名を入力…";
  $("image-empty").hidden = !state.data || !!state.art;
  $("image-view").hidden = !state.art;
  $("parts").hidden = !state.art;
  $("stage").hidden = !image;
  for (const id of IMAGE_ACTIONS) {
    $(id).hidden = !image;
    $(id).disabled = state.busy || !state.art;
  }
  const target = state.part ? `${state.part} 枚目を` : "横長で";
  $("copy-image").textContent = target + "コピー";
  $("save-image").textContent = target + "保存…";
  for (const button of $("parts").children) {
    button.setAttribute("aria-pressed", String(Number(button.dataset.part) === state.part));
  }
}

// 数（セット、曲の種類）は「よく掛けた曲」の数え方なので、ほかのタブでは出さない（DJ した回数と混ざるため）
function renderInfo() {
  const { data } = state;
  if (!data) return;
  const parts = [data.breakdown.length > 1 ? `${data.breakdown.length} ソフトの合計` : data.source, data.periodLabel];
  if (state.tab === "list") parts.push(`${data.setCount} セット`, `${data.trackCount} 曲`);
  $("info").textContent = parts.join(" ・ ");
  $("info").title = [data.source, ...parts.slice(1)].join(" ・ ");
}

// ---- データ ----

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
  const parts = [`${day.date}（${weekday}）`, time, `${numberText(day.songs)} 曲`];
  if (day.opens) parts.push(`${day.opens} を開く`);
  return parts.join(" ・ ");
}

function renderSummary(data) {
  const { rewind } = data;
  $("rw-heading").textContent = rewind.heading;
  $("rw-none").hidden = rewind.songs > 0 || rewind.calendar.days.length > 0;
  renderTotals(rewind);
  const rows = data.breakdown.map(({ label, plays, seconds, timeSource, skipped }) => {
    const correction = timeSource === "serato_load" ? "読込時刻" :
      timeSource === "fallback" ? "補正なし" :
      `${timeSource.endsWith("_default") ? "初期値 " : "補正 "}${seconds} 秒`;
    return `${label} ${numberText(plays)} 件（${correction}）` + (skipped ? ` ※ ${skipped} 件を除外` : "");
  });
  $("rw-breakdown").hidden = rows.length < 2;
  $("rw-breakdown").textContent = `再生記録　${rows.join("  /  ")}`;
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
  if (!day || state.busy) return;
  await loaded;
  if (!calendarDays().includes(day)) return;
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

// ---- まとめ画像「夜明けまで」 ----

// DJ した回数は「データ」の集計値。曲のセット数やヒートマップの日数とは異なる。
function artSettings(data) {
  return { scene: data.scene, unit: data.heatmap, djCount: data.djs ? data.rewind.djs : 0 };
}

// 年の数字と、カレンダー・曲名の並びは同じ期間のものを使う。
// 直近 1 年は、見出しに期間、3 枚目の数字には期間の最終年を入れる。
function prepareArt(data, djChoice = null) {
  if (!data.entries.length) return null;
  const { first, last, days } = data.rewind.calendar;
  const titles = data.entries.slice(0, 250).map((entry) => entry.title?.trim().slice(0, 256) || "—");
  return {
    ...data.art,
    dj: data.art.dj || djChoice || "",
    first,
    last,
    yr: data.art.end.slice(0, 4),
    recent: data.period === "recent",
    days: Object.fromEntries(days.map((day) => [day.date, day.level])),
    ...artSettings(data),
    n: data.entries.length,
    artist: data.entries[0].artist?.trim() || "",
    titles,
  };
}

// 原寸で一度描き、全景・各面の表示と保存で同じ画素を使う。
function renderArt(firstOnly = false) {
  const canvases = $("frame").children;
  if (!state.art) {
    for (const canvas of canvases) canvas.width = 0;
    return;
  }
  for (let i = 0; i < (firstOnly ? 1 : canvases.length); i++) {
    RewindArt.draw(canvases[i], state.art, i);
  }
}

// 表示倍率は書き出しの大きさとは独立。スクロールバーがあっても、
// 「全体」に戻すときはバーを除く前の領域を使う。
function previewScale(mode, width, height, availableWidth, availableHeight) {
  if (mode === "original") return 1;
  if (mode === "720") return Math.min(1, 720 / width);
  return Math.min(1, availableWidth / width, availableHeight / height);
}

function resizePreview() {
  if (state.tab !== "image" || !state.art || document.body.classList.contains("capturing")) return;
  const view = $("image-view");
  if (!view.offsetWidth || !view.offsetHeight) return;
  const paper = $("image-paper");
  const { width, height, parts, scenes } = RewindArt;
  const mode = $("zoom").value;
  const shown = width * (state.part ? 1 : parts.length);
  const scale = previewScale(mode, mode === "720" ? width : shown, height, view.offsetWidth, view.offsetHeight);
  paper.style.setProperty("--preview-scale", String(scale));
  paper.style.setProperty("--preview-left", -(Math.max(0, state.part - 1) * width) + "px");
  paper.style.setProperty("--preview-width", shown * scale + "px");
  paper.style.setProperty("--preview-height", height * scale + "px");
  const name = state.part ? parts[state.part - 1] : parts.join("、");
  const count = state.part <= 1 && state.art.djCount > 0 ? `、DJ した回数 ${state.art.djCount} 回` : "";
  $("frame").setAttribute("aria-label", "夜明けまで、" + scenes[state.art.scene].name + "、" + name + count);
  const button = $("zoom-image");
  button.hidden = mode === "fit" && scale === 1;
  button.classList.toggle("enlarged", mode !== "fit");
  button.title = mode !== "fit" ? "全体を表示" : state.part ? "画像を拡大" : "クリックした画像を拡大";
  button.setAttribute("aria-label", button.title);
}

// クリックした所を拡大後も見せる。選択欄とキーボードで拡大したときは先頭から。
function changeZoom(x = 0.5, y = 0) {
  resizePreview();
  const view = $("image-view");
  const paper = $("image-paper");
  view.scrollLeft = x * paper.offsetWidth - view.clientWidth / 2;
  view.scrollTop = y * paper.offsetHeight - view.clientHeight / 2;
}

function selectPart(part, mode = "fit", x, y) {
  if (state.busy || !state.art) return;
  state.part = part;
  state.fromWhole = false;
  $("zoom").value = mode;
  renderFields();
  changeZoom(x, y);
}

function toggleZoom(event) {
  if ($("zoom").value !== "fit") {
    selectPart(state.fromWhole ? 0 : state.part);
    return;
  }
  const whole = !state.part;
  const rect = $("image-paper").getBoundingClientRect();
  const width = rect.width / (whole ? 3 : 1);
  const x = event.detail ? (event.clientX - rect.left) / width : 0.5;
  const page = whole ? Math.min(2, Math.max(0, Math.floor(x))) : 0;
  const y = event.detail ? (event.clientY - rect.top) / rect.height : 0;
  selectPart(state.part || page + 1, width < 720 ? "720" : "original", x - page, y);
  state.fromWhole = whole;
}

function onImageKey(event) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || state.busy || !state.art) return;
  if (!["ArrowLeft", "ArrowRight", "Escape"].includes(event.key)) return;
  event.preventDefault();
  const part = event.key === "Escape" ? 0 : Math.max(0, Math.min(3, state.part + (event.key === "ArrowLeft" ? -1 : 1)));
  const fromWhole = state.fromWhole;
  selectPart(part, part ? $("zoom").value : "fit");
  state.fromWhole = part !== 0 && fromWhole;
  if ($("parts").contains(event.target)) $("parts").children[part].focus({ preventScroll: true });
}

// ---- 設定（背景、件数など） ----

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
  if (result.ok) {
    const { scene, heatmap, djs, count } = result;
    Object.assign(state.data, { scene, heatmap, djs, count });
    warnIfUnsaved(result);
  } else {
    failures++;
    showToast(reasonText(result.reason), [], true);
  }
  // 最後の変更が失敗したときも、直前までに受理された内容を表示する。
  if (arranging !== 1 || !state.data) return;
  renderSettings(state.data);
  const next = artSettings(state.data);
  if (state.art && Object.keys(next).some((key) => state.art[key] !== next[key])) {
    const firstOnly = state.art.scene === next.scene;
    Object.assign(state.art, next);
    renderArt(firstOnly);
    resizePreview();
  }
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
  if (tab === "image") resizePreview();
  if (changed) window.scrollTo(0, state.scroll[tab]);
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

function nextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

// 枠のページ上の位置と大きさ。撮影の間は上のバーを流れの中に戻し、先頭まで戻す。
// 撮影はウィンドウの中身を一瞬切り替えるので、その前に今の見た目の静止画を重ね（freeze_ranking）、
// 元の見た目に戻してから外す。保存ではダイアログを閉じるまで重ねたままにする
async function withClip(action) {
  // 文字の選択や拡大表示の位置によらず、3 枚の左上を撮影の起点にする
  window.getSelection()?.removeAllRanges();
  const scrollX = window.scrollX;
  const scrollY = window.scrollY;
  const { scrollLeft, scrollTop } = $("image-view");
  await call("freeze_ranking", true);
  // 撮る間は表示の幅が枠まで広がる。上のバーの折り返しが変わって枠がずれないよう、今の幅にとどめる
  document.body.style.width = `${document.documentElement.clientWidth}px`;
  document.body.classList.add("capturing");
  window.scrollTo(0, 0);
  try {
    await nextFrame();
    const rect = $("frame").getBoundingClientRect();
    return await action({
      clip: {
        x: rect.left + window.scrollX,
        y: rect.top + window.scrollY,
        width: rect.width,
        height: rect.height,
      },
      scale: 1,
      pixelRatio: window.devicePixelRatio,
    });
  } finally {
    document.body.classList.remove("capturing");
    document.body.style.width = "";
    resizePreview();
    $("image-view").scrollLeft = scrollLeft;
    $("image-view").scrollTop = scrollTop;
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
  const controls = [
    ...[...IMAGE_ACTIONS, "copy-text", ...CONTROLS].map((id) => $(id)),
    ...document.querySelectorAll("#parts button, #scene button, .pv-tabs button"),
  ];
  for (const control of controls) control.disabled = true;
  try {
    // 期間や背景を変えた直後なら、その内容になってから書き出す
    const before = failures;
    await Promise.all([loaded, arranged]);
    // 変えられなかったら、前の内容のまま書き出さない（知らせは出ている）
    if (failures === before) await task();
  } finally {
    state.busy = false;
    for (const control of controls) control.disabled = false;
    renderFields();
    // WebView2 は close の直後にも、閉じたダイアログ内にフォーカスを残すことがある。
    const active = document.activeElement;
    if (controls.includes(focused) && (active === document.body || $("dj-dialog").contains(active))) {
      // 設定に保存すると「DJ 名を入力…」が消えるので、その隣へ戻す。
      (focused.hidden ? $("djs") : focused).focus({ preventScroll: true });
    }
  }
}

// 操作欄からも、画像を書き出す直前からも同じダイアログを使う。
function syncDjInput() {
  const empty = !$("dj-name").value.trim();
  $("dj-apply").disabled = empty;
  $("dj-remember").disabled = empty;
}

async function askImageDj(action = "") {
  const input = $("dj-name");
  const remember = $("dj-remember");
  input.value = state.art.dj;
  remember.checked = false;
  $("dj-remember-field").hidden = state.data.fromBundle;
  $("dj-title").textContent = action ? "画像に DJ 名を入れますか？" : "画像の DJ 名";
  $("dj-apply").textContent = action ? "名前を入れて" + action : "反映する";
  $("dj-skip").textContent = action ? "名前なしで" + action : "名前なしにする";
  syncDjInput();
  const asked = askDialog($("dj-dialog"), input);
  input.select();
  const choice = await asked;
  if (choice !== "apply" && choice !== "skip") return null;
  const name = choice === "apply" ? input.value.trim() : "";
  if (choice === "apply" && !name) return null;

  let saved = true;
  if (name && remember.checked && !state.data.fromBundle) {
    const result = await call("update_ranking_layout", { djName: name });
    if (!result.ok) {
      showToast(reasonText(result.reason), [], true);
      return null;
    }
    saved = result.saved;
    state.data.art.dj = result.djName;
    state.djChoice = null;
  } else {
    state.djChoice = name;
  }
  state.art.dj = state.data.art.dj || state.djChoice;
  renderArt();
  renderFields();
  resizePreview();
  // ダイアログを閉じ、入力後の 3 枚が見えるようになってから撮影中の静止画を作る。
  await nextFrame();
  return { saved };
}

function editImageDj() {
  return run(async () => {
    if (!state.art || state.data.art.dj) return;
    const choice = await askImageDj();
    if (choice) warnIfUnsaved(choice);
  });
}

function withImage(action, task) {
  return run(async () => {
    if (!state.art || state.tab !== "image") return;
    let choice;
    if (!state.art.dj && state.djChoice === null) {
      choice = await askImageDj(action);
      if (!choice) return;
    }
    await task(choice);
  });
}

function exportImage(action, capture, message) {
  return withImage(action, async (choice) => {
    const result = await withClip(capture);
    if (choice?.saved === false) {
      if (result.ok) result.warnings = [...(result.warnings || []), UNSAVED_MESSAGE];
      else warnIfUnsaved(choice);
    }
    report(result, message);
  });
}

function saveImage(set = false) {
  return exportImage(
    "保存…",
    (options) => call("save_ranking_image", { ...options, part: set ? "set" : state.part }),
    (r) => (set ? "3 枚を保存しました。" : "画像を保存しました。") + " " + r.path,
  );
}

function copyPart(options, part) {
  return call("copy_ranking_image", { ...options, part });
}

function copyImage() {
  return exportImage("コピー", (options) => copyPart(options, state.part), () => "画像をコピーしました。");
}

// 見本とコピーする範囲は、元の画面の選択、表示倍率、スクロール位置に関係なく決める。
function shareImages() {
  const images = Array.from($("frame").children);
  return [1, 2, 3, 0].map((part) => {
    const selected = part ? [images[part - 1]] : images;
    const thumbnail = document.createElement("canvas");
    thumbnail.width = selected.length * 96;
    thumbnail.height = 144;
    const ctx = thumbnail.getContext("2d");
    selected.forEach((image, i) => ctx.drawImage(image, i * 96, 0, 96, 144));
    const description = part ? RewindArt.parts[part - 1] : "3 枚を横につないだ 1 枚";
    return { part, thumbnail, description };
  });
}

function showShare() {
  return withImage("次へ", async (choice) => {
    await ImageShare.show(ImageShare.rewind(state.art), state.request, shareImages(), (part) =>
      withClip((options) => copyPart(options, part)),
    );
    if (choice) warnIfUnsaved(choice);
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
    document.documentElement.style.setProperty("--bar-height", `${bar.getBoundingClientRect().height}px`);
  }).observe(bar);
}

function start() {
  guardBrowserBehavior();
  watchBarHeight();
  new ResizeObserver(resizePreview).observe($("image-view"));
  setTab(state.tab);
  $("zoom").addEventListener("change", () => {
    state.fromWhole = false;
    changeZoom();
  });
  $("zoom-image").addEventListener("click", toggleZoom);
  $("stage").addEventListener("keydown", onImageKey);
  for (const button of $("parts").children) {
    button.addEventListener("click", () => selectPart(Number(button.dataset.part)));
  }
  $("period").addEventListener("change", () => load($("period").value));
  $("choose-sources").addEventListener("click", chooseSources);
  $("sources-main").addEventListener("click", () => $("sources-dialog").close("main"));
  $("sources-cancel").addEventListener("click", () => $("sources-dialog").close());
  $("count").addEventListener("change", () => updateLayout({ count: Number($("count").value) }));
  for (const button of $("scene").children) {
    button.addEventListener("click", () => {
      const scene = button.dataset.scene;
      if (button.getAttribute("aria-pressed") === "true") return;
      markScene(scene);
      updateLayout({ scene });
    });
  }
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
  $("edit-dj").addEventListener("click", editImageDj);
  $("dj-name").addEventListener("input", syncDjInput);
  $("dj-cancel").addEventListener("click", () => $("dj-dialog").close());
  $("dj-skip").addEventListener("click", () => $("dj-dialog").close("skip"));
  $("save-image").addEventListener("click", () => saveImage());
  $("save-set").addEventListener("click", () => saveImage(true));
  $("copy-image").addEventListener("click", () => copyImage());
  $("share-image").addEventListener("click", showShare);
  // F5 は選んだ期間のまま読み直す（ブラウザの再読み込みはさせない。撮影などの最中は何もしない）
  document.addEventListener("keydown", (event) => {
    if (event.key !== "F5") return;
    event.preventDefault();
    if (!state.busy && !event.repeat && !$("sources-dialog").open) load(undefined, state.sources, { refresh: true });
  });
  bindToast();
  load();
}

onReady(start);
