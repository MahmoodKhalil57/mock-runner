import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { installMeasure, type Ask, type Measured } from "../src/render/measure.ts";
import { installTopLayer } from "../src/render/top-layer.ts";
import type { Open, PlacedFrame } from "../src/explode/pages.ts";

const MARK = "\u0001";
const out = process.stdout.write.bind(process.stdout);
const send = (message: object) => out(`${MARK}${JSON.stringify(message)}\n`);
const log = (...parts: unknown[]) => {
  try {
    process.stderr.write(`${parts.map(String).join(" ")}\n`);
  } catch {
    return;
  }
};
console.log = console.info = console.debug = console.warn = log;
process.stdout.write = ((chunk: string | Uint8Array) => {
  log(typeof chunk === "string" ? chunk.trimEnd() : Buffer.from(chunk).toString().trimEnd());
  return true;
}) as typeof process.stdout.write;
process.stderr.on("error", () => undefined);

process.on("unhandledRejection", (reason) => {
  const text = reason instanceof Error ? reason.message : String(reason);
  if (!/animation was canceled/i.test(text)) log(`render: unhandled rejection: ${text}`);
});

const MAX_ROUNDS = 8;
const QUIET_TURNS = 3;
const MAX_TURNS = 600;

const { createServer } = await import("vite-plus");
const server = await createServer({
  root: process.cwd(),
  logLevel: "error",
  server: { middlewareMode: true, hmr: false, ws: false, fs: { strict: false } },
  appType: "custom",
  ssr: { resolve: { conditions: ["browser"], externalConditions: ["browser"] } },
});

GlobalRegistrator.register({
  url: "http://localhost:5299/",
  width: 1080,
  height: 640,
  settings: { navigation: { disableMainFrameNavigation: true, disableChildFrameNavigation: true } },
});
const measure = installMeasure({ width: 1080, height: 640 });
installTopLayer();
const define = customElements.define.bind(customElements);
customElements.define = (name, constructor, options) => {
  if (!customElements.get(name)) define(name, constructor, options);
};

const { compile, optimize } = await import("@tailwindcss/node");
const styles = (await server.environments.ssr.pluginContainer.resolveId("saastemlycrm-design-system/styles.css"))!.id;
const compiler = await compile(readFileSync(styles, "utf8"), { base: path.dirname(styles), onDependency: () => {} });
const candidates = new Set<string>();
const pageHtml = readFileSync(path.resolve(path.dirname(styles), "../vite/page.html"), "utf8");
const glassFilters = pageHtml.slice(pageHtml.indexOf("<svg"), pageHtml.indexOf("</svg>") + "</svg>".length);
const longhands = (css: string) =>
  css.replace(/(^|[;{\s])container:\s*([^;{}]+?)\s*(;|})/g, (_, lead: string, value: string, end: string) => {
    const [name, type] = value.split("/").map((v) => v.trim());
    return `${lead}container-name:${name};${type ? `container-type:${type};` : ""}${end === "}" ? "}" : ""}`;
  });
