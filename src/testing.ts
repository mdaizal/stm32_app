// Helpers for the tests: a backend to steer, and the parts of a browser that jsdom lacks.
import { vi, type Mock } from "vitest";

import type { Backend, Line, LinesReply, Snapshot } from "./backend";

export function snapshot(change: Partial<Snapshot> = {}): Snapshot {
  return {
    port: "COM5",
    baud: 115200,
    format: "8N1",
    connected: true,
    received: 0,
    view: "auto",
    logPath: null,
    generation: 1,
    firstLine: 0,
    endLine: 0,
    preview: [],
    presses: 0,
    pressTimes: null,
    probeStatus: null,
    probeOutcome: null,
    notice: null,
    ...change,
  };
}

export function line(content: string, kind: Line["kind"] = "text"): Line {
  return { time: "12:04:31.102", kind, content };
}

type FakeBackend = { [K in keyof Backend]: Mock<Backend[K]> };

/** Answers every call. Lines are "line 0", "line 1" and so on, of generation 1. */
export function fakeBackend(change: Partial<Backend> = {}): FakeBackend {
  const getLines = async (first: number, count: number): Promise<LinesReply> => ({
    generation: 1,
    first,
    lines: Array.from({ length: count }, (_, i) => line(`line ${first + i}`)),
  });
  const nothing = async () => {};
  const all: Backend = {
    listPorts: async () => [
      { name: "COM5", description: "ST-Link", id: "1", isStLink: true },
      { name: "DEMO", description: "simulated board", id: null, isStLink: false },
    ],
    connect: nothing,
    setBaud: nothing,
    setFormat: nothing,
    startProbe: nothing,
    clearProbeOutcome: nothing,
    sendText: nothing,
    sendHex: nothing,
    setView: nothing,
    clear: nothing,
    startLog: nothing,
    stopLog: nothing,
    defaultLogFolder: async () => "/home/me/Documents/stm32_app",
    getLines,
    getSnapshot: async () => snapshot(),
    resetPresses: nothing,
    demoPress: nothing,
    onSnapshot: nothing,
    chooseFolder: async () => null,
    ...change,
  };
  const mocks = Object.entries(all).map(([name, f]) => [name, vi.isMockFunction(f) ? f : vi.fn(f)]);
  return Object.fromEntries(mocks) as FakeBackend;
}

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => ([resolve, reject] = [yes, no]));
  return { promise, resolve, reject };
}

/** Lets everything that waits for a finished promise run. */
export const settle = () => new Promise((done) => setTimeout(done));

let resized: (() => void)[] = [];

/** Gives every element this height, and a ResizeObserver that `resize` triggers. */
export function layout(height: number) {
  resized = [];
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => height });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: () => void) {
        resized.push(callback);
      }
      observe() {}
      disconnect() {}
    },
  );
}

export function resize(height: number) {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => height });
  for (const callback of resized) callback();
}

export function page(): HTMLElement {
  const root = document.createElement("div");
  document.body.replaceChildren(root);
  return root;
}

export function button(root: ParentNode, name: string | RegExp): HTMLButtonElement {
  const found = [...root.querySelectorAll("button")].find((b) => {
    const label = b.getAttribute("aria-label") ?? b.textContent ?? "";
    return typeof name === "string" ? label.trim() === name : name.test(label);
  });
  if (!found) throw new Error(`no button ${name}`);
  return found;
}

export function press(target: EventTarget, key: string, more: KeyboardEventInit = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more });
  target.dispatchEvent(event);
  return event;
}

/** Not hidden, and in nothing hidden. */
export const visible = (element: Element | null) => element !== null && element.closest("[hidden]") === null;
