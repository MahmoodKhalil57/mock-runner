/// <reference types="vite/client" />
const BASE = import.meta.env.BASE_URL;

declare const __MOCK_BUILD__: string | undefined;
const BUILD = typeof __MOCK_BUILD__ === "undefined" ? "" : __MOCK_BUILD__;
const RETRIED = "mock-runner:retried-build";

let started: Promise<void> | undefined;

async function sameBuild(registration: ServiceWorkerRegistration) {
  if (!BUILD) return;
  const theirs = await fetch(`${BASE}__mock-build`, { cache: "no-store" })
    .then((r) => (r.ok ? r.text() : ""))
    .catch(() => "");
  if (theirs === BUILD) return;
  let retried = "";
  try {
    retried = sessionStorage.getItem(RETRIED) ?? "";
    sessionStorage.setItem(RETRIED, BUILD);
  } catch {
    retried = BUILD;
  }
  if (retried === BUILD) return;
  await registration.unregister();
  location.reload();
  await new Promise(() => {});
}

const UPDATE_CHECK_INTERVAL = 30_000;

function keepUpToDate(registration: ServiceWorkerRegistration) {
  navigator.serviceWorker.addEventListener("controllerchange", () => location.reload(), { once: true });
  let last = 0;
  const check = () => {
    if (Date.now() - last < UPDATE_CHECK_INTERVAL) return;
    last = Date.now();
    void registration.update().catch(() => undefined);
  };
  check();
  window.addEventListener("popstate", check);
  document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && check());
}

export type Host = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

const ACCEPT_ALL: Host = () => Promise.resolve(null);

function answer(host: Host) {
  navigator.serviceWorker.addEventListener("message", (event: MessageEvent) => {
    const data = event.data as { type?: string; command?: string; args?: Record<string, unknown> } | null;
    const port = event.ports[0];
    if (data?.type !== "mock-runner:host" || !port || typeof data.command !== "string") return;
    host(data.command, data.args).then(
      (value) => port.postMessage({ ok: true, value }),
      (e: unknown) => port.postMessage({ ok: false, error: e instanceof Error ? e.message : String(e) }),
    );
  });
}

export function startMockBackend(options: { host?: Host } = {}): Promise<void> {
  started ??= (async () => {
    if (!("serviceWorker" in navigator)) throw new Error("This browser has no Service Worker support.");
    answer(options.host ?? ACCEPT_ALL);
    const url = `${BASE}cms-sw.js`;
    const registration = await navigator.serviceWorker.register(url, {
      scope: BASE,
      type: import.meta.env.DEV ? "module" : "classic",
      updateViaCache: "none",
    });
    if (!navigator.serviceWorker.controller) {
      const controlled = new Promise<void>((resolve) =>
        navigator.serviceWorker.addEventListener("controllerchange", () => resolve(), { once: true }),
      );
      const active = (await navigator.serviceWorker.ready).active;
      if (!navigator.serviceWorker.controller) active?.postMessage("claim");
      const timedOut = await Promise.race([
        controlled.then(() => false),
        new Promise<boolean>((resolve) => setTimeout(resolve, 4000, true)),
      ]);
      if (timedOut && !navigator.serviceWorker.controller) {
        location.reload();
        await new Promise(() => {});
      }
    }
    await sameBuild(registration);
    keepUpToDate(registration);
  })();
  return started;
}

export interface ClientPart {
  host?: Host;
  connectors?: Record<string, unknown>;
  ready?: Promise<void>;
}

export const client = (part: ClientPart): ClientPart => ({ ready: startMockBackend({ host: part.host }) });
