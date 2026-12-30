// セトリと Rewind の投稿準備。投稿画面を開く操作と、本文や画像のコピーを分ける。
"use strict";

const ImageShare = (() => {
  // 候補は固定。手で書いた別のタグ（#MixlinerRewind など）や URL の一部には触れない。
  function tagPattern(tag) {
    return new RegExp(`(?<!\\S)${tag}(?![\\p{L}\\p{M}\\p{N}_])`, "giu");
  }

  function toggleTag(text, tag) {
    const pattern = tagPattern(tag);
    if (!pattern.test(text)) {
      const separator = !text || /\s$/u.test(text) ? "" : /(?:^|\s)#[^\s]+$/u.test(text) ? " " : "\n\n";
      return text + separator + tag;
    }
    // 取り除くのはタグと隣の区切りだけ。投稿文の改行やほかの行の空白はそのまま。
    const remove = new RegExp(`\\n\\n${pattern.source}$| ?${pattern.source} ?`, "giu");
    return text.replace(remove, (s) => s.startsWith(" ") && s.endsWith(" ") ? " " : "");
  }

  function draft(name, body, defaults, optional) {
    let text = body;
    for (const tag of defaults) {
      if (!tagPattern(tag).test(text)) text = toggleTag(text, tag);
    }
    return { name, text, tags: [...defaults, ...optional] };
  }

  function setlist(title, count) {
    const name = title.trim();
    const body = `${name ? name + " の" : ""}セットリスト（${count} 曲）`;
    return draft(name || "セットリスト", body, ["#Mixliner", "#セットリスト"], ["#VRChatDJ"]);
  }

  function rewind(art) {
    const period = art.recent ? "直近 1 年" : `${art.yr} 年`;
    const hours = Math.floor(art.mins / 60);
    const duration = (hours ? `${hours} 時間 ` : "") + `${art.mins % 60} 分`;
    const count = art.djCount ? `${art.djCount} 回・` : "";
    const body = `${period}の DJ 記録\n${count}${duration}・${art.n} 曲`;
    return draft("Rewind", body, ["#MixlinerRewind"], ["#Mixliner", "#VRChatDJ"]);
  }

  // 投稿先に渡した本文と、コピーした本文だけを同じウィンドウの中で覚える。
  let last = null;

  async function show({ name, text, tags }, key, images, copyImage) {
    const dialog = document.createElement("dialog");
    dialog.className = "dialog share-dialog";
    dialog.setAttribute("aria-labelledby", "share-title");
    dialog.setAttribute("aria-describedby", "share-note share-paste");
    const paste = images.length === 1 ? "「画像をコピー」を押したら" : "1 枚コピーするたびに";
    dialog.innerHTML = `
      <div class="share-heading">
        <h2 id="share-title">SNS 投稿の準備</h2>
        <span id="share-note">ここでは投稿されません。</span>
      </div>
      <label for="share-text">投稿文</label>
      <textarea id="share-text" rows="4" spellcheck="false" autocomplete="off" autofocus></textarea>
      <div class="share-tags" role="group" aria-label="ハッシュタグの候補"></div>
      <div class="dialog-actions">
        <button type="button" id="share-copy-text">本文をコピー</button>
        <button type="button" value="x">本文を入れて X を開く</button>
        <button type="button" value="bluesky">本文を入れて Bluesky を開く</button>
      </div>
      <div class="share-pictures" role="group" aria-labelledby="share-label" aria-describedby="share-paste">
        <strong id="share-label">画像</strong>
        <span id="share-paste">${paste}、SNS の投稿欄で <kbd>Ctrl+V</kbd> を押してください。</span>
        <div class="share-images"></div>
      </div>
      <div class="share-footer">
        <span id="share-status" role="status" aria-atomic="true"></span>
        <button type="button" id="share-close">閉じる</button>
      </div>`;
    const input = dialog.querySelector("textarea");
    input.value = last && last.key === key && last.initial === text ? last.text : text;
    const copyText = dialog.querySelector("#share-copy-text");
    const status = dialog.querySelector("#share-status");
    const buttons = dialog.querySelector(".share-tags");
    function sync() {
      copyText.disabled = !input.value.trim();
      for (const button of buttons.children) {
        const pressed = tagPattern(button.textContent).test(input.value);
        button.setAttribute("aria-pressed", String(pressed));
      }
    }
    for (const tag of tags) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = tag;
      button.addEventListener("click", () => {
        input.value = toggleTag(input.value, tag);
        input.scrollTop = input.scrollHeight;
        sync();
      });
      buttons.append(button);
    }
    input.addEventListener("input", sync);
    sync();

    // 撮影中に次のコピーで上書きしたり、画面を閉じて別の書き出しを始めたりしない。
    let busy = false;
    async function perform(button, action, message, remember = false) {
      if (busy) return;
      busy = true;
      input.readOnly = true;
      const controls = dialog.querySelectorAll("button");
      for (const control of controls) control.disabled = true;
      status.textContent = button.closest(".share-images") ? "画像をコピーしています…" : "";
      status.classList.remove("is-error");
      try {
        const result = await action();
        if (!result.ok) {
          status.classList.add("is-error");
          status.textContent = reasonText(result.reason);
          return;
        }
        if (remember) last = { key, initial: text, text: input.value };
        status.textContent = [message, ...(result.warnings || [])].join(" ");
      } catch {
        status.classList.add("is-error");
        status.textContent = reasonText("internal");
      } finally {
        for (const control of controls) control.disabled = false;
        input.readOnly = false;
        sync();
        busy = false;
        button.focus({ preventScroll: true });
      }
    }

    const copied = (what) => `${what}をコピーしました。投稿欄で Ctrl+V を押してください。`;
    copyText.addEventListener("click", () =>
      perform(copyText, () => call("copy_share_text", input.value), copied("本文"), true),
    );
    for (const button of dialog.querySelectorAll("button[value]")) {
      const service = button.value;
      const sns = service === "x" ? "X" : "Bluesky";
      button.addEventListener("click", () =>
        perform(
          button,
          () => call("open_share_composer", { service, text: input.value }),
          `${sns} の投稿画面を開きました。画像はここでコピーしてください。`,
          true,
        ),
      );
    }

    const gallery = dialog.querySelector(".share-images");
    gallery.classList.toggle("is-setlist", images.length === 1);
    for (const { thumbnail, part, description } of images) {
      const item = document.createElement("div");
      const thumb = document.createElement("div");
      thumb.className = "share-thumb";
      thumb.setAttribute("aria-hidden", "true");
      thumb.inert = true;
      thumb.append(thumbnail);
      item.append(thumb);
      const button = document.createElement("button");
      button.type = "button";
      let what = "画像";
      if (part === undefined) {
        const title = document.createElement("strong");
        title.textContent = name;
        item.append(title);
      } else {
        button.dataset.part = part;
        what = part === 0 ? "横長の 1 枚" : `${part} 枚目`;
        button.title = description;
        item.classList.toggle("is-panorama", part === 0);
      }
      button.textContent = part === 0 ? "横長でコピー" : `${what}をコピー`;
      button.addEventListener("click", () => perform(button, () => copyImage(part), copied(what)));
      item.append(button);
      gallery.append(item);
    }

    dialog.addEventListener("cancel", (event) => {
      if (busy) event.preventDefault();
    });
    dialog.querySelector("#share-close").addEventListener("click", () => dialog.close());
    document.body.append(dialog);
    try {
      await askDialog(dialog, input);
    } finally {
      dialog.remove();
    }
  }

  return { setlist, rewind, show, toggleTag };
})();
