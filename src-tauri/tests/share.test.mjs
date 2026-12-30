// SNS を開かずに、投稿文とハッシュタグ、画像のコピーを確かめる。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const read = (file) => readFileSync(new URL(`../../ui/${file}`, import.meta.url), "utf8");
const share = runInNewContext(read("share.js") + "\nImageShare");

test("投稿文を渡す操作と画像を 1 枚ずつ貼る操作を分けて案内する", () => {
  for (const file of ["preview.html", "ranking.html"]) {
    assert.match(read(file), /id="share-image"[^>]*>SNS 投稿の準備…<\/button>/);
  }
  const dialog = read("share.js");
  assert.match(dialog, /aria-describedby", "share-note share-paste"/);
  assert.match(dialog, /id="share-note">ここでは投稿されません。/);
  assert.match(dialog, /id="share-copy-text">本文をコピー/);
  assert.match(dialog, /value="x">本文を入れて X を開く/);
  assert.match(dialog, /value="bluesky">本文を入れて Bluesky を開く/);
  assert.match(dialog, /「画像をコピー」を押したら.+1 枚コピーするたびに/);
  assert.match(dialog, /SNS の投稿欄で <kbd>Ctrl\+V<\/kbd>/);
});

test("セトリではタイトルと曲数を使い、タグを候補から選べる", () => {
  const draft = share.setlist("  夜の港 & 海  ", 12);
  assert.equal(draft.name, "夜の港 & 海");
  assert.equal(draft.text, "夜の港 & 海 のセットリスト（12 曲）\n\n#Mixliner #セットリスト");
  assert.deepEqual([...draft.tags], ["#Mixliner", "#セットリスト", "#VRChatDJ"]);
  assert.equal(share.setlist("", 1).text, "セットリスト（1 曲）\n\n#Mixliner #セットリスト");
  assert.equal(share.setlist("#Mixliner Live", 3).text.match(/#Mixliner/g).length, 1);
});

test("Rewind の期間・時間・曲数・DJ 回数は画像とそろえ、名前や曲名は本文に足さない", () => {
  const art = { yr: "2026", mins: 6083, n: 779, dj: "架空 DJ", titles: ["架空の曲"], djCount: 0 };
  const draft = share.rewind(art);
  assert.equal(draft.text, "2026 年の DJ 記録\n101 時間 23 分・779 曲\n\n#MixlinerRewind");
  const recent = share.rewind({ ...art, recent: true, mins: 46, djCount: 2 });
  assert.equal(recent.text, "直近 1 年の DJ 記録\n2 回・46 分・779 曲\n\n#MixlinerRewind");
});

test("手入力の改行、別のタグ、URL は残し、同じタグを重ねない", () => {
  const body = "🎧 & +\n  改行\n\nhttps://example.invalid/#Mixliner\n\n#MixlinerRewind #Mixliner音楽";
  const added = share.toggleTag(body, "#Mixliner");
  assert.equal(added, body + " #Mixliner");
  assert.equal(share.toggleTag(added, "#Mixliner"), body);
  assert.equal(share.toggleTag("本文\n\n#MIXLINER", "#Mixliner"), "本文");
  assert.equal(share.toggleTag("本文 #Mixliner 続き\n\n", "#Mixliner"), "本文 続き\n\n");
  assert.equal(share.toggleTag("#Mixliner #セットリスト", "#Mixliner"), "#セットリスト");
  assert.equal(share.toggleTag("", "#VRChatDJ"), "#VRChatDJ");
});

test("Rewind の投稿準備では、元の選択を保って 3 枚と横長を個別に何度でもコピーできる", async () => {
  const calls = [];
  const ui = {
    COMMON_REASONS: {},
    newestOnly: (fn) => fn,
    onReady: () => {},
    report: () => {},
    $: () => ({ children: ["first", "second", "third"] }),
    document: {
      createElement: () => {
        const drawn = [];
        return { drawn, getContext: () => ({ drawImage: (image) => drawn.push(image) }) };
      },
    },
    ImageShare: { ...share },
    RewindArt: { parts: ["ヒートマップ", "BPM × KEY", "曲名"] },
    call: async (name, options) => {
      calls.push([name, options.part, options.share]);
      return { ok: true };
    },
  };
  const current = runInNewContext(read("ranking.js") + "\nstate", ui);
  current.art = { dj: "架空 DJ", yr: "2026", n: 50, mins: 100 };
  current.part = 2;
  ui.run = (task) => task();
  ui.withClip = (capture) => capture({});
  ui.ImageShare.show = async (_draft, _key, images, copy) => {
    assert.deepEqual(Array.from(images, (image) => image.part), [1, 2, 3, 0]);
    assert.deepEqual(Array.from(images, (image) => image.thumbnail.drawn), [
      ["first"], ["second"], ["third"], ["first", "second", "third"],
    ]);
    assert.deepEqual(calls, []);
    for (const part of [1, 2, 3, 0, 1]) await copy(part);
  };
  await ui.showShare();
  assert.equal(current.part, 2);
  await ui.copyImage();
  assert.deepEqual(calls, [1, 2, 3, 0, 1, 2].map((part) => ["copy_ranking_image", part, undefined]));
});
