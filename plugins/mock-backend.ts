import { createHash } from "node:crypto";
import { copyFile, readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { designSystem } from "saastemlycrm-design-system/vite";
import { build, normalizePath, type Plugin, type ResolvedConfig } from "vite-plus";
import {
  CHECKPOINTS_MANIFEST,
  CHECKPOINTS_PATH,
  EMBEDDED_SVG_FILE,
  SVG_FILE,
  boundsOf,
  defaultFrames,
  framesOf,
  paneFrames,
  layout,
  type CheckpointManifest,
  type ExplodeFrame,
  type PlacedFrame,
} from "../src/explode/pages.ts";
import { captureCheckpoints, SCALE, typeOf } from "./checkpoints.ts";
import { explodeSvg } from "./explode-svg.ts";
import { openViewer } from "./explode-viewer.ts";
import { explodeWatch, type ExplodeWatch } from "./explode-watch.ts";

const SW_ENTRIES = {
  mock: path.resolve(import.meta.dirname, "../src/mock/sw.ts"),
  network: path.resolve(import.meta.dirname, "../src/mock/views-sw.ts"),
};
const PAGES_ROOT = path.resolve(import.meta.dirname, "../src/explode/pages");
const PAGES = ["explode", "explode/frame"];
const pageFile = (page: string) => path.join(PAGES_ROOT, page, "index.html");
const fsUrl = (base: string, file: string) => `${base}@fs/${file.split(path.sep).join("/").replace(/^\//, "")}`;
const BACKEND_MODULE = "virtual:mock-backend";
const DASHBOARD_MODULE = "virtual:mock-dashboard";

export interface MockBackendOptions {
  backend?: "mock" | "network";
  config?: string;
  frontend?: string;
  code?: string;
  frontendCode?: string;
  seed?: string;
  watch?: string[];
  banner?: string;
  precache?: boolean;
  explode?: { frames?: ExplodeFrame[] };
}

const EXPLODE_FILES = new Set([CHECKPOINTS_MANIFEST, SVG_FILE, EMBEDDED_SVG_FILE]);
const isExplodeFile = (rest: string) =>
  EXPLODE_FILES.has(rest) ||
  (rest.startsWith(`${CHECKPOINTS_PATH}/`) && /^[\w.@-]+$/.test(rest.slice(CHECKPOINTS_PATH.length + 1)));

function placeholder(frames: PlacedFrame[]): CheckpointManifest {
  return { builtAt: new Date().toISOString(), source: "dev", deviceScaleFactor: SCALE, ...boundsOf(frames), frames };
}

interface Paths {
  config: string;
  frontend: string;
  code: string;
  frontendCode: string;
  seed: string;
}

function backendModule(paths: () => Paths, network: boolean): Plugin {
  const id = "\0" + BACKEND_MODULE;
  const dashboardId = "\0" + DASHBOARD_MODULE;
  const spec = (p: string) => JSON.stringify(p.split(path.sep).join("/"));
  return {
    name: "mock-runner:backend-module",
    resolveId: (source) => (source === BACKEND_MODULE ? id : source === DASHBOARD_MODULE ? dashboardId : null),
    load(source) {
      const p = paths();
      if (source === dashboardId)
        return [
          'import { dashboardOf } from "saastemlycrm-design-system/contracts";',
          `import backend from ${spec(p.config)};`,
          `import frontend from ${spec(p.frontend)};`,
          `import { code } from ${spec(p.frontendCode)};`,
          "export default dashboardOf(backend, frontend, code);",
          "",
        ].join("\n");
      if (source !== id) return null;
      const views = [
        'import { backendOf, viewsOf } from "saastemlycrm-design-system/contracts";',
        `import backend from ${spec(p.config)};`,
        `import frontend from ${spec(p.frontend)};`,
        `import { code as frontendCode } from ${spec(p.frontendCode)};`,
        "export const views = viewsOf(frontend, frontendCode);",
        'export const users = backend.admin?.user ?? backend.collections.find((c) => c.auth)?.slug ?? "users";',
      ];
      if (network) return `${views.join("\n")}\n`;
      return [
        ...views,
        `import { code } from ${spec(p.code)};`,
        "export default backendOf(backend, code);",
        `export { seedModules } from ${spec(p.seed)};`,
        "",
      ].join("\n");
    },
  };
}

export default function mockBackend(options: MockBackendOptions = {}): Plugin[] {
  let config: ResolvedConfig;
  let stamp = Date.now();
  const buildId = JSON.stringify(String(Date.now()));
  const abs = (p: string) => path.resolve(config.root, p);
  const network = options.backend === "network";
  const SW_ENTRY = SW_ENTRIES[network ? "network" : "mock"];
  const paths = (): Paths => ({
    config: abs(options.config ?? "./lib/backend.ts"),
    frontend: abs(options.frontend ?? "./lib/frontend.ts"),
    code: abs(options.code ?? "./lib/code.ts"),
    frontendCode: abs(options.frontendCode ?? "./lib/code-frontend.ts"),
    seed: abs(options.seed ?? "./lib/seed.ts"),
  });
  const modules = backendModule(paths, network);
  const explodeFrames = (pages: string[] = []): PlacedFrame[] => {
    const routes = (process.env.MOCK_EXPLODE_ROUTES ?? "")
      .split(",")
      .map((r) => r.trim())
      .filter((r) => r.startsWith("/"));
    return layout(
      routes.length ? framesOf(routes) : [...(options.explode?.frames ?? defaultFrames()), ...paneFrames(pages)],
    );
  };
  const explodeCache = (kind: string) => path.join(config.cacheDir, "mock-runner-explode", kind);
  let watch: ExplodeWatch | null = null;

  async function explodeFile(file: string): Promise<{ body: string | Buffer; type: string } | null> {
    if (watch?.ready()) {
      const body = await readFile(path.join(watch.dir, file)).catch(() => null);
      if (body) return { body, type: typeOf(file) };
    }
    if (file.startsWith(`${CHECKPOINTS_PATH}/`)) return null;
    const manifest = placeholder(explodeFrames());
    if (file === CHECKPOINTS_MANIFEST) return { body: JSON.stringify(manifest), type: typeOf(file) };
    return { body: explodeSvg(manifest, () => ""), type: typeOf(file) };
  }

  const watched = () =>
    [
      ...new Set([
        path.dirname(paths().config),
        path.dirname(paths().frontend),
        abs("./payloadcms-config-backend"),
        abs("./payloadcms-config-frontend"),
        abs("./business-sm"),
        path.dirname(paths().seed),
        ...(options.watch ?? []).map(abs),
        path.dirname(SW_ENTRY),
      ]),
    ].map((d) => d + path.sep);

  return [
    modules,
    {
      name: "mock-runner:backend",

      hotUpdate() {
        if (this.environment.name === "client") watch?.changed();
      },

      config() {
        return { define: { __MOCK_BUILD__: buildId } };
      },

      configResolved(resolved) {
        config = resolved;
        resolved.server.fs.allow.push(normalizePath(path.resolve(import.meta.dirname, "..")));
      },

      configureServer(server) {
        const base = server.config.base;
        if (process.env.MOCK_EXPLODE_WATCH === "1") {
          watch = explodeWatch(server, {
            frames: explodeFrames,
            dir: explodeCache("dev"),
            log: (message) => server.config.logger.info(message, { timestamp: true }),
          });
          server.httpServer?.once("close", () => void watch?.close());
          if (process.env.MOCK_EXPLODE_VIEWER === "1")
            server.httpServer?.once("listening", () => {
              const close = openViewer(explodeCache("dev"), path.basename(config.root), (message) =>
                server.config.logger.info(message, { timestamp: true }),
              );
              server.httpServer?.once("close", close);
            });
        }
        const dirs = watched();
        server.watcher.add(dirs);
        const graph = server.environments.client.moduleGraph;
        const inWorker = (file: string) => {
          const seen = new Set<unknown>();
          const queue = [...(graph.getModulesByFile(normalizePath(path.resolve(file))) ?? [])];
          for (let m = queue.shift(); m; m = queue.shift()) {
            if (seen.has(m)) continue;
            seen.add(m);
            if (m.file && path.resolve(m.file) === path.resolve(SW_ENTRY)) return true;
            queue.push(...m.importers);
          }
          return false;
        };
        server.watcher.on("all", (_event, file) => {
          if (!dirs.some((d) => path.resolve(file).startsWith(d)) && !inWorker(file)) return;
          stamp = Date.now();
          server.ws.send({ type: "full-reload" });
        });
        const entry = fsUrl(base, SW_ENTRY);
        server.middlewares.use((req, res, next) => {
          const url = (req.url ?? "").split("?")[0] ?? "";
          const rest = url.startsWith(base) ? url.slice(base.length) : "";
          if (isExplodeFile(rest)) {
            explodeFile(rest)
              .then((found) => {
                if (!found) {
                  res.statusCode = 404;
                  res.end();
                  return;
                }
                res.setHeader("content-type", found.type);
                res.setHeader("cache-control", "no-cache");
                res.end(found.body);
              })
              .catch(next);
            return;
          }
          const page = PAGES.find((p) => url === `${base}${p}/` || url === `${base}${p}`);
          if (page) {
            if (url === `${base}${page}`) {
              res.statusCode = 302;
              res.setHeader("location", `${base}${page}/${(req.url ?? "").slice(url.length)}`);
              res.end();
              return;
            }
            const file = pageFile(page);
            readFile(file, "utf8")
              .then((html) =>
                html.replace(/(src|href)="(\.[^"]+)"/g, (_m, attr: string, rel: string) => {
                  return `${attr}="${fsUrl(base, path.resolve(path.dirname(file), rel))}"`;
                }),
              )
              .then((html) => server.transformIndexHtml(req.url ?? url, html))
              .then((html) => {
                res.setHeader("content-type", "text/html");
                res.setHeader("cache-control", "no-cache");
                res.end(html);
              })
              .catch(next);
            return;
          }
          if (url === `${base}cms-sw.js`) {
            res.setHeader("content-type", "text/javascript");
            res.setHeader("cache-control", "no-cache");
            res.end(`import "${entry}?v=${stamp}";\n`);
            return;
          }
          next();
        });
      },

      async closeBundle() {
        if (config.command !== "build") return;
        const out = path.resolve(config.root, config.build.outDir);
        const banner = options.banner ? { output: { postBanner: options.banner } } : {};
        await build({
          configFile: false,
          root: PAGES_ROOT,
          base: config.base,
          mode: config.mode,
          envDir: config.envDir,
          envPrefix: config.envPrefix,
          cacheDir: config.cacheDir,
          publicDir: false,
          logLevel: "warn",
          plugins: [...designSystem(), backendModule(paths, network)],
          build: {
            outDir: out,
            emptyOutDir: false,
            copyPublicDir: false,
            minify: "oxc",
            rollupOptions: { input: Object.fromEntries(PAGES.map((p) => [p, pageFile(p)])), ...banner },
          },
        });
        const worker = (precache: Awaited<ReturnType<typeof precacheOf>> | undefined) =>
          build({
            configFile: false,
            root: config.root,
            base: config.base,
            mode: config.mode,
            envDir: config.envDir,
            envPrefix: config.envPrefix,
            logLevel: "warn",
            plugins: [backendModule(paths, network)],
            define: { __PRECACHE__: precache ? JSON.stringify(precache) : "undefined", __MOCK_BUILD__: buildId },
            build: {
              outDir: config.build.outDir,
              emptyOutDir: false,
              copyPublicDir: false,
              minify: "oxc",
              rollupOptions: banner,
              lib: {
                entry: SW_ENTRY,
                formats: ["iife"],
                name: "mockBackendWorker",
                fileName: () => "cms-sw.js",
              },
            },
          });
        const offline = async () => (options.precache === false ? undefined : await precacheOf(out));
        if (network) {
          await worker(await offline());
          return;
        }
        await captureCheckpoints({
          out,
          base: config.base,
          cache: explodeCache("build"),
          frames: explodeFrames(),
          worker: () => worker(undefined).then(() => undefined),
          log: (message) => config.logger.info(message),
        });
        await worker(await offline());
        await copyFile(path.join(out, "index.html"), path.join(out, "404.html"));
        await writeFile(path.join(out, ".nojekyll"), "");
      },
    },
  ];
}

const LATER = /\.(jpe?g|png|webp|avif)$/i;
const EXPLODED = /^explode(\/|\.)/;

async function precacheOf(out: string) {
  const files = (await readdir(out, { recursive: true, withFileTypes: true }))
    .filter((d) => d.isFile())
    .map((d) => path.relative(out, path.join(d.parentPath, d.name)).split(path.sep).join("/"))
    .filter((f) => !["cms-sw.js", "404.html", ".nojekyll"].includes(f) && !EXPLODED.test(f))
    .sort();
  const hash = createHash("sha256");
  for (const f of files) hash.update(f).update(await readFile(path.join(out, f)));
  const later = (f: string) => LATER.test(f) && !f.includes("-thumb.") && !f.startsWith("icons/");
  return {
    version: hash.digest("hex").slice(0, 12),
    core: files.filter((f) => !later(f)),
    later: files.filter(later),
  };
}
