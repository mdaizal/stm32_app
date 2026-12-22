// The commands and events of src-tauri/src/commands.rs, where they are described.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

export const DEMO_PORT = "DEMO";

export interface PortInfo {
  name: string;
  description: string;
  id: string | null;
  isStLink: boolean;
}

export interface Line {
  time: string;
  kind: "text" | "hex" | "sent" | "info";
  content: string;
}

export interface LinesReply {
  generation: number;
  first: number;
  lines: Line[];
}

export type View = "auto" | "text" | "hex";
export type Ending = "crlf" | "lf" | "cr" | "none";

export interface ProbeOutcome {
  best: { baud: number; percent: number } | null;
  bytesSeen: number;
  current: number;
}

export interface Snapshot {
  port: string | null;
  baud: number;
  format: string;
  connected: boolean;
  received: number;
  view: View;
  /** Whether sent lines are shown. */
  echo: boolean;
  /** Without ".bin" and ".log". */
  logPath: string | null;
  generation: number;
  firstLine: number;
  /** One past the newest. */
  endLine: number;
  preview: Line[];
  probeStatus: string | null;
  probeOutcome: ProbeOutcome | null;
  /** The text of the latest info line. */
  notice: string | null;
}

export interface Backend {
  listPorts(): Promise<PortInfo[]>;
  connect(port: string): Promise<void>;
  setBaud(baud: number): Promise<void>;
  setFormat(format: string): Promise<void>;
  startProbe(): Promise<void>;
  clearProbeOutcome(): Promise<void>;
  sendText(text: string, ending: Ending): Promise<void>;
  sendHex(text: string): Promise<void>;
  setView(mode: View): Promise<void>;
  setEcho(on: boolean): Promise<void>;
  clear(): Promise<void>;
  startLog(folder: string): Promise<void>;
  stopLog(): Promise<void>;
  defaultLogFolder(): Promise<string>;
  getLines(first: number, count: number): Promise<LinesReply>;
  getSnapshot(): Promise<Snapshot>;
  /** Resolves once it is listening. */
  onSnapshot(handler: (snapshot: Snapshot) => void): Promise<void>;
  /** Null if the user cancelled. */
  chooseFolder(start: string): Promise<string | null>;
}

export const tauriBackend: Backend = {
  listPorts: () => invoke("list_ports"),
  connect: (port) => invoke("connect", { port }),
  setBaud: (baud) => invoke("set_baud", { baud }),
  setFormat: (format) => invoke("set_format", { format }),
  startProbe: () => invoke("start_probe"),
  clearProbeOutcome: () => invoke("clear_probe_outcome"),
  sendText: (text, ending) => invoke("send_text", { text, ending }),
  sendHex: (text) => invoke("send_hex", { text }),
  setView: (mode) => invoke("set_view", { mode }),
  setEcho: (on) => invoke("set_echo", { on }),
  clear: () => invoke("clear"),
  startLog: (folder) => invoke("start_log", { folder }),
  stopLog: () => invoke("stop_log"),
  defaultLogFolder: () => invoke("default_log_folder"),
  getLines: (first, count) => invoke("get_lines", { first, count }),
  getSnapshot: () => invoke("get_snapshot"),
  onSnapshot: async (handler) => {
    await listen<Snapshot>("snapshot", (event) => handler(event.payload));
  },
  chooseFolder: (start) => open({ directory: true, defaultPath: start, title: "Choose the log folder" }),
};

/**
 * Passes on the present state and every change to it. An event may overtake the reply to
 * `getSnapshot`, which is then out of date.
 */
export async function followSnapshots(backend: Backend, show: (snapshot: Snapshot) => void): Promise<void> {
  let overtaken = false;
  await backend.onSnapshot((snapshot) => {
    overtaken = true;
    show(snapshot);
  });
  const reply = await backend.getSnapshot();
  if (!overtaken) show(reply);
}
