// メインメニューのバー（描くだけの部品）。
// どのメニューを開くか、どの項目を光らせるか、押せるかは app.js が決めて渡す（menuModel と state.menubar）。
// ここはそれを描き、クリックとマウスの動きを app.js の handlers へそのまま渡す。キーは app.js が受ける。
"use strict";

// model: [{ label, key, items: [{ label, shortcut?, disabled?, checked?, heading?, separator? }] }]
// view: { open: 開いているメニューの番号か -1, active: キーで選んでいるメニューの番号か -1, item: 光らせる項目の番号か -1 }
// handlers: { top(index), hoverTop(index), item(index), hoverItem(index) }
function renderMenubar(root, panel, model, view, handlers) {
  // メニューを使っている間は、光らせるのを view の 1 つだけにする（マウスの下は光らせない）
  root.classList.toggle("is-engaged", view.open >= 0 || view.active >= 0);
  root.textContent = "";
  model.forEach((menu, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "menubar-top";
    button.tabIndex = -1;
    button.setAttribute("aria-haspopup", "true");
    button.setAttribute("aria-expanded", String(view.open === index));
    button.classList.toggle("is-active", view.open === index || view.active === index);
    const label = document.createElement("span");
    label.textContent = menu.label;
    const key = document.createElement("span");
    key.className = "menubar-key";
    key.textContent = `(${menu.key})`;
    button.append(label, key);
    button.addEventListener("mousedown", (event) => {
      // フォーカスを動かさない（一覧の選択とキーの受け先を保つ）
      event.preventDefault();
      if (event.button === 0) handlers.top(index);
    });
    button.addEventListener("mousemove", (event) => {
      if (isRealMove(event)) handlers.hoverTop(index);
    });
    root.append(button);
  });

  // 同じメニューの描き直し（光らせる項目が変わったとき）では、スクロールの位置を残す
  const scrollTop = panel.dataset.open === String(view.open) ? panel.scrollTop : 0;
  panel.dataset.open = String(view.open);
  panel.textContent = "";
  if (view.open < 0) {
    panel.hidden = true;
    return;
  }
  model[view.open].items.forEach((item, index) => {
    if (item.separator) {
      const sep = document.createElement("div");
      sep.className = "menu-sep";
      panel.append(sep);
      return;
    }
    if (item.heading) {
      const heading = document.createElement("div");
      heading.className = "menu-label";
      heading.textContent = item.label;
      panel.append(heading);
      return;
    }
    const button = document.createElement("button");
    button.type = "button";
    button.tabIndex = -1;
    button.disabled = Boolean(item.disabled);
    button.classList.toggle("is-active", view.item === index);
    if (item.checked !== undefined) {
      button.setAttribute("role", "menuitemradio");
      button.setAttribute("aria-checked", String(item.checked));
    }
    const label = document.createElement("span");
    label.className = "menu-text";
    label.textContent = item.label;
    button.append(label);
    if (item.shortcut) {
      const shortcut = document.createElement("span");
      shortcut.className = "menu-shortcut";
      shortcut.textContent = item.shortcut;
      button.append(shortcut);
    }
    button.addEventListener("mousedown", (event) => event.preventDefault());
    button.addEventListener("click", () => handlers.item(index));
    button.addEventListener("mousemove", (event) => {
      if (isRealMove(event)) handlers.hoverItem(index);
    });
    panel.append(button);
  });
  // 開いたメニューの名前の下に出す（画面の右と下からはみ出さないように。下は入る高さにしてスクロールさせる）
  panel.hidden = false;
  const top = root.children[view.open].getBoundingClientRect();
  panel.style.maxHeight = `${Math.max(80, window.innerHeight - top.bottom - 4)}px`;
  const width = panel.getBoundingClientRect().width;
  panel.style.left = `${Math.max(4, Math.min(top.left, window.innerWidth - width - 4))}px`;
  panel.style.top = `${top.bottom}px`;
  panel.scrollTop = scrollTop;
}
