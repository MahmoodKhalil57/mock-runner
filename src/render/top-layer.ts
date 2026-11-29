export const POPOVER_OPEN = "data-popover-open";
export const MODAL = "data-modal";

type Popover = HTMLElement & {
  showPopover(): void;
  hidePopover(): void;
  togglePopover(force?: boolean): boolean;
};

const toggle = (type: "beforetoggle" | "toggle", oldState: string, newState: string) =>
  Object.assign(new Event(type, { cancelable: type === "beforetoggle" }), { oldState, newState });

const selectors = (selector: unknown) =>
  typeof selector === "string"
    ? selector.replaceAll(":popover-open", `[${POPOVER_OPEN}]`).replaceAll(":modal", `[${MODAL}]`)
    : selector;

export function installTopLayer() {
  const isOpen = (el: Element) => el.hasAttribute(POPOVER_OPEN);
  const manual = (el: Element) => el.getAttribute("popover") === "manual";
  const proto = window.HTMLElement.prototype as unknown as Popover;
  proto.showPopover = function (this: Popover) {
    if (isOpen(this) || !this.dispatchEvent(toggle("beforetoggle", "closed", "open"))) return;
    if (!manual(this))
      for (const other of document.querySelectorAll<Popover>(`[${POPOVER_OPEN}]`))
        if (!manual(other) && !other.contains(this)) other.hidePopover();
    this.setAttribute(POPOVER_OPEN, "");
    queueMicrotask(() => this.dispatchEvent(toggle("toggle", "closed", "open")));
  };
  proto.hidePopover = function (this: Popover) {
    if (!isOpen(this)) return;
    this.dispatchEvent(toggle("beforetoggle", "open", "closed"));
    this.removeAttribute(POPOVER_OPEN);
    queueMicrotask(() => this.dispatchEvent(toggle("toggle", "open", "closed")));
  };
  proto.togglePopover = function (this: Popover, force?: boolean) {
    const open = force ?? !isOpen(this);
    if (open) this.showPopover();
    else this.hidePopover();
    return open;
  };

  for (const target of [window.Element.prototype, window.Document.prototype, window.DocumentFragment.prototype]) {
    const methods = target as unknown as Record<string, (selector: unknown, ...rest: unknown[]) => unknown>;
    for (const name of ["matches", "closest", "querySelector", "querySelectorAll"]) {
      const original = methods[name];
      if (typeof original !== "function") continue;
      methods[name] = function (this: unknown, selector: unknown, ...rest: unknown[]) {
        return original.call(this, selectors(selector), ...rest);
      };
    }
  }

  document.addEventListener("click", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const invoker = target?.closest("[popovertarget]");
    if (invoker) {
      const popover = document.getElementById(invoker.getAttribute("popovertarget") ?? "") as Popover | null;
      const action = invoker.getAttribute("popovertargetaction") ?? "toggle";
      if (popover) {
        if (action === "show") popover.showPopover();
        else if (action === "hide") popover.hidePopover();
        else popover.togglePopover();
      }
      return;
    }
    for (const open of document.querySelectorAll<Popover>(`[${POPOVER_OPEN}]`))
      if (!manual(open) && !(target && open.contains(target))) open.hidePopover();
  });

  const dialog = window.HTMLDialogElement.prototype;
  const showModal = Reflect.get(dialog, "showModal") as (this: HTMLDialogElement) => void;
  const close = Reflect.get(dialog, "close") as (this: HTMLDialogElement, value?: string) => void;
  dialog.showModal = function (this: HTMLDialogElement) {
    showModal.call(this);
    this.setAttribute(MODAL, "");
  };
  dialog.close = function (this: HTMLDialogElement, value?: string) {
    this.removeAttribute(MODAL);
    close.call(this, value);
  };
}
