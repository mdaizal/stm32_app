import { afterEach, beforeEach, expect, test, vi } from "vitest";

import type { Backend, LinesReply } from "./backend";
import { ROW_HEIGHT, createLineList, visibleRange } from "./virtual_list";
import { deferred, fakeBackend, layout, line, page, resize, settle, snapshot } from "./testing";

const ROWS = 10;
const H = ROW_HEIGHT;

beforeEach(() => layout(ROWS * H));
afterEach(() => vi.useRealTimers());

test("visible_range_top_middle_and_end", () => {
  expect(visibleRange(0, 10 * H, H, 0, 50_000)).toEqual({ first: 0, count: 20 });
  expect(visibleRange(20_000 * H, 10 * H, H, 0, 50_000)).toEqual({ first: 19_990, count: 30 });
  expect(visibleRange(49_990 * H, 10 * H, H, 0, 50_000)).toEqual({ first: 49_980, count: 20 });
});

test("visible_range_uses_line_numbers", () => {
  expect(visibleRange(100 * H, 10 * H, H, 7000, 57_000)).toEqual({ first: 7090, count: 30 });
});

test("visible_range_of_an_empty_list_is_empty", () => {
  expect(visibleRange(0, 10 * H, H, 0, 0)).toEqual({ first: 0, count: 0 });
  expect(visibleRange(500, 10 * H, H, 42, 42)).toEqual({ first: 42, count: 0 });
});

test("visible_range_beyond_the_end_shows_the_end", () => {
  expect(visibleRange(9_000 * H, 10 * H, H, 0, 100)).toEqual({ first: 80, count: 20 });
});

function mount(change: Partial<Backend> = {}) {
  const backend = fakeBackend(change);
  const viewport = page();
  const state = { paused: false, newer: 0 };
  const errors: unknown[] = [];
  const list = createLineList(viewport, {
    getLines: backend.getLines,
    onState: (paused, newer) => Object.assign(state, { paused, newer }),
    onError: (e) => errors.push(e),
  });
  const rows = () => [...viewport.querySelectorAll<HTMLElement>(".row")];
  return { backend, viewport, list, state, errors, rows, texts: () => rows().map((r) => r.querySelector(".content")!.textContent) };
}

function scrollTo(viewport: HTMLElement, top: number) {
  viewport.scrollTop = top;
  viewport.dispatchEvent(new Event("scroll"));
}

test("follows_the_newest_line_with_few_rows", async () => {
  const { list, viewport, rows, texts } = mount();
  list.update(snapshot({ endLine: 50_000 }));
  await settle();
  expect(viewport.scrollTop).toBe((50_000 - ROWS) * H);
  expect(rows()).toHaveLength(20);
  expect(texts().at(-1)).toBe("line 49999");
  list.update(snapshot({ endLine: 50_003 }));
  await settle();
  expect(texts().at(-1)).toBe("line 50002");
  expect(rows()).toHaveLength(20);
});

test("only_missing_lines_are_asked_for", async () => {
  const { list, backend } = mount();
  list.update(snapshot({ endLine: 1000 }));
  await settle();
  list.update(snapshot({ endLine: 1002 }));
  await settle();
  expect(backend.getLines).toHaveBeenLastCalledWith(1000, 2);
});

test("preview_comes_after_the_last_line", async () => {
  const { list, texts } = mount();
  list.update(snapshot({ endLine: 2, preview: [line("unfini")] }));
  await settle();
  expect(texts()).toEqual(["line 0", "line 1", "unfini"]);
  list.update(snapshot({ endLine: 2, preview: [line("unfinished")] }));
  await settle();
  expect(texts()).toEqual(["line 0", "line 1", "unfinished"]);
});

