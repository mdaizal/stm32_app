import { beforeEach, expect, test, vi } from "vitest";

import type { Backend } from "./backend";
import { mountConsole } from "./console";
import { ROW_HEIGHT } from "./virtual_list";
import { button, deferred, fakeBackend, layout, line, page, press, settle, snapshot, visible } from "./testing";

beforeEach(() => {
  layout(10 * ROW_HEIGHT);
  localStorage.clear();
});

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

test("nothing_is_claimed_about_the_firmware", () => {
  const { root, show } = mount();
  show(snapshot());
  expect(root.textContent).not.toContain("firmware");
});

const echoBox = (root: Element) => root.querySelector<HTMLInputElement>("input[type=checkbox]")!;

test("local_echo_is_on_until_switched_off", async () => {
  const { root, show, backend } = mount();
  show(snapshot());
  await settle();
  expect(echoBox(root).labels![0].textContent).toContain("Local echo");
  expect(echoBox(root).checked).toBe(true);
  expect(backend.setEcho).not.toHaveBeenCalled();
  echoBox(root).click();
  // A snapshot from before the change must not undo it on screen.
  show(snapshot({ echo: true }));
  expect(echoBox(root).checked).toBe(false);
  await settle();
  expect(backend.setEcho.mock.calls).toEqual([[false]]);
});

test("local_echo_is_remembered_for_the_next_start", async () => {
  echoBox(mount().root).click();
  await settle();
  const second = mount();
  second.show(snapshot({ echo: true }));
  await settle();
  expect(second.backend.setEcho.mock.calls).toEqual([[false]]);
  second.show(snapshot({ echo: false }));
  expect(echoBox(second.root).checked).toBe(false);
  echoBox(second.root).click();
  await settle();
  const third = mount();
  await settle();
  expect(echoBox(third.root).checked).toBe(true);
  expect(third.backend.setEcho).not.toHaveBeenCalled();
});

test("local_echo_that_cannot_be_changed_goes_back", async () => {
  const { root, show, alert } = mount({ setEcho: async () => Promise.reject("no backend") });
  show(snapshot());
  echoBox(root).click();
  await settle();
  expect(alert().textContent).toContain("no backend");
  show(snapshot({ echo: true }));
  expect(echoBox(root).checked).toBe(true);
});

test("ctrl_l_clears", async () => {
  const { backend } = mount();
  press(document, "l", { ctrlKey: true });
  await settle();
  expect(backend.clear).toHaveBeenCalledOnce();
});

test("f6_twice_starts_one_log_and_later_stops_it", async () => {
  const { show, backend } = mount();
  show(snapshot());
  // As the backend is once the log runs. No event has said so yet.
  backend.getSnapshot.mockResolvedValue(snapshot({ logPath: "/logs/a" }));
  press(document, "F6");
  press(document, "F6");
  await settle();
  expect(backend.startLog).toHaveBeenCalledTimes(1);
  expect(backend.stopLog).not.toHaveBeenCalled();
  press(document, "F6");
  await settle();
  expect(backend.startLog).toHaveBeenCalledTimes(1);
  expect(backend.stopLog).toHaveBeenCalledTimes(1);
});

test("a_log_that_fails_to_start_is_shown_and_can_be_tried_again", async () => {
  const { alert, backend } = mount({ startLog: async () => Promise.reject("Cannot write a log in /x") });
  press(document, "F6");
  await settle();
  expect(visible(alert())).toBe(true);
  expect(alert().textContent).toContain("Cannot write a log in /x");
  press(document, "F6");
  await settle();
  expect(backend.startLog).toHaveBeenCalledTimes(2);
});

test("f7_does_nothing_in_hex_mode", () => {
  const { root, choose } = mount();
  choose("hex-input");
  press(document, "F7");
  expect(root.querySelector("select")!.value).toBe("crlf");
});

test("focus_goes_to_the_lines_when_back_to_live_disappears", async () => {
  const { root, show } = mount();
  show(snapshot({ endLine: 100 }));
  await settle();
  press(document, "F5");
  const back = button(root, /newer/);
  back.focus();
  back.click();
  expect(visible(back)).toBe(false);
  expect(document.activeElement).toBe(root.querySelector(".lines"));
});

test("home_and_end_are_left_to_any_text_input", async () => {
  const { show, root } = mount();
  show(snapshot({ endLine: 100 }));
  await settle();
  const other = document.createElement("input");
  other.type = "text";
  document.body.append(other);
  expect(press(other, "Home").defaultPrevented).toBe(false);
  expect(press(other, "End").defaultPrevented).toBe(false);
  expect(root.querySelector<HTMLElement>(".lines")!.scrollTop).toBe(90 * ROW_HEIGHT);
});

test("the_view_names_its_key", () => {
  const { root } = mount();
  expect(root.querySelector<HTMLElement>("[role=radiogroup]")!.title).toBe("F4");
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
