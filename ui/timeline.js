// 曲の表の上の帯（タイムライン）。曲の長さを横の長さで並べ、選んだ曲と 0:00 の位置を見せる。
// ここは並べて描き、マウスの下の曲の番号を返すだけ。何を選ぶかは app.js が決める。
// 曲が多い月でも軽いように、曲ごとの要素を作らず 1 枚の canvas に描く。
"use strict";

// 端の曲（後ろに続く曲が無いか、長く空いている）の長さは分からないので、ほかの曲の長さの中央値で描く。
// 比べる曲も無いときの長さ（秒）
const TIMELINE_DEFAULT_SEC = 180;
// 切れ目は実際の長さで空けるが、1 つはこの秒数まで、合わせて幅のこの割合までに縮める（日をまたぐ一覧で曲が見えなくなるため）
const TIMELINE_GAP_MAX_SEC = 1200;
const TIMELINE_GAP_SHARE = 0.25;
// 目盛りの間隔の候補（秒）と、目盛りの文字の間の最小の幅（px）
const TIMELINE_STEPS = [60, 300, 600, 900, 1800, 3600, 7200, 14400];
const TIMELINE_LABEL_WIDTH = 64;
const TIMELINE_DAY_SEC = 86400;

// 曲を横に並べる。tracks は list_tracks の曲（startMs、gapSec、clock、date）、longGapSec は切れ目とみなす間隔。
// bars は曲ごとの { x, w }（px）、ticks は目盛りの { x, text }
function timelineLayout(tracks, width, longGapSec) {
  const count = tracks.length;
  if (!count || width <= 0) return { bars: [], ticks: [] };
  // 次の曲までの秒数。最後の曲と、切れ目の前の曲は null
  const lengths = tracks.map((_, i) => {
    const gap = tracks[i + 1]?.gapSec ?? null;
    return gap === null || gap >= longGapSec ? null : Math.max(0, gap);
  });
  const known = lengths.filter((sec) => sec !== null).sort((a, b) => a - b);
  const typical = known.length ? known[Math.floor(known.length / 2)] || TIMELINE_DEFAULT_SEC : TIMELINE_DEFAULT_SEC;
  const played = lengths.map((sec) => sec ?? typical);
  const blanks = lengths.map((sec, i) => {
    if (sec !== null || i === count - 1) return 0;
    return Math.min(TIMELINE_GAP_MAX_SEC, Math.max(0, (tracks[i + 1].gapSec ?? 0) - typical));
  });
  const total = (values) => values.reduce((sum, value) => sum + value, 0);
  const playedSec = total(played);
  const blankSec = total(blanks);
  const blankMax = (playedSec * TIMELINE_GAP_SHARE) / (1 - TIMELINE_GAP_SHARE);
  const squeeze = blankSec > blankMax ? blankMax / blankSec : 1;
  const scale = width / (playedSec + blankSec * squeeze);

  const bars = [];
  let x = 0;
  for (let i = 0; i < count; i++) {
    bars.push({ x, w: played[i] * scale });
    x += (played[i] + blanks[i] * squeeze) * scale;
  }
  return { bars, ticks: timelineTicks(tracks, bars, played, lengths, scale) };
}

// 1 日より長い一覧は、日が変わる所に日付を、ほかは切りのよい時刻を書く
function timelineTicks(tracks, bars, played, lengths, scale) {
  const spanSec = (tracks[tracks.length - 1].startMs - tracks[0].startMs) / 1000;
  if (spanSec >= TIMELINE_DAY_SEC) {
    return tracks.flatMap((track, i) => {
      if (i > 0 && (lengths[i - 1] !== null || track.date === tracks[i - 1].date)) return [];
      const [, month, day] = track.date.split("-").map(Number);
      return [{ x: bars[i].x, text: `${month}/${day}` }];
    });
  }
  const step =
    TIMELINE_STEPS.find((sec) => sec * scale >= TIMELINE_LABEL_WIDTH) ?? TIMELINE_STEPS[TIMELINE_STEPS.length - 1];
  return tracks.flatMap((track, i) => {
    const [h, m, s] = track.clock.split(":").map(Number);
    const start = h * 3600 + m * 60 + s;
    const ticks = [];
    for (let at = Math.ceil(start / step) * step; at < start + played[i]; at += step) {
      const minutes = Math.floor((at % TIMELINE_DAY_SEC) / 60);
      const text = `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
      ticks.push({ x: bars[i].x + (at - start) * scale, text });
    }
    return ticks;
  });
}

// x（px）にある曲の番号。切れ目の上なら -1
function timelineHit(bars, x) {
  return bars.findIndex((bar) => x >= bar.x && x < bar.x + bar.w);
}

// 帯の寸法（px）。0:00 の印は帯の上下に少しはみ出させる
const TIMELINE_BAR = { top: 3, height: 16, text: 34 };

// view: { selected(index), base }。色と書体は canvas の CSS（styles.css の変数）から取る
function drawTimeline(canvas, layout, view) {
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  const ratio = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * ratio);
  canvas.height = Math.round(height * ratio);
  const context = canvas.getContext("2d");
  context.scale(ratio, ratio);
  const style = getComputedStyle(canvas);
  const color = (name) => style.getPropertyValue(name).trim();
  const wave = color("--wave");
  const accent = color("--accent");
  const { top, height: barHeight, text: textY } = TIMELINE_BAR;

  // 曲の間のすき間。曲が細かいときは詰める
  const average = layout.bars.length ? width / layout.bars.length : 0;
  const space = average >= 10 ? 2 : average >= 4 ? 1 : 0;
  layout.bars.forEach((bar, index) => {
    context.fillStyle = view.selected(index) ? accent : wave;
    const w = Math.max(1, bar.w - space);
    context.beginPath();
    context.roundRect(bar.x, top, w, barHeight, Math.min(2, w / 2));
    context.fill();
  });

  const base = layout.bars[view.base];
  if (base) {
    context.fillStyle = color("--cue");
    context.fillRect(Math.max(0, base.x - space), 0, 2, barHeight + top * 2);
  }

  context.fillStyle = color("--muted");
  context.font = `12px ${style.fontFamily}`;
  context.textBaseline = "alphabetic";
  let right = -Infinity;
  for (const tick of layout.ticks) {
    const textWidth = context.measureText(tick.text).width;
    const left = Math.min(width - textWidth, Math.max(0, tick.x - textWidth / 2));
    // 前の文字に重なるものは書かない
    if (left < right + 8) continue;
    context.fillText(tick.text, left, textY);
    right = left + textWidth;
  }
}
