import { DEMO_PORT, type Backend, type Snapshot } from "./backend";
import { actionButton, createNotice, h } from "./dom";

const HISTORY = 1000;
/** Presses closer together than this keep the button lit, so that it never flickers. */
const LIT_MS = 400;

export function mountBoard(root: HTMLElement, backend: Backend): (snapshot: Snapshot) => void {
  const notice = createNotice();
  const userButton = h(
    "div",
    { class: "user-button", "aria-hidden": "true" },
    h("div", { class: "switch" }, h("div", { class: "cap" })),
    h("span", { class: "silkscreen" }, "USER"),
  );
  const count = h("span", { class: "count" }, "0");
  const unit = h("span", { class: "unit" }, "presses");
  const last = h("p", { class: "last" });
  const tally = h(
    "div",
    { class: "tally", "aria-live": "polite", "aria-atomic": "true" },
    h("p", {}, count, " ", unit),
    last,
  );
  const demo = actionButton("Press the button", () => void notice.run(() => backend.demoPress()), { class: "primary" });
  demo.hidden = true;
  const reset = actionButton("Reset", () => void notice.run(() => backend.resetPresses()));

  const list = h("ol", { class: "presses", tabindex: "0", "aria-label": "Presses, newest first" });
  const advice = h("p");
  const empty = h("div", { class: "empty" }, h("p", { class: "empty-title" }, "No presses yet"), advice);
  root.append(
    h(
      "div",
      { class: "board" },
      h("section", { class: "bench", "aria-label": "USER button" }, userButton, tally, h("div", { class: "actions" }, demo, reset)),
      h("section", { class: "history", "aria-label": "History" }, notice.element, empty, list),
    ),
  );

  /** Null until the first snapshot, whose presses are not news. */
  let known: number | null = null;
  let lit: ReturnType<typeof setTimeout> | undefined;
  /** What the list shows. */
  let times: string[] = [];
  let newest = 0;

  function flash() {
    userButton.classList.add("flash");
    clearTimeout(lit);
    lit = setTimeout(() => userButton.classList.remove("flash"), LIT_MS);
  }

  const item = (number: number, time: string) =>
    h("li", {}, h("span", { class: "number" }, String(number)), h("span", { class: "time" }, time));

  function showTimes(next: string[], presses: number) {
    const added = presses - newest;
    const continues =
      added > 0 &&
      times.length > 0 &&
      next[added] === times[0] &&
      next.length === Math.min(HISTORY, times.length + added);
    const fresh = (continues ? next.slice(0, added) : next).map((time, i) => item(presses - i, time));
    if (continues) {
      list.prepend(...fresh);
      while (list.children.length > next.length) list.lastElementChild!.remove();
    } else {
      list.replaceChildren(...fresh);
    }
    times = next;
    newest = presses;
    last.textContent = next.length > 0 ? `Last at ${next[0]}` : "";
  }

  return (snapshot) => {
    const { presses, port } = snapshot;
    if (known !== null && presses > known) flash();
    if (presses !== known) {
      count.textContent = String(presses);
      unit.textContent = presses === 1 ? "press" : "presses";
    }
    known = presses;
    if (snapshot.pressTimes) showTimes(snapshot.pressTimes, presses);

    demo.hidden = port !== DEMO_PORT;
    list.hidden = times.length === 0;
    empty.hidden = times.length > 0;
    advice.textContent =
      port === DEMO_PORT
        ? "This is the pretend board. Choose “Press the button” to press its USER button."
        : port === null
          ? "Choose the board's port above, then press its blue USER button. No board at hand? Choose DEMO, the pretend board."
          : "Press the blue USER button on the board. No board at hand? Choose DEMO, the pretend board, as the port.";
  };
}
