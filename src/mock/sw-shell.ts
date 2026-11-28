import type { Host } from "./runtime/engine.ts";

interface ExtendableEvent extends Event {
  waitUntil(promise: Promise<unknown>): void;
}
interface FetchEvent extends ExtendableEvent {
  request: Request;
  clientId: string;
  respondWith(response: Response | Promise<Response>): void;
}
interface Asker {
  postMessage(message: unknown, transfer: Transferable[]): void;
}
declare const self: {
  registration: { scope: string };
  clients: {
    claim(): Promise<void>;
    get(id: string): Promise<Asker | undefined>;
    matchAll(options: { type: "window" }): Promise<(Asker & { focused: boolean })[]>;
  };
  location: Location;
  skipWaiting(): Promise<void>;
  addEventListener(type: "install" | "activate", listener: (event: ExtendableEvent) => void): void;
  addEventListener(type: "fetch", listener: (event: FetchEvent) => void): void;
  addEventListener(type: "message", listener: (event: ExtendableEvent & { data: unknown }) => void): void;
};

export const base = new URL(self.registration.scope).pathname;
export const apiRoute = `${base}api`;

declare const __MOCK_BUILD__: string | undefined;
const build = typeof __MOCK_BUILD__ === "undefined" ? "" : __MOCK_BUILD__;
declare const __PRECACHE__: { version: string; core: string[]; later: string[] } | undefined;
const precache = typeof __PRECACHE__ === "undefined" ? null : __PRECACHE__;
const CACHE = precache ? `mock-runner-${precache.version}` : "";
const shell = `${base}index.html`;

self.addEventListener("install", (event) =>
  event.waitUntil(
    (async () => {
      if (precache) {
        const cache = await caches.open(CACHE);
        await cache.addAll(precache.core.map((f) => new Request(`${base}${f}`, { cache: "reload" })));
      }
      await self.skipWaiting();
    })(),
  ),
);

self.addEventListener("message", (event) => {
  if (event.data === "claim") event.waitUntil(self.clients.claim());
});

self.addEventListener("activate", (event) =>
  event.waitUntil(
    (async () => {
      if (precache) {
        for (const key of await caches.keys())
          if (key.startsWith("mock-runner-") && key !== CACHE) await caches.delete(key);
        void caches.open(CACHE).then(async (cache) => {
          for (const f of precache.later) {
            const url = `${base}${f}`;
            if (!(await cache.match(url))) await cache.add(url).catch(() => undefined);
          }
        });
      }
      await self.clients.claim();
    })(),
  ),
);

async function cached(request: Request): Promise<Response> {
  const cache = await caches.open(CACHE);
  const hit = await cache.match(request, { ignoreSearch: true, ignoreVary: true });
  if (hit) return hit;
  const response = await fetch(request);
  if (response.ok && response.type === "basic") void cache.put(request, response.clone());
  return response;
}

async function fresh(): Promise<Response> {
  const cache = await caches.open(CACHE);
  const network = fetch(shell, { cache: "no-cache" }).then((response) => {
    if (response.ok) void cache.put(shell, response.clone());
    return response;
  });
  const saved = await cache.match(shell, { ignoreVary: true });
  if (!saved) return network;
  const slow = new Promise<undefined>((resolve) => setTimeout(resolve, 3000, undefined));
  return (await Promise.race([network.catch(() => undefined), slow])) ?? saved;
}

const HOST = "mock-runner:host";

async function askerOf(clientId: string | undefined) {
  const asker = clientId ? await self.clients.get(clientId) : undefined;
  if (asker) return asker;
  const windows = await self.clients.matchAll({ type: "window" });
  return windows.find((w) => w.focused) ?? windows[0];
}

export const hostFor =
  (clientId: string | undefined): Host =>
  async (command, args) => {
    const client = await askerOf(clientId);
    if (!client) throw new Error("The page that asked is gone.");
    const channel = new MessageChannel();
    const reply = new Promise<unknown>((resolve, reject) => {
      channel.port1.onmessage = (e: MessageEvent<{ ok: boolean; value?: unknown; error?: string }>) =>
        e.data.ok ? resolve(e.data.value) : reject(new Error(e.data.error));
    });
    client.postMessage({ type: HOST, command, args }, [channel.port2]);
    return reply;
  };

export type ApiHandler = (request: Request, clientId: string | undefined) => Promise<Response>;

export function serve(handle: ApiHandler) {
  self.addEventListener("fetch", (event) => {
    const url = new URL(event.request.url);
    if (url.origin !== location.origin) return;
    if (url.pathname === `${base}__mock-build`) {
      event.respondWith(
        new Response(build, { headers: { "content-type": "text/plain", "cache-control": "no-store" } }),
      );
      return;
    }
    if (url.pathname === apiRoute || url.pathname.startsWith(`${apiRoute}/`)) {
      event.respondWith(handle(event.request, event.clientId || undefined));
      return;
    }
    if (url.pathname === `${base}explode` || /^explode[/.]/.test(url.pathname.slice(base.length))) return;
    const isDashboardPage =
      event.request.mode === "navigate" &&
      url.pathname.startsWith(base) &&
      (!/\.\w+$/.test(url.pathname) || url.pathname === shell);
    if (isDashboardPage) {
      event.respondWith(precache ? fresh() : fetch(shell));
      return;
    }
    if (precache && event.request.method === "GET" && url.pathname.startsWith(base))
      event.respondWith(cached(event.request));
  });
}
