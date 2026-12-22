import { beforeEach, expect, test, vi } from "vitest";

import type { Backend } from "./backend";
import { mountConsole } from "./console";
import { ROW_HEIGHT } from "./virtual_list";
import { button, deferred, fakeBackend, layout, line, page, press, settle, snapshot, visible } from "./testing";

beforeEach(() => layout(10 * ROW_HEIGHT));

function mount(change: Partial<Backend> = {}) {
  const root = page();
  const backend = fakeBackend(change);
  const show = mountConsole(root, backend);
  return {
    root,
    backend,
    show,
    input: root.querySelector<HTMLInputElement>(".send input[type=text]")!,
    submit: () => root.querySelector("form")!.requestSubmit(),
    choose: (value: string) => root.querySelector<HTMLInputElement>(`input[type=radio][value=${value}]`)!.click(),
    alert: () => root.querySelector("[role=alert]")!,
  };
}

test("board_text_is_never_html", async () => {
  const evil = "<img src=x onerror=alert(1)>";
  const { root, show } = mount({ getLines: async (first) => ({ generation: 1, first, lines: [line(evil)] }) });
  show(snapshot({ endLine: 1, preview: [line(evil)] }));
  await settle();
  expect(root.querySelector("img")).toBeNull();
  expect([...root.querySelectorAll(".content")].map((c) => c.textContent)).toEqual([evil, evil]);
});

test("pause_keeps_position", async () => {
  const { root, show } = mount();
  show(snapshot({ endLine: 100 }));
  await settle();
  const viewport = root.querySelector<HTMLElement>(".lines")!;
  const before = viewport.scrollTop;
  press(document, "F5");
  show(snapshot({ endLine: 142 }));
  await settle();
  expect(viewport.scrollTop).toBe(before);
  const newer = button(root, /42 newer/);
  expect(visible(newer)).toBe(true);
  newer.click();
  await settle();
  expect(viewport.scrollTop).toBe((142 - 10) * ROW_HEIGHT);
  expect(visible(newer)).toBe(false);
});

test("bad_hex_stays_for_correction", async () => {
  const message = "Not valid hex. Write bytes like: AA 55 0D";
  const { input, submit, choose, alert, backend } = mount({ sendHex: vi.fn(async () => Promise.reject(message)) });
  choose("hex-input");
  input.value = "AA 5";
  submit();
  await settle();
  expect(backend.sendHex).toHaveBeenCalledWith("AA 5");
  expect(input.value).toBe("AA 5");
  expect(visible(alert())).toBe(true);
  expect(alert().textContent).toContain(message);
});

test("sent_text_is_cleared_and_f7_chooses_the_ending", async () => {
  const { input, submit, backend } = mount();
  input.value = "one";
  submit();
  await settle();
  expect(backend.sendText).toHaveBeenLastCalledWith("one", "crlf");
  expect(input.value).toBe("");
  press(document, "F7");
  input.value = "two";
  submit();
  await settle();
  expect(backend.sendText).toHaveBeenLastCalledWith("two", "lf");
});

test("what_is_typed_while_sending_is_kept", async () => {
  const sent = deferred<void>();
  const { input, submit, backend } = mount({ sendText: vi.fn(() => sent.promise) });
  input.value = "one";
  submit();
  submit();
  input.value = "two";
  sent.resolve();
  await settle();
  expect(backend.sendText).toHaveBeenCalledTimes(1);
  expect(input.value).toBe("two");
});

test("f4_goes_through_the_views", async () => {
  const { show, backend } = mount();
  show(snapshot({ view: "auto" }));
  press(document, "F4");
  press(document, "F4");
  await settle();
  expect(backend.setView.mock.calls).toEqual([["text"], ["hex"]]);
});

test("ctrl_l_clears", async () => {
  const { backend } = mount();
  press(document, "l", { ctrlKey: true });
  await settle();
  expect(backend.clear).toHaveBeenCalledOnce();
});

test("keys_do_nothing_while_the_tab_is_hidden", async () => {
  const { root, backend } = mount();
  root.hidden = true;
  press(document, "l", { ctrlKey: true });
  press(document, "F4");
  press(document, "F6");
  await settle();
  expect(backend.clear).not.toHaveBeenCalled();
  expect(backend.setView).not.toHaveBeenCalled();
  expect(backend.startLog).not.toHaveBeenCalled();
});

test("logging_starts_in_the_default_folder_and_shows_the_path", async () => {
  const { root, show, backend } = mount();
  show(snapshot());
  press(document, "F6");
  await settle();
  expect(backend.startLog).toHaveBeenCalledWith("/home/me/Documents/stm32_app");
  show(snapshot({ logPath: "/logs/a" }));
  expect(root.querySelector(".log-path")!.textContent).toContain("/logs/a.bin");
  button(root, "Stop log").click();
  await settle();
  expect(backend.stopLog).toHaveBeenCalledOnce();
});

test("a_chosen_folder_is_used", async () => {
  const { root, show, backend } = mount({ chooseFolder: vi.fn(async () => "/elsewhere") });
  show(snapshot());
  button(root, "Log folder").click();
  await settle();
  expect(backend.chooseFolder).toHaveBeenCalledWith("/home/me/Documents/stm32_app");
  button(root, "Start log").click();
  await settle();
  expect(backend.startLog).toHaveBeenCalledWith("/elsewhere");
});

test("home_and_end_move_the_caret_in_the_input_but_scroll_elsewhere", async () => {
  const { root, show, input } = mount();
  show(snapshot({ endLine: 100 }));
  await settle();
  const viewport = root.querySelector<HTMLElement>(".lines")!;
  expect(press(input, "Home").defaultPrevented).toBe(false);
  expect(viewport.scrollTop).toBe(90 * ROW_HEIGHT);
  press(input, "PageUp");
  expect(viewport.scrollTop).toBe(81 * ROW_HEIGHT);
  press(viewport, "Home");
  expect(viewport.scrollTop).toBe(0);
});
