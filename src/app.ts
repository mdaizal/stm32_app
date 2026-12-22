import { followSnapshots, type Backend } from "./backend";
import { mountConnection } from "./connection";
import { mountConsole } from "./console";
import { createNotice, h } from "./dom";

/** Builds the page. In `production` it cannot be reloaded, which would lose the view and the input. */
export function startApp(root: HTMLElement, backend: Backend, production: boolean) {
  const notice = createNotice();
  const connection = h("header");
  const console = h("main");
  root.append(connection, notice.element, console);

  // Mounted before the guard, which marks the keys as handled.
  const views = [mountConnection(connection, backend), mountConsole(console, backend)];
  guardPage(root, production);

  followSnapshots(backend, (snapshot) => {
    for (const show of views) show(snapshot);
  }).catch(notice.show);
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
