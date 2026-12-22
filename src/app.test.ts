import { beforeEach, expect, test } from "vitest";

import { startApp } from "./app";
import { fakeBackend, layout, page, press, settle, snapshot, visible } from "./testing";

beforeEach(() => layout(220));

async function start(production = true) {
  const root = page();
  const backend = fakeBackend();
  startApp(root, backend, production);
  await settle();
  const tabs = [...root.querySelectorAll<HTMLElement>("[role=tab]")];
  const panels = [...root.querySelectorAll<HTMLElement>("[role=tabpanel]")];
  return { root, backend, tabs, panels };
}

test("tabs_follow_the_aria_pattern", async () => {
  const { tabs, panels } = await start();
  expect(tabs.map((t) => t.getAttribute("aria-selected"))).toEqual(["true", "false"]);
  expect(tabs.map((t) => t.tabIndex)).toEqual([0, -1]);
  expect(panels.map(visible)).toEqual([true, false]);
  tabs[0].focus();
  press(tabs[0], "ArrowRight");
  expect(document.activeElement).toBe(tabs[1]);
  expect(tabs.map((t) => t.getAttribute("aria-selected"))).toEqual(["false", "true"]);
  expect(panels.map(visible)).toEqual([false, true]);
  expect(tabs[1].getAttribute("aria-controls")).toBe(panels[1].id);
  expect(panels[1].getAttribute("aria-labelledby")).toBe(tabs[1].id);
});

test("webview_keys_are_taken_over", async () => {
  await start();
  for (const key of ["F2", "F3", "F4", "F5", "F6", "F7"]) {
    expect(press(document.body, key).defaultPrevented, key).toBe(true);
  }
  expect(press(document.body, "F5", { ctrlKey: true }).defaultPrevented).toBe(true);
  expect(press(document.body, "r", { ctrlKey: true }).defaultPrevented).toBe(true);
  expect(press(document.body, "R", { ctrlKey: true, shiftKey: true }).defaultPrevented).toBe(true);
  expect(press(document.body, "a", { ctrlKey: true }).defaultPrevented).toBe(false);
});

test("the_page_menu_with_reload_is_off_in_release_only", async () => {
  const menu = (target: Element) => {
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    target.dispatchEvent(event);
    return event.defaultPrevented;
  };
  const release = await start(true);
  expect(menu(release.root)).toBe(true);
  expect(menu(release.root.querySelector(".send input[type=text]")!)).toBe(false);
  const dev = await start(false);
  expect(menu(dev.root)).toBe(false);
  expect(press(document.body, "r", { ctrlKey: true }).defaultPrevented).toBe(false);
});

test("a_start_that_fails_is_shown", async () => {
  const root = page();
  const backend = fakeBackend({ getSnapshot: async () => Promise.reject("no backend") });
  startApp(root, backend, true);
  await settle();
  const alert = [...root.querySelectorAll("[role=alert]")].find((a) => a.textContent!.includes("no backend"));
  expect(visible(alert ?? null)).toBe(true);
});

test("a_log_that_fails_from_the_board_tab_is_shown", async () => {
  const root = page();
  const backend = fakeBackend({ defaultLogFolder: async () => Promise.reject("no Documents folder") });
  startApp(root, backend, true);
  await settle();
  press(document.body, "F6");
  await settle();
  const alert = [...root.querySelectorAll("[role=alert]")].find((a) => a.textContent!.includes("no Documents"));
  expect(visible(alert ?? null)).toBe(true);
});

test("the_console_tab_says_when_it_is_logging", async () => {
  const root = page();
  const backend = fakeBackend({ getSnapshot: async () => snapshot({ logPath: "/logs/a" }) });
  startApp(root, backend, true);
  await settle();
  expect(root.querySelectorAll("[role=tab]")[1].textContent).toContain("logging");
});
