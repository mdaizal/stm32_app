import { beforeEach, expect, test } from "vitest";

import { startApp } from "./app";
import { fakeBackend, layout, page, press, settle, visible } from "./testing";

beforeEach(() => layout(220));

async function start(production = true) {
  const root = page();
  const backend = fakeBackend();
  startApp(root, backend, production);
  await settle();
  return { root, backend };
}

test("the_console_is_all_there_is", async () => {
  const { root } = await start();
  expect(root.querySelector("[role=tab]")).toBeNull();
  expect(visible(root.querySelector(".lines"))).toBe(true);
  expect(visible(root.querySelector(".send input[type=text]"))).toBe(true);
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
