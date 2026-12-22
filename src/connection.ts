import { DEMO_PORT, type Backend, type PortInfo, type ProbeOutcome, type Snapshot } from "./backend";
import { actionButton, createNotice, h } from "./dom";
import { createPicker } from "./picker";

const RATES = [2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1000000, 2000000];
const FORMATS = ["8N1", "8E1", "8O1", "7E1", "7O1", "8N2"];

const describe = (port: PortInfo) => (port.name === DEMO_PORT ? "pretend board" : port.description);

function outcomeText({ best, bytesSeen, current }: ProbeOutcome): string {
  if (!best) {
    return bytesSeen === 0
      ? "Nothing received at any speed. Is the board sending?"
      : "No speed gave readable text. The board may send binary data.";
  }
  return best.baud === current
    ? `${best.baud} is right: ${best.percent}% readable.`
    : `${best.baud} looks right: ${best.percent}% of the data is readable`;
}

export function mountConnection(root: HTMLElement, backend: Backend): (snapshot: Snapshot) => void {
  const notice = createNotice();
  let ports: PortInfo[] = [];
  /** The port whose description was looked for. */
  let described: string | null = null;
  let port: string | null = null;

  async function loadPorts() {
    ports = await backend.listPorts();
    showPort();
  }

  const portPicker = createPicker({
    label: "Port",
    key: "F2",
    load: async () => {
      await loadPorts();
      return {
        options: ports.map((p) => ({ value: p.name, detail: describe(p) })),
        note: ports.some((p) => p.name !== DEMO_PORT)
          ? undefined
          : "No serial ports found. Plug in the board, then open this list again.",
      };
    },
    choose: (name) => void notice.run(() => backend.connect(name)),
    onError: notice.show,
  });
  const speedPicker = createPicker({
    label: "Speed",
    key: "F3",
    typed: "Other speed",
    load: async () => ({ options: RATES.map((rate) => ({ value: String(rate) })) }),
    choose: (text) =>
      void notice.run(async () => {
        if (!/^\d+$/.test(text)) throw new Error(`'${text}' is not a valid speed`);
        await backend.setBaud(Number(text));
      }),
    onError: notice.show,
  });
  const formatPicker = createPicker({
    label: "Format",
    load: async () => ({ options: FORMATS.map((value) => ({ value })) }),
    choose: (format) => void notice.run(() => backend.setFormat(format)),
    onError: notice.show,
  });
  const find = actionButton("Find speed", () => {
    if (find.getAttribute("aria-disabled") !== "true") void notice.run(() => backend.startProbe());
  });

  const state = h("span", { class: "state" });
  const received = h("span", { class: "received" });
  const bar = h(
    "div",
    { class: "bar" },
    portPicker.element,
    speedPicker.element,
    formatPicker.element,
    find,
    h("p", { class: "link" }, state, received),
  );

  // Always takes its line, so that nothing moves when there is something to say.
  const latest = h("p", { class: "latest", role: "status" });

  const probeText = h("span", { role: "status" });
  const probeButtons = h("span", { class: "actions" });
  const probe = h("div", { class: "probe" }, probeText, probeButtons);
  probe.hidden = true;
  root.append(bar, latest, probe, notice.element);

  function showPort() {
    const known = ports.find((p) => p.name === port);
    portPicker.show(port ?? "Choose a port", known ? describe(known) : "");
  }

  function probeActions(outcome: ProbeOutcome): HTMLButtonElement[] {
    const done = () => void notice.run(() => backend.clearProbeOutcome());
    const { best, current } = outcome;
    if (!best || best.baud === current) return [actionButton("OK", done)];
    const use = () =>
      void notice.run(async () => {
        await backend.setBaud(best.baud);
        await backend.clearProbeOutcome();
      });
    return [actionButton(`Use ${best.baud}`, use, { class: "primary" }), actionButton(`Keep ${current}`, done)];
  }

  let probeShown = "";
  function showProbe({ probeStatus, probeOutcome }: Snapshot) {
    // Rebuilt only on a change, or a button would lose the focus while data arrives.
    const now = JSON.stringify([probeStatus, probeOutcome]);
    if (now === probeShown) return;
    probeShown = now;
    // Not `disabled`, which would drop the focus.
    find.setAttribute("aria-disabled", String(probeStatus !== null));
    if (probeButtons.contains(document.activeElement)) find.focus();
    probe.hidden = probeStatus === null && probeOutcome === null;
    probe.classList.toggle("running", probeStatus !== null);
    probeText.textContent = probeStatus ?? (probeOutcome ? outcomeText(probeOutcome) : "");
    probeButtons.replaceChildren(...(probeStatus === null && probeOutcome ? probeActions(probeOutcome) : []));
  }

  document.addEventListener("keydown", (event) => {
    if (!root.isConnected || event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
    if (event.key === "F2") portPicker.open();
    else if (event.key === "F3") speedPicker.open();
  });

  return (snapshot) => {
    port = snapshot.port;
    showPort();
    if (port !== null && port !== described) {
      described = port;
      if (!ports.some((p) => p.name === port)) loadPorts().catch(notice.show);
    }
    speedPicker.show(String(snapshot.baud));
    formatPicker.show(snapshot.format);
    const name = port === null ? "no port chosen" : snapshot.connected ? "connected" : "waiting";
    if (state.textContent !== name) state.textContent = name;
    state.dataset.state = port === null ? "none" : name;
    received.textContent = `${snapshot.received.toLocaleString("en-US")} bytes received`;
    const text = snapshot.notice ?? "";
    // Only on a change, because a screen reader reads out every one.
    if (latest.textContent !== text) {
      latest.textContent = text;
      latest.title = text;
    }
    showProbe(snapshot);
  };
}
