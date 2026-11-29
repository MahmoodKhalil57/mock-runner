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
const entry = path.resolve(import.meta.dirname, "../src/render/compose.ts");
const { compose } = (await server.ssrLoadModule(entry)) as { compose: (route: string) => Promise<HTMLElement> };
const loaded = performance.now();
const root = await compose(process.argv[2] ?? "/");
for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 25));
const composed = performance.now();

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
