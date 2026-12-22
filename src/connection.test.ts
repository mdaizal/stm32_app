import { expect, test, vi } from "vitest";

import type { Backend } from "./backend";
import { mountConnection } from "./connection";
import { button, fakeBackend, page, press, settle, snapshot, visible } from "./testing";

function mount(change: Partial<Backend> = {}) {
  const root = page();
  const backend = fakeBackend(change);
  const show = mountConnection(root, backend);
  const options = () =>
    [...root.querySelectorAll<HTMLElement>("[role=option]")].filter(visible).map((o) => o.textContent);
  return { root, backend, show, options, text: () => root.textContent! };
}

test("shows_the_connection", async () => {
  const { show, text } = mount();
  await settle();
  show(snapshot({ port: null, connected: false }));
  expect(text()).toContain("Choose a port");
  show(snapshot({ connected: false }));
  await settle();
  expect(text()).toContain("ST-Link");
  expect(text()).toContain("waiting");
  show(snapshot({ received: 1234 }));
  expect(text()).toContain("connected");
  expect(text()).toContain("1,234");
});

test("f2_lists_the_ports_afresh_and_enter_connects", async () => {
  const { backend, show, options } = mount();
  show(snapshot({ port: null }));
  await settle();
  backend.listPorts.mockResolvedValue([
    { name: "COM7", description: "ST-Link", id: "1", isStLink: true },
    { name: "DEMO", description: "simulated board", id: null, isStLink: false },
  ]);
  press(document, "F2");
  await settle();
  expect(options()).toHaveLength(2);
  expect(options()[0]).toContain("COM7");
  expect(options()[0]).toContain("ST-Link");
  expect(options()[1]).toContain("pretend board");
  press(document.activeElement!, "ArrowDown");
  press(document.activeElement!, "Enter");
  await settle();
  expect(backend.connect).toHaveBeenCalledWith("DEMO");
  expect(options()).toEqual([]);
});

test("without_a_real_port_it_says_to_plug_in_the_board", async () => {
  const demo = { name: "DEMO", description: "simulated board", id: null, isStLink: false };
  const { show, options, text } = mount({ listPorts: async () => [demo] });
  show(snapshot({ port: null }));
  press(document, "F2");
  await settle();
  expect(text()).toContain("No serial ports found. Plug in the board");
  expect(options()).toHaveLength(1);
});

test("speeds_are_in_order_and_another_can_be_typed", async () => {
  const { root, show, options, backend } = mount();
  show(snapshot());
  press(document, "F3");
  await settle();
  const rates = options().map(Number);
  expect(rates).toHaveLength(12);
  expect(rates).toEqual([...rates].sort((a, b) => a - b));
  const typed = document.activeElement as HTMLInputElement;
  expect(root.contains(typed)).toBe(true);
  typed.value = "250000";
  press(typed, "Enter");
  await settle();
  expect(backend.setBaud).toHaveBeenCalledWith(250000);
});

test("a_typed_speed_that_is_no_number_is_refused_visibly", async () => {
  const { root, show, backend } = mount();
  show(snapshot());
  press(document, "F3");
  await settle();
  const typed = document.activeElement as HTMLInputElement;
  typed.value = "fast";
  press(typed, "Enter");
  await settle();
  expect(backend.setBaud).not.toHaveBeenCalled();
  expect(root.querySelector("[role=alert]")!.textContent).toContain("'fast' is not a valid speed");
});

test("escape_closes_without_a_change", async () => {
  const { show, options, backend, root } = mount();
  show(snapshot());
  press(document, "F2");
  await settle();
  press(document.activeElement!, "Escape");
  expect(options()).toEqual([]);
  expect(backend.connect).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(root.querySelector("button"));
});

test("a_better_speed_can_be_used_or_not", async () => {
  const { root, show, backend, text } = mount();
  const outcome = { best: { baud: 115200, percent: 98 }, bytesSeen: 400, current: 9600 };
  show(snapshot({ baud: 9600, probeOutcome: outcome }));
  expect(text()).toContain("115200 looks right: 98% of the data is readable");
  button(root, "Keep 9600").click();
  await settle();
  expect(backend.setBaud).not.toHaveBeenCalled();
  expect(backend.clearProbeOutcome).toHaveBeenCalledTimes(1);
  button(root, "Use 115200").click();
  await settle();
  expect(backend.setBaud).toHaveBeenCalledWith(115200);
  expect(backend.clearProbeOutcome).toHaveBeenCalledTimes(2);
});

test("other_speed_check_results_use_the_known_wording", () => {
  const { show, text } = mount();
  const result = (best: { baud: number; percent: number } | null, bytesSeen: number) =>
    show(snapshot({ probeOutcome: { best, bytesSeen, current: 115200 } }));
  result({ baud: 115200, percent: 100 }, 400);
  expect(text()).toContain("115200 is right: 100% readable.");
  result(null, 0);
  expect(text()).toContain("Nothing received at any speed. Is the board sending?");
  result(null, 90);
  expect(text()).toContain("No speed gave readable text. The board may send binary data.");
});

test("progress_of_the_speed_check_is_shown", () => {
  const { root, show, text } = mount();
  show(snapshot({ probeStatus: "Checking 9600 baud..." }));
  expect(text()).toContain("Checking 9600 baud...");
  expect(button(root, "Find speed").disabled).toBe(true);
});

test("command_errors_are_shown", async () => {
  const { root, show } = mount({ startProbe: vi.fn(async () => Promise.reject("Choose a port first")) });
  show(snapshot({ port: null }));
  button(root, "Find speed").click();
  await settle();
  const alert = root.querySelector("[role=alert]")!;
  expect(visible(alert)).toBe(true);
  expect(alert.textContent).toContain("Choose a port first");
});
