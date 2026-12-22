// Shows the backend's lines, of which only the visible ones are on the page.
import type { Line, LinesReply, Snapshot } from "./backend";
import { h } from "./dom";

export const ROW_HEIGHT = 20;
/** Rows kept ready above and below the visible ones. */
const EXTRA = 10;
/** Lines kept near the visible ones, so that small scrolls need no request. */
const CACHED = 200;
/** Scroll positions are fractional on some displays. */
const NEARLY = 2;
const RETRY_MS = 1000;

export interface Range {
  first: number;
  count: number;
}

/** The rows to have on the page, out of those numbered from `first` up to but not including `end`. */
export function visibleRange(scrollTop: number, height: number, rowHeight: number, first: number, end: number): Range {
  const top = Math.max(0, Math.min(scrollTop, (end - first) * rowHeight - height));
  const from = Math.max(first, first + Math.floor(top / rowHeight) - EXTRA);
  const to = Math.min(end, first + Math.ceil((top + height) / rowHeight) + EXTRA);
  return { first: from, count: to - from };
}

export type ScrollKey = "PageUp" | "PageDown" | "Home" | "End";

export interface LineListOptions {
  getLines(first: number, count: number): Promise<LinesReply>;
  /** `newer`: finished lines below the visible ones. */
  onState(paused: boolean, newer: number): void;
  onError(error: unknown): void;
}

