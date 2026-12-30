// ブラウザーを起動せず、本体と同じ帯の計算を使う。単独では node --test src-tauri/tests/timeline.test.mjs で実行。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("../../ui/timeline.js", import.meta.url), "utf8");
const { trackBreak, timelineLayout, timelineHit, selectedPlaySeconds } = runInNewContext(source + "\n({ trackBreak, timelineLayout, timelineHit, selectedPlaySeconds })");

function tracks(times) {
  return times.map(([start, lengthSec], i) => {
    const startMs = start * 1000;
    const stamp = new Date(startMs).toISOString();
    return { startMs, lengthSec, date: stamp.slice(0, 10), clock: stamp.slice(11, 19), gapSec: i ? start - times[i - 1][0] : null };
  });
}

test("表は前の曲の終了予定から 30 秒ちょうどで区切る。長い曲の途中では区切らない", () => {
  const line = (lengthSec, gapSec) => trackBreak({ lengthSec }, { gapSec });
  assert.equal(line(120, 149.999), false);
  assert.equal(line(120, 150), true);
  assert.equal(line(1200, 700), false);
  assert.equal(line(10, 40), true);
  assert.equal(line(null, 599), false);
  assert.equal(line(null, 600), true);
});

test("2 分の曲の 3 分後に次の曲が始まると、2 分の帯の後に 1 分の空白が残る", () => {
  const { bars, groups } = timelineLayout(tracks([[0, 120], [180, 30]]), 420, 15);
  assert.equal(groups.length, 2);
  assert.deepEqual(Array.from(bars, (bar) => [bar.x, bar.w]), [[0, 240], [360, 60]]);
  assert.equal(timelineHit(bars, 239), 0);
  assert.equal(timelineHit(bars, 240), -1);
  assert.equal(timelineHit(bars, 359), -1);
  assert.equal(timelineHit(bars, 360), 1);
});

test("2 分の曲の 1 分後に次の曲が始まると、前は 1 分、最後は登録曲長で描く", () => {
  const { bars, groups } = timelineLayout(tracks([[0, 120], [60, 240]]), 600, 15);
  assert.equal(groups.length, 1);
  assert.equal(bars[0].w, 120);
  assert.equal(bars[1].x, 120);
  assert.equal(bars[1].w, 480);
  assert.equal(timelineHit(bars, 119), 0);
  assert.equal(timelineHit(bars, 120), 1);
  assert.equal(timelineHit(bars, 599), 1);
});

test("再生時間設定ちょうどまでを一括選択し、超えた空白はクリックしても選ばない", () => {
  const data = tracks([[0, 60], [75, 90], [180.001, 120], [300.001, 30]]);
  const { bars, groups } = timelineLayout(data, 800, 15);
  assert.deepEqual(Array.from(bars, (b) => [b.first, b.last]), [[0, 1], [0, 1], [2, 3], [2, 3]]);
  assert.equal(timelineHit(bars, (bars[0].w + bars[1].x) / 2), 0);
  assert.equal(timelineHit(bars, (groups[0].w + groups[1].x) / 2), -1);
  assert.equal(timelineLayout(data, 800, 0).groups.length, 3);
  assert.equal(timelineLayout(data, 800, 16).groups.length, 1);
});

test("先に始まった長い曲が、切り替え後の空白を埋めない", () => {
  const { bars } = timelineLayout(tracks([[0, 600], [60, 10], [500, 40], [615, 30], [661, 60]]), 720, 15);
  assert.deepEqual(Array.from(bars, (b) => b.last), [1, 1, 2, 3, 4]);
  assert.equal(timelineHit(bars, 250), -1);
});

test("同時開始は後の曲を表示し、まとめて選ぶときは両方を含める", () => {
  const { bars } = timelineLayout(tracks([[0, 600], [0, 60], [120, 60]]), 360, 15);
  assert.equal(bars[0].w, 0);
  assert.equal(timelineHit(bars, 0), 1);
  assert.equal(bars[1].first, 0);
  assert.equal(bars[1].last, 1);
  assert.equal(timelineHit(bars, 120), -1);
});

test("開始時刻の表示が同じミリ秒になっても、境界の前後を元の間隔で判定する", () => {
  const data = tracks([[0, 60.25], [75.25, 60.25], [150.500001, 120]]);
  for (const track of data) track.startMs = Math.floor(track.startMs);
  const { groups } = timelineLayout(data, 800, 15);
  assert.deepEqual(Array.from(groups, (g) => [g.first, g.last]), [[0, 1], [2, 2]]);
  assert.equal(trackBreak(data[0], { gapSec: 90.249999 }), false);
  assert.equal(trackBreak(data[0], { gapSec: 90.25 }), true);
});

test("月を表示するときは空白を詰めても曲長の比が変わらない", () => {
  const { bars, ticks } = timelineLayout(tracks([[0, 120], [86400 * 12, 360]]), 800, 15);
  assert.equal(bars[1].w, bars[0].w * 3);
  assert.equal(bars[1].x - bars[0].w, 200);
  assert.equal(bars[1].x + bars[1].w, 800);
  assert.deepEqual(Array.from(ticks, (t) => t.text), ["1/1", "1/13"]);
});

test("曲長がない曲だけを推定する。空の一覧と幅が 0 のときも処理できる", () => {
  const data = tracks([[0, null], [120, 240], [360, null]]);
  assert.equal(timelineLayout([], 480).bars.length, 0);
  assert.equal(timelineLayout(data, 0).bars.length, 0);
  assert.equal(timelineLayout(tracks([[0, null]]), 480).bars[0].w, 480);
  assert.deepEqual(Array.from(timelineLayout(data, 600).bars, (b) => b.w), [120, 240, 240]);
});

test("推定プレイ時間は帯を選んだ分だけ足す。重なり、曲間の空白、選択外を含めない", () => {
  const rows = tracks([[0, 200], [120, 180], [3600, 300], [3780, 200.5]]);
  rows.forEach((t, i) => { t.id = String(i); });
  for (const width of [0, 180, 720]) {
    const { bars } = timelineLayout(rows, width, 45);
    const total = (...ids) => selectedPlaySeconds(rows, bars, new Set(ids));
    assert.equal(total("0"), 120);
    assert.equal(total("1"), 180);
    assert.equal(total("0", "2", "3"), 500.5);
    assert.equal(total("0", "1", "2", "3"), 680.5);
    assert.equal(total(), 0);
  }
});

test("長さが不明なら帯と同じ間隔の見積もりを使う", () => {
  const rows = tracks([[0, null], [125, null], [305, null]]);
  rows.forEach((t, i) => { t.id = String(i); });
  const { bars } = timelineLayout(rows, 640);
  assert.equal(selectedPlaySeconds(rows, bars, new Set(["0", "2"])), 305);
});
