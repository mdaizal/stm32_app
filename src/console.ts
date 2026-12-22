import { DEMO_PORT, type Backend, type Ending, type Snapshot, type View } from "./backend";
import { actionButton, createNotice, h, isShown } from "./dom";
import { createLineList, type ScrollKey } from "./virtual_list";

const VIEWS: [View, string][] = [["auto", "Auto"], ["text", "Text"], ["hex", "Hex"]];
const ENDINGS: [Ending, string][] = [["crlf", "CR LF"], ["lf", "LF"], ["cr", "CR"], ["none", "None"]];

/** A row of choices of which one is on. */
function choices<T extends string>(label: string, name: string, entries: [T, string][], change: (value: T) => void) {
  const inputs = entries.map(([value]) => h("input", { type: "radio", name, value }));
  inputs.forEach((input, i) => input.addEventListener("change", () => change(entries[i][0])));
  const element = h(
    "div",
    { class: "choices", role: "radiogroup", "aria-labelledby": `${name}-label` },
    h("span", { id: `${name}-label`, class: "choices-label" }, label),
    ...entries.map(([, text], i) => h("label", {}, inputs[i], h("span", {}, text))),
  );
  const set = (value: T) => inputs.forEach((input) => (input.checked = input.value === value));
  return { element, set };
}

/** `logNotice` shows what goes wrong with the log. The F6 key also works while this tab is hidden. */
export function mountConsole(
  root: HTMLElement,
  backend: Backend,
  logNotice?: ReturnType<typeof createNotice>,
): (snapshot: Snapshot) => void {
  const notice = createNotice();
  const runLog = (logNotice ?? notice).run;

  // View. Changes are sent one after the other, and snapshots from before the last one ignored.
  let view: View = "auto";
  let changing = 0;
  let changes = Promise.resolve();
  const viewChoices = choices("View", "view", VIEWS, setView);
  viewChoices.element.title = "F4";
  viewChoices.set(view);
  function setView(next: View) {
    view = next;
    viewChoices.set(next);
    changing++;
    changes = changes
      .then(() => notice.run(() => backend.setView(next)))
      .then(() => {
        changing--;
      });
  }

  // Lines.
  const lines = h("div", { class: "lines", tabindex: "0", role: "region", "aria-label": "Received and sent lines" });
  const back = actionButton("", () => list.setPaused(false), { class: "back primary" });
  back.hidden = true;
  const pause = actionButton("Pause", () => list.setPaused(!list.paused), { "aria-pressed": "false", title: "F5" });
  const list = createLineList(lines, {
    getLines: backend.getLines,
    onState: (paused, newer) => {
      pause.setAttribute("aria-pressed", String(paused));
      if (!paused && back === document.activeElement) lines.focus();
      back.hidden = !paused;
      back.textContent = `Paused, ${newer.toLocaleString("en-US")} newer. Back to live`;
      lines.classList.toggle("paused", paused);
    },
    onError: notice.show,
  });
  const clear = () => void notice.run(() => backend.clear());

  // Log.
  let logPath: string | null = null;
  let folder: string | null = null;
  const log = actionButton("Start log", toggleLog, { title: "F6" });
  const chooseFolder = actionButton("Log folder", () =>
    void runLog(async () => {
      folder ??= await backend.defaultLogFolder();
      folder = (await backend.chooseFolder(folder)) ?? folder;
      showLog();
    }),
  );
  const logText = h("p", { class: "log-path" });
  let switchingLog = false;
  function toggleLog() {
    if (switchingLog) return;
    switchingLog = true;
    void runLog(async () => {
      if (logPath !== null) {
        await backend.stopLog();
      } else {
        folder ??= await backend.defaultLogFolder();
        await backend.startLog(folder);
      }
      // Not left to the next event, before which another press would do the same again.
      logPath = (await backend.getSnapshot()).logPath;
      showLog();
    }).then(() => {
      switchingLog = false;
    });
  }
  function showLog() {
    const logging = logPath !== null;
    log.textContent = logging ? "Stop log" : "Start log";
    chooseFolder.disabled = logging;
    logText.classList.toggle("logging", logging);
    logText.textContent = logging
      ? `Logging to ${logPath}.bin and .log`
      : folder === null
        ? "Not logging"
        : `Not logging. The next log goes to ${folder}`;
  }
  showLog();

  // Sending.
  let hex = false;
  let sending = false;
  const input = h("input", {
    type: "text",
    "aria-label": "Send to the board",
    autocomplete: "off",
    autocapitalize: "off",
    spellcheck: "false",
  });
  const ending = h("select", { title: "F7" }, ...ENDINGS.map(([value, text]) => h("option", { value }, text)));
  const endingLabel = h("label", { class: "ending" }, "Line ending", ending);
  const kind = choices("Send as", "send-as", [["text-input", "Text"], ["hex-input", "Hex"]], (value) => {
    hex = value === "hex-input";
    showKind();
  });
  kind.set("text-input");
  function showKind() {
    input.placeholder = hex ? "Bytes, like AA 55 0D" : "Text to send";
    endingLabel.hidden = hex;
  }
  showKind();
  const form = h(
    "form",
    { class: "send" },
    kind.element,
    input,
    endingLabel,
    h("button", { type: "submit", class: "primary" }, "Send"),
  );
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (sending) return;
    sending = true;
    const text = input.value;
    void notice
      .run(async () => {
        await (hex ? backend.sendHex(text) : backend.sendText(text, ending.value as Ending));
        if (input.value === text) input.value = "";
      })
      .then(() => {
        sending = false;
      });
  });
  const hint = h("p", { class: "hint" }, "The board's current firmware does not read what is sent.");

  root.append(
    h(
      "div",
      { class: "console" },
      h(
        "div",
        { class: "tools" },
        viewChoices.element,
        pause,
        actionButton("Clear", clear, { title: "Ctrl+L" }),
        h("span", { class: "space" }),
        chooseFolder,
        log,
      ),
      logText,
      h("div", { class: "screen" }, lines, back),
      notice.element,
      form,
      hint,
    ),
  );

  document.addEventListener("keydown", (event) => {
    if (!root.isConnected || event.defaultPrevented || event.altKey || event.metaKey) return;
    if (event.key === "F6" && !event.ctrlKey && !event.shiftKey && !event.repeat) toggleLog();
    if (!isShown(root)) return;
    if (event.ctrlKey) {
      if (event.key.toLowerCase() === "l" && !event.shiftKey) {
        event.preventDefault();
        if (!event.repeat) clear();
      }
      return;
    }
    if (event.shiftKey) return;
    switch (event.key) {
      case "F4":
        setView(VIEWS[(VIEWS.findIndex(([value]) => value === view) + 1) % VIEWS.length][0]);
        break;
      case "F5":
        list.setPaused(!list.paused);
        break;
      case "F7":
        if (!hex) ending.selectedIndex = (ending.selectedIndex + 1) % ENDINGS.length;
        break;
      case "Home":
      case "End":
      case "PageUp":
      case "PageDown": {
        const target = event.target as Element;
        const inText = target.matches("input[type=text]") && (event.key === "Home" || event.key === "End");
        if (inText || target === ending) return;
        event.preventDefault();
        list.scroll(event.key as ScrollKey);
      }
    }
  });

  return (snapshot) => {
    if (changing === 0 && snapshot.view !== view) {
      view = snapshot.view;
      viewChoices.set(view);
    }
    if (snapshot.logPath !== logPath) {
      logPath = snapshot.logPath;
      showLog();
    }
    hint.hidden = snapshot.port === DEMO_PORT;
    list.update(snapshot);
  };
}