test("one_request_at_a_time_and_the_newest_range_next", async () => {
  const first = deferred<LinesReply>();
  const { list, backend, texts } = mount();
  backend.getLines.mockImplementationOnce(() => first.promise);
  list.update(snapshot({ endLine: 100 }));
  for (let end = 200; end <= 5000; end += 100) list.update(snapshot({ endLine: end }));
  await settle();
  expect(backend.getLines).toHaveBeenCalledTimes(1);
  first.resolve({ generation: 1, first: 80, lines: Array.from({ length: 20 }, (_, i) => line(`line ${80 + i}`)) });
  await settle();
  expect(backend.getLines).toHaveBeenCalledTimes(2);
  expect(texts().at(-1)).toBe("line 4999");
});

test("scrolling_up_pauses_and_the_bottom_resumes", async () => {
  const { list, viewport, state, texts } = mount();
  list.update(snapshot({ endLine: 1000 }));
  await settle();
  scrollTo(viewport, 500 * H);
  await settle();
  expect(state).toEqual({ paused: true, newer: 490 });
  expect(texts()).toContain("line 500");
  list.update(snapshot({ endLine: 1100 }));
  expect(viewport.scrollTop).toBe(500 * H);
  expect(state.newer).toBe(590);
  scrollTo(viewport, 1090 * H);
  await settle();
  expect(state.paused).toBe(false);
});

test("a_scroll_up_is_noticed_even_if_a_snapshot_comes_before_its_event", async () => {
  const { list, viewport, state } = mount();
  list.update(snapshot({ endLine: 1000 }));
  await settle();
  viewport.scrollTop -= 3 * H;
  list.update(snapshot({ endLine: 1010 }));
  await settle();
  expect(state.paused).toBe(true);
  expect(viewport.scrollTop).toBe(987 * H);
});

test("a_scroll_up_during_a_request_is_kept", async () => {
  const { list, viewport, state, backend } = mount();
  list.update(snapshot({ endLine: 1000 }));
  await settle();
  const reply = deferred<LinesReply>();
  backend.getLines.mockImplementationOnce(() => reply.promise);
  list.update(snapshot({ endLine: 1001 }));
  viewport.scrollTop -= 3 * H;
  reply.resolve({ generation: 1, first: 1000, lines: [line("line 1000")] });
  await settle();
  expect(state.paused).toBe(true);
  expect(viewport.scrollTop).toBe(987 * H);
});

test("paused_lines_stay_in_place_while_old_ones_are_dropped", async () => {
  const { list, viewport, state, rows } = mount();
  list.update(snapshot({ endLine: 1000 }));
  await settle();
  list.setPaused(true);
  const place = () => {
    const row = rows().find((r) => r.textContent!.includes("line 995"))!;
    return parseFloat(row.style.top) - viewport.scrollTop;
  };
  const before = place();
  list.update(snapshot({ firstLine: 300, endLine: 1300 }));
  await settle();
  expect(place()).toBe(before);
  expect(state).toEqual({ paused: true, newer: 300 });
});

test("a_new_generation_drops_the_rows_and_goes_live", async () => {
  const { list, state, backend, texts } = mount();
  list.update(snapshot({ endLine: 100 }));
  await settle();
  list.setPaused(true);
  backend.getLines.mockImplementation(async (first, count) => ({
    generation: 2,
    first,
    lines: Array.from({ length: count }, (_, i) => line(`new ${first + i}`)),
  }));
  list.update(snapshot({ generation: 2, endLine: 3 }));
  await settle();
  expect(texts()).toEqual(["new 0", "new 1", "new 2"]);
  expect(state).toEqual({ paused: false, newer: 0 });
});

test("clear_empties_the_list", async () => {
  const { list, rows } = mount();
  list.update(snapshot({ endLine: 100 }));
  await settle();
  list.update(snapshot({ generation: 2 }));
  await settle();
  expect(rows()).toHaveLength(0);
});

