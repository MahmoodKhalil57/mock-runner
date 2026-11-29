import { GlobalRegistrator } from "@happy-dom/global-registrator";
import path from "node:path";

const width = Number(process.argv[3] ?? 1080);
const height = Number(process.argv[4] ?? 640);
const { createServer } = await import("vite-plus");
const started = performance.now();
const server = await createServer({
  root: process.cwd(),
  logLevel: "error",
  server: { middlewareMode: true, hmr: false, ws: false },
  appType: "custom",
  ssr: { resolve: { conditions: ["browser"], externalConditions: ["browser"] } },
});
GlobalRegistrator.register({ url: "http://localhost:5299/", width, height });
const viewportSized = (el: Element) => el === document.documentElement || el.hasAttribute("data-frame");
for (const [prop, size] of [
  ["clientWidth", () => width],
  ["clientHeight", () => height],
  ["offsetWidth", () => width],
  ["offsetHeight", () => height],
] as const) {
  const base =
    Object.getOwnPropertyDescriptor(window.HTMLElement.prototype, prop) ??
    Object.getOwnPropertyDescriptor(window.Element.prototype, prop);
  Object.defineProperty(window.HTMLElement.prototype, prop, {
    configurable: true,
    get(this: HTMLElement) {
      return viewportSized(this) ? size() : (base?.get?.call(this) as number);
    },
  });
}
const entry = path.resolve(import.meta.dirname, "../src/render/compose.ts");
const { compose } = (await server.ssrLoadModule(entry)) as { compose: (route: string) => Promise<HTMLElement> };
const loaded = performance.now();
const root = await compose(process.argv[2] ?? "/");
for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 25));
const composed = performance.now();

const out = process.argv[5];
if (out) {
  const { readFileSync, readdirSync, writeFileSync } = await import("node:fs");
  const assets = path.join(process.cwd(), "dist-desktop", "assets");
  const css = readdirSync(assets)
    .filter((f) => f.endsWith(".css") && !f.startsWith("frame-"))
    .map((f) => readFileSync(path.join(assets, f), "utf8"))
    .join("\n");
  for (const s of document.querySelectorAll("script, link[rel=stylesheet], style[data-vite-dev-id]")) s.remove();
  const style = document.createElement("style");
  style.textContent = css;
  document.head.append(style);
  writeFileSync(out, `<!doctype html>${document.documentElement.outerHTML}`);
  console.log(`wrote ${out} (${(document.documentElement.outerHTML.length / 1024).toFixed(0)} KiB)`);
}

const counts = new Map<string, number>();
const walk = (el: Element) => {
  const tag = el.tagName.toLowerCase();
  counts.set(tag, (counts.get(tag) ?? 0) + 1);
  for (const child of el.children) walk(child);
};
walk(root);
const tags = [...counts].sort((a, b) => b[1] - a[1]);
console.log(
  `loaded modules ${((loaded - started) / 1000).toFixed(2)} s, composed ${((composed - loaded) / 1000).toFixed(2)} s`,
);
console.log(
  "primitives:",
  tags
    .filter(([t]) => t.startsWith("ui-"))
    .map(([t, n]) => `${t}×${n}`)
    .join(" "),
);
console.log(
  "raw:",
  tags
    .filter(([t]) => !t.startsWith("ui-"))
    .map(([t, n]) => `${t}×${n}`)
    .join(" "),
);
console.log("text:", root.textContent?.replace(/\s+/g, " ").trim().slice(0, 300));
process.exit(0);
