// A button that opens a list to choose from, by mouse or keyboard.
import { h } from "./dom";

export interface Option {
  value: string;
  detail?: string;
}

export interface PickerOptions {
  label: string;
  /** The key that opens it, for the tooltip. */
  key?: string;
  /** Asked each time the list is opened. */
  load(): Promise<{ options: Option[]; note?: string }>;
  choose(value: string): void;
  /** With this, a value that is not in the list can be typed. */
  typed?: string;
  onError(error: unknown): void;
}

let pickers = 0;

export function createPicker(settings: PickerOptions) {
  const id = `picker-${++pickers}`;
  const value = h("span", { class: "value" });
  const detail = h("span", { class: "detail" });
  const button = h(
    "button",
    { type: "button", "aria-haspopup": "listbox", "aria-expanded": "false" },
    h("span", { class: "picker-label" }, settings.label),
    " ",
    value,
    " ",
    detail,
  );
  if (settings.key) button.title = settings.key;
  const note = h("p", { class: "picker-note" });
  const list = h("ul", { id, role: "listbox", "aria-label": settings.label, tabindex: "-1" });
  const panel = h("div", { class: "picker-panel" }, note, list);
  panel.hidden = true;
  let input: HTMLInputElement | null = null;
  if (settings.typed !== undefined) {
    input = h("input", {
      type: "text",
      role: "combobox",
      inputmode: "numeric",
      autocomplete: "off",
      maxlength: "8",
      "aria-controls": id,
      "aria-expanded": "true",
    });
    panel.prepend(h("label", { class: "picker-typed" }, settings.typed, input));
  }
  const element = h("div", { class: "picker" }, button, panel);

  let options: Option[] = [];
  let active = -1;
  let current = "";
  /** Counts openings, so that a slow list of an earlier one is ignored. */
  let opening = 0;

  function activate(index: number) {
    active = Math.max(-1, Math.min(options.length - 1, index));
    [...list.children].forEach((item, i) => item.classList.toggle("active", i === active));
    const item = list.children[active];
    const focused = input ?? list;
    if (item) {
      focused.setAttribute("aria-activedescendant", item.id);
      item.scrollIntoView?.({ block: "nearest" });
    } else {
      focused.removeAttribute("aria-activedescendant");
    }
  }

  async function open() {
    const mine = ++opening;
    try {
      const loaded = await settings.load();
      if (mine !== opening) return;
      options = loaded.options;
      note.textContent = loaded.note ?? "";
      note.hidden = !loaded.note;
    } catch (error) {
      settings.onError(error);
      return;
    }
    list.replaceChildren(
      ...options.map((option, i) => {
        const item = h(
          "li",
          { id: `${id}-${i}`, role: "option", "aria-selected": String(option.value === current) },
          h("span", { class: "value" }, option.value),
        );
        if (option.detail) item.append(" ", h("span", { class: "detail" }, option.detail));
        item.addEventListener("click", () => choose(option.value));
        return item;
      }),
    );
    if (input) input.value = "";
    panel.hidden = false;
    button.setAttribute("aria-expanded", "true");
    (input ?? list).focus();
    activate(Math.max(0, options.findIndex((option) => option.value === current)));
  }

  function close() {
    opening++;
    panel.hidden = true;
    button.setAttribute("aria-expanded", "false");
  }

  function choose(chosen: string) {
    close();
    button.focus();
    settings.choose(chosen);
  }

  button.addEventListener("click", () => (panel.hidden ? void open() : close()));
  button.addEventListener("keydown", (event) => {
    if (panel.hidden && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      void open();
    }
  });
  panel.addEventListener("keydown", (event) => {
    const page = 8;
    const target = {
      ArrowUp: Math.max(0, active - 1),
      ArrowDown: active + 1,
      PageUp: Math.max(0, active - page),
      PageDown: active + page,
    }[event.key];
    if (target !== undefined) activate(target);
    else if (!input && event.key === "Home") activate(0);
    else if (!input && event.key === "End") activate(options.length - 1);
    else if (event.key === "Escape") {
      close();
      button.focus();
    } else if (event.key === "Enter") {
      const typed = input?.value.trim();
      if (typed) choose(typed);
      else if (options[active]) choose(options[active].value);
    } else return;
    event.preventDefault();
  });
  element.addEventListener("focusout", (event) => {
    if (!element.contains(event.relatedTarget as Node | null)) close();
  });
  // Otherwise a click on the panel would take the focus away and close it.
  panel.addEventListener("mousedown", (event) => {
    if (event.target !== input) event.preventDefault();
  });

  return {
    element,
    open: () => void open(),
    show(text: string, more = "") {
      if (value.textContent !== text) value.textContent = text;
      if (detail.textContent !== more) detail.textContent = more;
      current = text;
    },
  };
}