export function createLineList(viewport: HTMLElement, options: LineListOptions) {
  const canvas = h("div", { class: "canvas" });
  viewport.append(canvas);
  viewport.style.setProperty("--row", `${ROW_HEIGHT}px`);

  /** What exists, and what is on the page. They differ while lines are on their way. */
  let latest: Snapshot | null = null;
  let shown: Snapshot | null = null;
  const cache = new Map<number, Line>();
  const rows = new Map<number, HTMLElement>();
  let previewRows: HTMLElement[] = [];
  let paused = false;
  /** The scroll position. Kept here because a hidden element loses its own. */
  let top = 0;
  let wasHidden = false;
  let widest = 0;
  let asking = false;
  /** Not asked for again until something changes or some time has passed. */
  let gaveUpOn: Snapshot | null = null;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let told = "";

  const end = (s: Snapshot) => s.endLine + s.preview.length;
  const maxTop = (s: Snapshot) => Math.max(0, (end(s) - s.firstLine) * ROW_HEIGHT - viewport.clientHeight);

  /** Takes over a scroll by the user, whose event may still be on its way. */
  function readScroll() {
    if (viewport.clientHeight === 0) {
      wasHidden = true;
      return;
    }
    if (!shown) return;
    if (wasHidden) {
      wasHidden = false;
      viewport.scrollTop = top;
      return;
    }
    const now = viewport.scrollTop;
    if (Math.abs(now - top) < 1) return;
    const up = now < top;
    const atBottom = now >= maxTop(shown) - NEARLY;
    top = now;
    gaveUpOn = null;
    if (up && !atBottom) paused = true;
    else if (!up && atBottom) paused = false;
  }

  function wanted(s: Snapshot): Range {
    return visibleRange(paused ? top : maxTop(s), viewport.clientHeight, ROW_HEIGHT, s.firstLine, end(s));
  }

  function missing(s: Snapshot): Range | null {
    const range = wanted(s);
    let first = range.first;
    let last = Math.min(range.first + range.count, s.endLine) - 1;
    while (first <= last && cache.has(first)) first++;
    while (first <= last && cache.has(last)) last--;
    return first <= last ? { first, count: last - first + 1 } : null;
  }

  /** Brings the page up to date as far as the lines are there, and asks for the rest. */
  function step() {
    if (!latest) return;
    if (paused) show(latest);
    if (viewport.clientHeight === 0) return;
    const range = missing(latest);
    if (!range) {
      if (!paused) show(latest);
    } else if (!asking && latest !== gaveUpOn) {
      void ask(latest, range);
    }
  }

  async function ask(s: Snapshot, range: Range) {
    asking = true;
    try {
      const reply = await options.getLines(range.first, range.count);
      const complete = reply.generation === s.generation && reply.lines.length === range.count;
      if (!complete) giveUpOn(s);
      if (reply.generation === s.generation && latest?.generation === s.generation) {
        reply.lines.forEach((line, i) => cache.set(reply.first + i, line));
        readScroll();
        // Shown even if there is more by now. Waiting for the very latest could take forever.
        if (!paused && (!shown || s.endLine >= shown.endLine)) show(s);
      }
    } catch (error) {
      giveUpOn(s);
      options.onError(error);
    }
    asking = false;
    step();
  }

  function giveUpOn(s: Snapshot) {
    gaveUpOn = s;
    clearTimeout(retry);
    // An idle board sends no snapshot that would lead to another attempt.
    retry = setTimeout(() => {
      gaveUpOn = null;
      refresh();
    }, RETRY_MS);
  }

  function show(s: Snapshot) {
    // Lines that were dropped above must not move the others.
    if (paused && shown) top = Math.max(0, top - (s.firstLine - shown.firstLine) * ROW_HEIGHT);
    shown = s;
    if (viewport.clientHeight > 0) draw(s);
    tell(s);
  }

  function draw(s: Snapshot) {
    canvas.style.height = `${(end(s) - s.firstLine) * ROW_HEIGHT}px`;
    if (!paused) top = maxTop(s);
    if (Math.abs(viewport.scrollTop - top) >= 1) viewport.scrollTop = top;
    top = viewport.scrollTop;

    const range = wanted(s);
    const last = range.first + range.count;
    for (const [n, row] of rows) {
      if (n < range.first || n >= Math.min(last, s.endLine)) {
        row.remove();
        rows.delete(n);
      }
    }
    for (const row of previewRows) row.remove();
    previewRows = [];

    // In order, so that a selection over several rows is copied in order.
    let next = canvas.firstChild;
    for (let n = range.first; n < last; n++) {
      let row = rows.get(n);
      if (!row) {
        const line = n < s.endLine ? cache.get(n) : s.preview[n - s.endLine];
        if (!line) continue;
        row = lineRow(line);
        if (n < s.endLine) rows.set(n, row);
        else previewRows.push(row);
      }
      row.style.top = `${(n - s.firstLine) * ROW_HEIGHT}px`;
      if (row === next) next = next.nextSibling;
      else canvas.insertBefore(row, next);
    }
    for (const n of cache.keys()) {
      if (n < range.first - CACHED || n > last + CACHED) cache.delete(n);
    }

    // Never narrower again, or the sideways scroll bar would come and go with every long line.
    if (viewport.scrollWidth > viewport.clientWidth && viewport.scrollWidth > widest) {
      widest = viewport.scrollWidth;
      canvas.style.minWidth = `${widest}px`;
    }
  }

  function tell(s: Snapshot) {
    const bottom = s.firstLine + Math.floor((top + viewport.clientHeight) / ROW_HEIGHT);
    const newer = paused ? Math.max(0, s.endLine - bottom) : 0;
    const state = `${paused} ${newer}`;
    if (state === told) return;
    told = state;
    options.onState(paused, newer);
  }

  function startOver() {
    cache.clear();
    rows.clear();
    previewRows = [];
    canvas.replaceChildren();
    canvas.style.minWidth = "";
    widest = 0;
    shown = null;
    paused = false;
    top = 0;
  }

  const refresh = () => {
    readScroll();
    step();
  };
  viewport.addEventListener("scroll", refresh);
  new ResizeObserver(refresh).observe(viewport);

  function setPaused(on: boolean) {
    readScroll();
    paused = on && shown !== null;
    step();
  }

  return {
    update(s: Snapshot) {
      readScroll();
      if (latest?.generation !== s.generation) startOver();
      latest = s;
      step();
    },
    get paused() {
      return paused;
    },
    setPaused,
    scroll(key: ScrollKey) {
      if (!shown || viewport.clientHeight === 0) return;
      const page = Math.max(ROW_HEIGHT, viewport.clientHeight - ROW_HEIGHT);
      const target = { PageUp: top - page, PageDown: top + page, Home: 0, End: Infinity }[key];
      if (key !== "PageUp" && key !== "Home" && target >= maxTop(shown)) {
        setPaused(false);
        return;
      }
      viewport.scrollTop = Math.max(0, target);
      refresh();
    },
  };
}

/** One line of text: spaces, not gaps, so that a copied row reads the same. */
function lineRow(line: Line): HTMLElement {
  return h(
    "div",
    { class: "row", "data-kind": line.kind },
    h("span", { class: "time" }, line.time),
    "  ",
    h("span", { class: "kind" }, line.kind.padEnd(4)),
    "  ",
    h("span", { class: "content" }, line.content),
  );
}
