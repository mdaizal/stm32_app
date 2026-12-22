import { followSnapshots, type Backend } from "./backend";
import { mountBoard } from "./board";
import { mountConnection } from "./connection";
import { mountConsole } from "./console";
import { createNotice, h } from "./dom";

/** Builds the page. In `production` it cannot be reloaded, which would lose the view and the input. */
export function startApp(root: HTMLElement, backend: Backend, production: boolean) {
  const notice = createNotice();
  const connection = h("header");
  const board = tab("board", "Board");
  const console = tab("console", "Console");
  const logging = h("span", { class: "tab-log" }, "logging");
  logging.hidden = true;
  console.tab.append(" ", logging);
  const tabs = [board, console];
  root.append(
    connection,
    notice.element,
    h("div", { class: "tabs", role: "tablist", "aria-label": "Views" }, ...tabs.map((t) => t.tab)),
    h("main", {}, ...tabs.map((t) => t.panel)),
  );

  function select(index: number) {
    tabs.forEach((t, i) => {
      t.tab.setAttribute("aria-selected", String(i === index));
      t.tab.tabIndex = i === index ? 0 : -1;
      t.panel.hidden = i !== index;
    });
  }
  tabs.forEach((t, i) => {
    t.tab.addEventListener("click", () => select(i));
    t.tab.addEventListener("keydown", (event) => {
      const last = tabs.length - 1;
      const target = {
        ArrowLeft: i === 0 ? last : i - 1,
        ArrowRight: i === last ? 0 : i + 1,
        Home: 0,
        End: last,
      }[event.key];
      if (target === undefined) return;
      event.preventDefault();
      select(target);
      tabs[target].tab.focus();
    });
  });
  select(0);

  // Mounted before the guard, which marks the keys as handled.
  const views = [
    mountConnection(connection, backend),
    mountBoard(board.panel, backend),
    mountConsole(console.panel, backend, notice),
  ];
  guardPage(root, production);

  followSnapshots(backend, (snapshot) => {
    logging.hidden = snapshot.logPath === null;
    for (const show of views) show(snapshot);
  }).catch(notice.show);
}

function tab(name: string, label: string) {
  return {
    tab: h("button", { type: "button", role: "tab", id: `tab-${name}`, "aria-controls": `panel-${name}` }, label),
    panel: h("div", { role: "tabpanel", id: `panel-${name}`, "aria-labelledby": `tab-${name}` }),
  };
}

/** Keeps the webview from acting on the app's keys, and from offering to reload the page. */
function guardPage(root: HTMLElement, production: boolean) {
  document.addEventListener("keydown", (event) => {
    if (!root.isConnected) return;
    const reload =
      event.key === "BrowserRefresh" || ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "r");
    if (/^F[2-7]$/.test(event.key) || (production && reload)) event.preventDefault();
  });
  document.addEventListener("contextmenu", (event) => {
    if (!root.isConnected || !production) return;
    // The menu for an input or a selection has Copy, and no Reload.
    const target = event.target as Element;
    const inSelection = getSelection()?.isCollapsed === false && getSelection()!.containsNode(target, true);
    if (!inSelection && !target.closest("input[type=text]")) event.preventDefault();
  });
}
