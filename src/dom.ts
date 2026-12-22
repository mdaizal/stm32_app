/** Creates an element. Children that are strings become text, never HTML. */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attributes: Record<string, string> = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  element.append(...children);
  return element;
}

export function actionButton(label: string, action: () => void, attributes: Record<string, string> = {}) {
  const button = h("button", { type: "button", ...attributes }, label);
  button.addEventListener("click", action);
  return button;
}

/** Commands reject with a string. Anything else is a fault in the page. */
export const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** A line that stays until it is dismissed or the next action succeeds. */
export function createNotice() {
  const text = h("span");
  const element = h("p", { class: "notice", role: "alert" }, text, actionButton("Dismiss", () => clear()));
  element.hidden = true;
  const clear = () => {
    element.hidden = true;
    text.textContent = "";
  };
  const show = (error: unknown) => {
    text.textContent = errorText(error);
    element.hidden = false;
  };
  /** Runs `action`. Its failure is shown, its success takes an older notice away. */
  const run = async (action: () => Promise<unknown>) => {
    try {
      await action();
      clear();
    } catch (error) {
      show(error);
    }
  };
  return { element, show, run };
}

/** On the page, and not in a hidden tab. */
export const isShown = (element: Element) => element.isConnected && element.closest("[hidden]") === null;
