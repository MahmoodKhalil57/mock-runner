export const ID = "data-n";

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
  clientWidth: number;
  clientHeight: number;
  scrollWidth: number;
  scrollHeight: number;
}

export interface Viewport {
  width: number;
  height: number;
}

export interface Measured {
  boxes: number[][];
  styles: Record<string, Record<string, string>>;
}

export interface Ask {
  ids: number[];
  props: string[];
}

const FIELDS = 8;
const STYLE_PROPS = ["display", "overflow-x", "overflow-y", "direction", "position", "visibility"];

const kebab = (name: string) =>
  name.startsWith("--") ? name : name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`).replace(/^ms-/, "-ms-");

export function installMeasure(viewport: Viewport) {
  const boxes = new WeakMap<Element, Box>();
  const styles = new WeakMap<Element, Record<string, string>>();
  const askedIds = new Set<number>();
  const askedProps = new Set<string>(STYLE_PROPS);
  let elements: Element[] = [];
  const asked = () => askedIds.size;

  const isViewport = (el: Element) => el === document.documentElement || el === document.body;
  const box = (el: Element): Box | undefined => {
    if (el === document.documentElement)
      return {
        x: 0,
        y: 0,
        width: viewport.width,
        height: viewport.height,
        clientWidth: viewport.width,
        clientHeight: viewport.height,
        scrollWidth: viewport.width,
        scrollHeight: viewport.height,
      };
    return boxes.get(el);
  };

  const proto = window.Element.prototype;
  proto.getBoundingClientRect = function (this: Element) {
    const b = box(this);
    return new window.DOMRect(b?.x ?? 0, b?.y ?? 0, b?.width ?? 0, b?.height ?? 0);
  };
  proto.getClientRects = function (this: Element) {
    const rect = this.getBoundingClientRect();
    const list = rect.width || rect.height ? [rect] : [];
    return Object.assign(list, { item: (i: number) => list[i] ?? null }) as unknown as DOMRectList;
  };
  const sized: [string, (b: Box) => number][] = [
    ["clientWidth", (b) => b.clientWidth],
    ["clientHeight", (b) => b.clientHeight],
    ["offsetWidth", (b) => b.width],
    ["offsetHeight", (b) => b.height],
    ["scrollWidth", (b) => b.scrollWidth],
    ["scrollHeight", (b) => b.scrollHeight],
  ];
  for (const [prop, read] of sized) {
    for (const target of [window.Element.prototype, window.HTMLElement.prototype])
      Object.defineProperty(target, prop, {
        configurable: true,
        get(this: Element) {
          const b = box(this);
          return b ? read(b) : 0;
        },
      });
  }
  for (const [prop, axis] of [
    ["offsetTop", "y"],
    ["offsetLeft", "x"],
  ] as const)
    Object.defineProperty(window.HTMLElement.prototype, prop, {
      configurable: true,
      get(this: HTMLElement) {
        const b = box(this);
        const parent = this.offsetParent ? box(this.offsetParent) : undefined;
        return (b?.[axis] ?? 0) - (parent?.[axis] ?? 0);
      },
    });
  proto.checkVisibility = function (this: Element) {
    const b = box(this);
    return !!b && (b.width > 0 || b.height > 0);
  };

  const computed = window.getComputedStyle.bind(window);
  window.getComputedStyle = ((el: Element, pseudo?: string | null) => {
    const base = computed(el, pseudo);
    if (pseudo || !(el instanceof window.Element)) return base;
    const read = (name: string) => {
      const prop = kebab(name);
      const known = styles.get(el);
      if (known && prop in known) return known[prop]!;
      const id = Number(el.getAttribute(ID));
      if (Number.isInteger(id)) askedIds.add(id);
      if (!askedProps.has(prop)) askedProps.add(prop);
      return base.getPropertyValue(prop);
    };
    return new Proxy(base, {
      get(target, key, receiver) {
        if (key === "getPropertyValue") return (name: string) => read(name);
        if (
          typeof key === "string" &&
          key !== "cssText" &&
          /^[a-z][a-zA-Z]*$/.test(key) &&
          typeof Reflect.get(target, key) === "string"
        )
          return read(key);
        const value = Reflect.get(target, key, receiver) as unknown;
        return typeof value === "function" ? (value as (...a: unknown[]) => unknown).bind(target) : value;
      },
    });
  }) as typeof window.getComputedStyle;

  type Watch = { callback: ResizeObserverCallback; observer: ResizeObserver; targets: Map<Element, string> };
  const watches = new Set<Watch>();
  class MeasuredResizeObserver {
    #watch: Watch;
    constructor(callback: ResizeObserverCallback) {
      this.#watch = { callback, observer: this as unknown as ResizeObserver, targets: new Map() };
      watches.add(this.#watch);
    }
    observe(target: Element) {
      this.#watch.targets.set(target, "");
    }
    unobserve(target: Element) {
      this.#watch.targets.delete(target);
    }
    disconnect() {
      this.#watch.targets.clear();
    }
  }
  window.ResizeObserver = MeasuredResizeObserver as unknown as typeof ResizeObserver;

  class VisibleIntersectionObserver {
    #callback: IntersectionObserverCallback;
    root = null;
    rootMargin = "0px";
    thresholds = [0];
    constructor(callback: IntersectionObserverCallback) {
      this.#callback = callback;
    }
    observe(target: Element) {
      const rect = target.getBoundingClientRect();
      queueMicrotask(() =>
        this.#callback(
          [
            {
              target,
              isIntersecting: true,
              intersectionRatio: 1,
              boundingClientRect: rect,
              intersectionRect: rect,
              rootBounds: null,
              time: 0,
            } as IntersectionObserverEntry,
          ],
          this as unknown as IntersectionObserver,
        ),
      );
    }
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  }
  window.IntersectionObserver = VisibleIntersectionObserver as unknown as typeof IntersectionObserver;

  const deliver = () => {
    let fired = 0;
    for (const watch of watches) {
      const entries: ResizeObserverEntry[] = [];
      for (const [target, seen] of watch.targets) {
        if (!target.isConnected) continue;
        const b = box(target);
        if (!b) continue;
        const key = `${b.width}x${b.height}:${b.clientWidth}x${b.clientHeight}`;
        if (key === seen) continue;
        watch.targets.set(target, key);
        const rect = new window.DOMRect(0, 0, b.clientWidth, b.clientHeight);
        entries.push({
          target,
          contentRect: rect,
          borderBoxSize: [{ inlineSize: b.width, blockSize: b.height }],
          contentBoxSize: [{ inlineSize: b.clientWidth, blockSize: b.clientHeight }],
          devicePixelContentBoxSize: [{ inlineSize: b.clientWidth, blockSize: b.clientHeight }],
        } as unknown as ResizeObserverEntry);
      }
      if (entries.length) {
        fired += entries.length;
        watch.callback(entries, watch.observer);
      }
    }
    return fired;
  };

  return {
    viewport,
    isViewport,
    asked,
    number() {
      elements = [...document.documentElement.querySelectorAll("*")];
      elements.forEach((el, i) => el.setAttribute(ID, String(i)));
      return elements;
    },
    element(id: number) {
      const el = elements[id];
      return el?.isConnected ? el : undefined;
    },
    ask(): Ask {
      return { ids: [...askedIds], props: [...askedProps] };
    },
    apply(measured: Measured) {
      let changed = 0;
      measured.boxes.forEach((row, id) => {
        const el = elements[id];
        if (!el || row.length < FIELDS) return;
        const [x, y, width, height, clientWidth, clientHeight, scrollWidth, scrollHeight] = row as [
          number,
          number,
          number,
          number,
          number,
          number,
          number,
          number,
        ];
        const before = boxes.get(el);
        const next = { x, y, width, height, clientWidth, clientHeight, scrollWidth, scrollHeight };
        if (!before || JSON.stringify(before) !== JSON.stringify(next)) changed++;
        boxes.set(el, next);
      });
      for (const [id, values] of Object.entries(measured.styles)) {
        const el = elements[Number(id)];
        if (!el) continue;
        const before = styles.get(el);
        if (!before || JSON.stringify(before) !== JSON.stringify(values)) changed++;
        styles.set(el, values);
      }
      return changed;
    },
    deliver,
    reset() {
      askedIds.clear();
    },
  };
}

export type Measure = ReturnType<typeof installMeasure>;