const systemFont = (css: string) => css.replace(/(^|[,:\s])(["']?)Segoe UI\2(?=\s*[,;}])/g, '$1"Segoe UI"');
const UA = `@layer render-ua {
  [popover] {
    position: fixed;
    inset: 0;
    width: fit-content;
    height: fit-content;
    margin: auto;
    border: solid;
    padding: 0.25em;
    overflow: auto;
    color: CanvasText;
    background-color: Canvas;
  }
  [data-backdrop] {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.1);
  }
  select {
    display: inline-grid;
    align-items: center;
  }
  select > option[selected],
  select > optgroup > option[selected] {
    display: block !important;
    padding: 0 !important;
    margin: 0 !important;
    border-radius: 0 !important;
    background: none !important;
    color: inherit !important;
    font: inherit !important;
    white-space: nowrap !important;
  }
}
`;
const backdrops = (css: string) =>
  css.replace(/(^|[\s,{(])::backdrop/g, "$1[data-backdrop]").replaceAll("::backdrop", " + [data-backdrop]");
const placeholders = (css: string) =>
  css
    .replace(/(^|[\s,{(>+~])::placeholder/g, "$1[data-placeholder-shown]")
    .replaceAll("::placeholder", "[data-placeholder-shown]")
    .replaceAll(":placeholder-shown", "[data-placeholder-shown]");
const cssNow = () =>
  UA +
  placeholders(backdrops(systemFont(longhands(optimize(compiler.build([...candidates]), { minify: false }).code))));
let cssSent = false;
const shareCss = () => {
  let grew = false;
  for (const el of document.querySelectorAll("[class]"))
    for (const token of (el.getAttribute("class") ?? "").split(/\s+/))
      if (token && !candidates.has(token)) {
        candidates.add(token);
        grew = true;
      }
  if (!grew && cssSent) return;
  cssSent = true;
  send({ t: "css", css: cssNow() });
};

type Compose = {
  frames(): PlacedFrame[];
  compose(route: string, open?: Open): Promise<HTMLElement>;
  openSides(open?: Open): Promise<boolean>;
};
const entry = path.resolve(import.meta.dirname, "../src/render/compose.ts");
const load = async () => (await server.ssrLoadModule(entry)) as Compose;
let composer = await load();

const replies: ((m: Measured) => void)[] = [];
type Act = { type: "click"; n: number } | { type: "key"; key: string; text: string };
type Job = { kind: "all" } | { kind: "frame"; frame: PlacedFrame } | { kind: "act"; id: string; act: Act };
const jobs: Job[] = [];
let wake: (() => void) | null = null;
const push = (job: Job) => {
  jobs.push(job);
  wake?.();
};

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  if (!line.trim()) return;
  const message = JSON.parse(line) as { t: string } & Record<string, unknown>;
  if (message.t === "boxes") replies.shift()?.(message as unknown as Measured);
  else if (message.t === "click")
    push({ kind: "act", id: String(message.id), act: { type: "click", n: Number(message.n) } });
  else if (message.t === "key")
    push({
      kind: "act",
      id: String(message.id),
      act: {
        type: "key",
        key: typeof message.key === "string" ? message.key : "",
        text: typeof message.text === "string" ? message.text : "",
      },
    });
  else if (message.t === "quit") process.exit(0);
});
process.stdin.on("end", () => process.exit(0));

const turn = () => new Promise<void>((resolve) => setImmediate(resolve));
async function settle() {
  let mutations = 0;
  const observer = new MutationObserver((records) => (mutations += records.length));
  observer.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  let quiet = 0;
  for (let turns = 0; quiet < QUIET_TURNS && turns < MAX_TURNS; turns++) {
    const before = mutations;
    for (const animation of document.getAnimations?.() ?? []) if (animation.playState === "running") animation.finish();
    await turn();
    quiet = mutations === before ? quiet + 1 : 0;
  }
  observer.disconnect();
}

const TOP_LAYER = "[data-popover-open], dialog[data-modal]";

function syncForms() {
  for (const el of document.querySelectorAll("input")) {
    if (el.type === "checkbox" || el.type === "radio") el.toggleAttribute("checked", el.checked);
    else if (el.getAttribute("value") !== el.value) el.setAttribute("value", el.value);
  }
  for (const el of document.querySelectorAll("textarea")) if (el.textContent !== el.value) el.textContent = el.value;
  for (const el of document.querySelectorAll("option")) el.toggleAttribute("selected", el.selected);
}

function inherited(el: Element) {
  const seen = new Set<string>();
  let vars = "";
  for (let at = el.parentElement; at; at = at.parentElement) {
    const style = (at as HTMLElement).style;
    if (!style) continue;
    for (let i = 0; i < style.length; i++) {
      const name = style[i]!;
      if (!name.startsWith("--") || seen.has(name)) continue;
      seen.add(name);
      vars += `${name}:${style.getPropertyValue(name)};`;
    }
  }
  return vars.replaceAll('"', "&quot;");
}

function freezeAnimations() {
  for (const animation of document.querySelectorAll("animate, set, animateTransform, animateColor")) {
    const target = animation.parentElement;
    const name = animation.getAttribute("attributeName");
    const values = animation
      .getAttribute("values")
      ?.split(";")
      .map((v) => v.trim());
    const end = animation.getAttribute("to") ?? values?.[values.length - 1];
    if (target && name && end !== undefined && animation.getAttribute("fill") === "freeze")
      target.setAttribute(name, end);
    animation.remove();
  }
}

function showPlaceholders() {
  const shown = [
    ...document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("input[placeholder], textarea[placeholder]"),
  ].filter((el) => !el.value);
  for (const el of shown) {
    el.setAttribute("data-placeholder-shown", "");
    if (el instanceof HTMLTextAreaElement) el.textContent = el.placeholder;
    else el.setAttribute("value", el.placeholder);
  }
  return () => {
    for (const el of shown) {
      el.removeAttribute("data-placeholder-shown");
      if (el instanceof HTMLTextAreaElement) el.textContent = "";
      else el.setAttribute("value", "");
    }
  };
}

const WAVES_BASE = 0.62;

function wavesBackground(waves: Element, width: number, height: number) {
  const number = (name: string, fallback: number) => {
    const value = Number(waves.getAttribute(name));
    return Number.isFinite(value) && waves.hasAttribute(name) ? value : fallback;
  };
  const spacing = number("spacing", 10);
  const line = number("line-width", 1);
  const alpha = WAVES_BASE * number("opacity", 1);
  const turn = (number("rotation", 0) * Math.PI) / 180;
  const angle = (Math.atan2(Math.cos(turn), -Math.sin(turn)) * 180) / Math.PI;
  const across =
    Math.abs(width * Math.sin((angle * Math.PI) / 180)) + Math.abs(height * Math.cos((angle * Math.PI) / 180));
  const start = (((across / 2 - line / 2) % spacing) + spacing) % spacing;
  const color = `color-mix(in srgb, currentColor ${(alpha * 100).toFixed(1)}%, transparent)`;
  const stops =
    start + line <= spacing
      ? `transparent 0 ${start}px, ${color} ${start}px ${start + line}px, transparent ${start + line}px ${spacing}px`
      : `${color} 0 ${start + line - spacing}px, transparent ${start + line - spacing}px ${start}px, ${color} ${start}px ${spacing}px`;
  return `background-image:repeating-linear-gradient(${angle.toFixed(2)}deg, ${stops});background-position:center;background-size:100% 100%;`;
}

function drawWaves() {
  const drawn: [HTMLElement, string | null][] = [];
  for (const waves of document.querySelectorAll("ui-waves")) {
    const canvas = waves.querySelector<HTMLElement>("canvas");
    const box = canvas?.getBoundingClientRect();
    if (!canvas || !box?.width || !box.height) continue;
    if (waves.getAttribute("amplitude") !== "0" || waves.getAttribute("twist") !== "0") continue;
    drawn.push([canvas, canvas.getAttribute("style")]);
    canvas.setAttribute(
      "style",
      `${canvas.getAttribute("style") ?? ""};${wavesBackground(waves, box.width, box.height)}`,
    );
  }
  return () => {
    for (const [canvas, style] of drawn)
      if (style === null) canvas.removeAttribute("style");
      else canvas.setAttribute("style", style);
  };
}

function snapshot() {
  freezeAnimations();
  syncForms();
  const hidePlaceholders = showPlaceholders();
  const clearWaves = drawWaves();
  let html = `<!doctype html>${document.documentElement.outerHTML}`;
  clearWaves();
  hidePlaceholders();
  let hoisted = "";
  for (const el of document.querySelectorAll(TOP_LAYER)) {
    if (el.parentElement?.closest(TOP_LAYER)) continue;
    const part = el.outerHTML;
    const at = html.indexOf(part);
    if (at < 0) continue;
    html = html.slice(0, at) + html.slice(at + part.length);
    const backdrop = el.localName === "dialog" ? "<div data-backdrop></div>" : "";
    hoisted += `<div style="display:contents;${inherited(el)}">${part}${backdrop}</div>`;
  }
  const end = html.lastIndexOf("</body>");
  return end < 0 ? html + hoisted + glassFilters : html.slice(0, end) + hoisted + glassFilters + html.slice(end);
}

function ask(request: object): Promise<Measured> {
  return new Promise((resolve) => {
    replies.push(resolve);
    send(request);
  });
}

async function layoutLoop(frame: PlacedFrame) {
  for (let round = 0; round < MAX_ROUNDS; round++) {
    const t0 = performance.now();
    measure.number();
    shareCss();
    const t1 = performance.now();
    const before: Ask = measure.ask();
    const html = snapshot();
    const t2 = performance.now();
    const measured = await ask({ t: "measure", w: frame.width, h: frame.height, html, ask: before });
    const t3 = performance.now();
    const changed = measure.apply(measured);
    const fired = measure.deliver();
    const t4 = performance.now();
    await settle();
    if (process.env.RENDER_TIMES)
      log(
        `  round ${round}: number+css ${(t1 - t0).toFixed(0)} serialize ${(t2 - t1).toFixed(0)} (${(html.length / 1024).toFixed(0)} KiB) rust ${(t3 - t2).toFixed(0)} apply ${(t4 - t3).toFixed(0)} settle ${(performance.now() - t4).toFixed(0)} changed ${changed} fired ${fired}`,
      );
    const after = measure.ask();
    const asked = after.ids.length !== before.ids.length || after.props.length !== before.props.length;
    if (!changed && !fired && !asked) return round + 1;
  }
  return MAX_ROUNDS;
}

const acts = new Map<string, Act[]>();
let frames: PlacedFrame[] = [];
let live: string | null = null;

function click(n: number) {
  const el = measure.element(n);
  return el ? clickElement(el) : false;
}

function clickElement(el: Element) {
  const box = el.getBoundingClientRect();
  const at = { bubbles: true, cancelable: true, composed: true, button: 0, clientX: box.x + 1, clientY: box.y + 1 };
  el.dispatchEvent(new PointerEvent("pointerdown", at));
  el.dispatchEvent(new MouseEvent("mousedown", at));
  if (el instanceof HTMLElement && el.tabIndex >= 0) el.focus();
  el.dispatchEvent(new PointerEvent("pointerup", at));
  el.dispatchEvent(new MouseEvent("mouseup", at));
  if (el instanceof HTMLElement) el.click();
  else el.dispatchEvent(new MouseEvent("click", at));
  return true;
}

const editable = (el: Element | null): el is HTMLInputElement | HTMLTextAreaElement =>
  el instanceof HTMLTextAreaElement ||
  (el instanceof HTMLInputElement && !["checkbox", "radio", "button", "submit", "reset", "file"].includes(el.type));

function press(key: string, text: string) {
  const el = document.activeElement ?? document.body;
  const init = { key, bubbles: true, cancelable: true, composed: true };
  const allowed = el.dispatchEvent(new KeyboardEvent("keydown", init));
  if (allowed && editable(el)) {
    const before = el.value;
    if (key === "Backspace") el.value = before.slice(0, -1);
    else if (text && key !== "Enter") el.value = before + text;
    if (el.value !== before)
      el.dispatchEvent(
        new InputEvent("input", {
          bubbles: true,
          composed: true,
          data: text || null,
          inputType: key === "Backspace" ? "deleteContentBackward" : "insertText",
        }),
      );
    if (key === "Enter" && el instanceof HTMLInputElement) el.form?.requestSubmit();
  }
  el.dispatchEvent(new KeyboardEvent("keyup", init));
}

function perform(act: Act) {
  if (act.type === "click") return click(act.n);
  press(act.key, act.text);
  return true;
}

async function draw(frame: PlacedFrame) {
  const started = performance.now();
  Object.assign(measure.viewport, { width: frame.width, height: frame.height });
  (window as unknown as { happyDOM: { setViewport(size: object): void } }).happyDOM.setViewport({
    width: frame.width,
    height: frame.height,
  });
  measure.reset();
  await composer.compose(frame.route, frame.open);
  const composed = performance.now();
  await settle();
  if (process.env.RENDER_TIMES)
    log(`  compose ${(composed - started).toFixed(0)} settle ${(performance.now() - composed).toFixed(0)}`);
  let rounds = await layoutLoop(frame);
  if (await composer.openSides(frame.open)) {
    await settle();
    rounds += await layoutLoop(frame);
  }
  for (const step of frame.steps ?? []) {
    const target = document.querySelector(step);
    if (!target) {
      log(`render: ${frame.id} has nothing matching ${step}`);
      break;
    }
    clickElement(target);
    await settle();
    rounds += await layoutLoop(frame);
  }
  for (const act of acts.get(frame.id) ?? []) {
    perform(act);
    await settle();
    rounds += await layoutLoop(frame);
  }
  live = frame.id;
  const html = snapshot();
  send({ t: "frame", id: frame.id, w: frame.width, h: frame.height, html });
  if (process.env.RENDER_DUMP) {
    const css = cssNow();
    writeFileSync(
      path.join(process.env.RENDER_DUMP, `${frame.id}.html`),
      html.replace(/<head[^>]*>/, (head) => `${head}<style>${css}</style>`),
    );
  }
  log(`render: ${frame.id} in ${(performance.now() - started).toFixed(0)} ms, ${rounds} layout rounds`);
}

async function run(job: Job) {
  if (job.kind === "all") {
    const only = process.env.RENDER_FRAMES?.split(",").filter(Boolean);
    const wanted = (id: string) =>
      !only || only.some((pick) => (pick.endsWith("*") ? id.startsWith(pick.slice(0, -1)) : id === pick));
    frames = composer.frames().filter((f) => wanted(f.id));
    send({ t: "frames", frames });
    jobs.splice(0, jobs.length, ...jobs.filter((j) => j.kind === "act"));
    for (const frame of frames) jobs.push({ kind: "frame", frame });
    return;
  }
  if (job.kind === "frame") return draw(job.frame);
  const frame = frames.find((f) => f.id === job.id);
  if (!frame) return;
  if (live !== frame.id) await draw(frame);
  if (job.act.type === "click" && !measure.element(job.act.n)) return;
  acts.set(frame.id, [...(acts.get(frame.id) ?? []), job.act]);
  perform(job.act);
  await settle();
  await layoutLoop(frame);
  send({ t: "frame", id: frame.id, w: frame.width, h: frame.height, html: snapshot() });
}

const OWN = /[\\/](node_modules|saastemlycrm-design-system)[\\/]/;
const project = path.resolve(process.cwd());
server.watcher.on("change", (file) => {
  const changed = path.resolve(file);
  if (OWN.test(changed) || !changed.startsWith(project + path.sep)) return;
  const graph = server.environments.ssr.moduleGraph;
  for (const mod of graph.idToModuleMap.values()) if (!OWN.test(mod.id ?? "")) graph.invalidateModule(mod);
  acts.clear();
  push({ kind: "all" });
  log(`render: ${path.relative(process.cwd(), file)} changed, recomposing`);
});

push({ kind: "all" });
for (;;) {
  const job = jobs.shift();
  if (!job) {
    await new Promise<void>((resolve) => (wake = resolve));
    wake = null;
    continue;
  }
  if (job.kind === "all") composer = await load();
  try {
    await run(job);
  } catch (e) {
    const problem = e instanceof Error ? e : new Error(String(e));
    log(`render: ${job.kind === "frame" ? job.frame.id : job.kind} failed: ${problem.stack ?? problem.message}`);
    send({ t: "error", id: job.kind === "frame" ? job.frame.id : null, message: problem.message });
  }
}
