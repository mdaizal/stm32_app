import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { mountBoard } from "./board";
import { button, fakeBackend, page, settle, snapshot, visible } from "./testing";

beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] }));
afterEach(() => vi.useRealTimers());

const usb = (root: HTMLElement) => root.querySelector(".user-button")!;
const items = (root: HTMLElement) => [...root.querySelectorAll("li")].map((li) => li.textContent);

test("press_updates_count_and_time", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ pressTimes: [] }));
  expect(root.querySelector(".count")!.textContent).toBe("0");
  expect(usb(root).classList.contains("flash")).toBe(false);
  show(snapshot({ presses: 1, pressTimes: ["12:04:31.102"] }));
  expect(root.querySelector(".count")!.textContent).toBe("1");
  expect(root.querySelector(".last")!.textContent).toContain("12:04:31.102");
  expect(usb(root).classList.contains("flash")).toBe(true);
  vi.advanceTimersByTime(2000);
  expect(usb(root).classList.contains("flash")).toBe(false);
});

test("a_reset_and_a_press_in_one_snapshot_flash", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ presses: 1, pressTimes: ["a"] }));
  show(snapshot({ presses: 1, pressTimes: ["b"] }));
  expect(usb(root).classList.contains("flash")).toBe(true);
});

test("a_reset_alone_and_unchanged_presses_do_not_flash", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  show(snapshot({ presses: 0, pressTimes: [] }));
  expect(usb(root).classList.contains("flash")).toBe(false);
});

test("press_times_that_come_after_the_first_snapshot_do_not_flash", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ presses: 1, pressTimes: null }));
  show(snapshot({ presses: 1, pressTimes: ["a"] }));
  expect(usb(root).classList.contains("flash")).toBe(false);
});

test("a_quick_second_press_restarts_the_flash", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ pressTimes: [] }));
  show(snapshot({ presses: 1, pressTimes: ["a"] }));
  vi.advanceTimersByTime(100);
  const watch = new MutationObserver(() => {});
  watch.observe(usb(root), { attributes: true });
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  // Off and on again.
  expect(watch.takeRecords()).toHaveLength(2);
  expect(usb(root).classList.contains("flash")).toBe(true);
});

test("while_waiting_for_the_port_it_says_so", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  const empty = () => root.querySelector(".empty")!.textContent!;
  show(snapshot({ port: "COM5", connected: false, pressTimes: [] }));
  expect(empty()).toContain("Waiting for COM5");
  expect(empty()).not.toContain("Press the blue USER button");
  show(snapshot({ port: "COM5" }));
  expect(empty()).toContain("Press the blue USER button");
});

test("presses_from_before_the_page_opened_do_not_flash", () => {
  const root = page();
  mountBoard(root, fakeBackend())(snapshot({ presses: 5, pressTimes: ["e", "d", "c", "b", "a"] }));
  expect(usb(root).classList.contains("flash")).toBe(false);
  expect(items(root)).toEqual(["5e", "4d", "3c", "2b", "1a"]);
});

test("new_presses_are_added_without_rebuilding_the_history", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  const old = root.querySelectorAll("li")[0];
  show(snapshot({ presses: 4, pressTimes: ["d", "c", "b", "a"] }));
  expect(items(root)).toEqual(["4d", "3c", "2b", "1a"]);
  expect(root.querySelectorAll("li")[2]).toBe(old);
});

test("the_same_presses_sent_again_leave_the_history_alone", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  // As after starting or stopping a log, which asks for a full snapshot.
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  const rows = [...root.querySelectorAll("li")];
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  const after = root.querySelectorAll("li");
  expect(after).toHaveLength(2);
  rows.forEach((row, i) => expect(after[i]).toBe(row));
});

test("history_keeps_the_latest_1000", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  const times = (newest: number) => Array.from({ length: 1000 }, (_, i) => `t${newest - i}`);
  show(snapshot({ presses: 1000, pressTimes: times(1000) }));
  show(snapshot({ presses: 1003, pressTimes: times(1003) }));
  const shown = items(root);
  expect(shown).toHaveLength(1000);
  expect([shown[0], shown[999]]).toEqual(["1003t1003", "4t4"]);
});

test("times_that_do_not_continue_the_history_replace_it", () => {
  const root = page();
  const show = mountBoard(root, fakeBackend());
  show(snapshot({ presses: 2, pressTimes: ["b", "a"] }));
  show(snapshot({ presses: 0, pressTimes: [] }));
  expect(items(root)).toEqual([]);
  show(snapshot({ presses: 3, pressTimes: ["z", "y", "x"] }));
  expect(items(root)).toEqual(["3z", "2y", "1x"]);
});

test("demo_button_only_for_demo", () => {
  const root = page();
  const backend = fakeBackend();
  const show = mountBoard(root, backend);
  const demo = button(root, "Press the button");
  expect(visible(demo)).toBe(false);
  show(snapshot({ port: "COM5" }));
  expect(visible(demo)).toBe(false);
  show(snapshot({ port: "DEMO" }));
  expect(visible(demo)).toBe(true);
  demo.click();
  expect(backend.demoPress).toHaveBeenCalledOnce();
});

test("reset_failure_is_shown", async () => {
  vi.useRealTimers();
  const root = page();
  const resetPresses = vi.fn(async () => Promise.reject("cannot reset"));
  const show = mountBoard(root, fakeBackend({ resetPresses }));
  show(snapshot({ presses: 1, pressTimes: ["a"] }));
  button(root, "Reset").click();
  await settle();
  const alert = root.querySelector("[role=alert]")!;
  expect(visible(alert)).toBe(true);
  expect(alert.textContent).toContain("cannot reset");
});