test("a_reply_of_an_old_generation_is_discarded", async () => {
  const old = deferred<LinesReply>();
  const { list, backend, texts } = mount();
  backend.getLines.mockImplementationOnce(() => old.promise);
  list.update(snapshot({ endLine: 2 }));
  backend.getLines.mockImplementation(async (first) => ({ generation: 2, first, lines: [line("new")] }));
  list.update(snapshot({ generation: 2, endLine: 1 }));
  old.resolve({ generation: 1, first: 0, lines: [line("old 0"), line("old 1")] });
  await settle();
  expect(texts()).toEqual(["new"]);
});

test("a_reply_ahead_of_the_snapshot_is_not_asked_for_in_a_loop", async () => {
  const { list, backend, texts } = mount();
  backend.getLines.mockImplementation(async (first) => ({ generation: 2, first, lines: [line("new")] }));
  list.update(snapshot({ endLine: 1 }));
  await settle();
  expect(backend.getLines).toHaveBeenCalledTimes(1);
  expect(texts()).toEqual([]);
  list.update(snapshot({ generation: 2, endLine: 1 }));
  await settle();
  expect(texts()).toEqual(["new"]);
});

test("an_error_is_reported_and_the_next_snapshot_tries_again", async () => {
  const { list, backend, errors, texts } = mount();
  backend.getLines.mockRejectedValueOnce("no lines");
  list.update(snapshot({ endLine: 1 }));
  await settle();
  expect(errors).toEqual(["no lines"]);
  list.update(snapshot({ endLine: 2 }));
  await settle();
  expect(texts()).toEqual(["line 0", "line 1"]);
});

test("after_an_error_an_idle_board_is_asked_again_but_not_in_a_loop", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { list, backend, texts } = mount();
  backend.getLines.mockRejectedValueOnce("no lines").mockRejectedValueOnce("no lines");
  list.update(snapshot({ endLine: 1 }));
  await vi.advanceTimersByTimeAsync(100);
  expect(backend.getLines).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1000);
  expect(backend.getLines).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(1000);
  expect(backend.getLines).toHaveBeenCalledTimes(3);
  expect(texts()).toEqual(["line 0"]);
  await vi.advanceTimersByTimeAsync(5000);
  expect(backend.getLines).toHaveBeenCalledTimes(3);
});

test("keys_scroll_by_page_and_to_both_ends", async () => {
  const { list, viewport, state } = mount();
  list.update(snapshot({ endLine: 100 }));
  await settle();
  list.scroll("PageUp");
  expect(viewport.scrollTop).toBe(81 * H);
  expect(state.paused).toBe(true);
  list.scroll("Home");
  expect(viewport.scrollTop).toBe(0);
  list.scroll("PageDown");
  expect(viewport.scrollTop).toBe(9 * H);
  list.scroll("End");
  await settle();
  expect(state.paused).toBe(false);
  expect(viewport.scrollTop).toBe(90 * H);
});

test("asks_for_nothing_while_hidden_and_returns_to_its_place", async () => {
  const { list, viewport, backend, state } = mount();
  list.update(snapshot({ endLine: 1000 }));
  await settle();
  scrollTo(viewport, 500 * H);
  await settle();
  resize(0);
  viewport.scrollTop = 0; // what a browser does to a hidden element
  viewport.dispatchEvent(new Event("scroll"));
  backend.getLines.mockClear();
  list.update(snapshot({ firstLine: 100, endLine: 2000 }));
  await settle();
  expect(backend.getLines).not.toHaveBeenCalled();
  resize(ROWS * H);
  await settle();
  expect(viewport.scrollTop).toBe(400 * H);
  expect(state.paused).toBe(true);
});

test("a_row_shows_time_kind_and_content", async () => {
  const getLines = vi.fn(async () => ({ generation: 1, first: 0, lines: [line("hi", "sent")] }));
  const { list, rows } = mount({ getLines });
  list.update(snapshot({ endLine: 1 }));
  await settle();
  expect(rows()[0].dataset.kind).toBe("sent");
  expect(rows()[0].textContent).toBe("12:04:31.102  sent  hi");
});
