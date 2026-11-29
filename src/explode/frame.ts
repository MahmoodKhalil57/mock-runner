import "saastemlycrm-design-system/styles.css";
import { startDashboard } from "saastemlycrm-design-system/app";
import config, { seedModules } from "virtual:mock-backend";
import dashboard from "virtual:mock-dashboard";
import { seedsFromGlob } from "../mock/runtime/seed.ts";
import { startMockBackend } from "../start.ts";
import { BLANK_ROUTE, FRAME_PATH, OPAQUE, frameSearch, renderKey, shellSettled } from "./pages.ts";

type DashboardConfig = Parameters<typeof startDashboard>[0]["config"];
type Person = { id: string; email: string; password: string; name?: string; initials?: string; role?: string };
type App = HTMLElement & { route?: unknown; updateComplete?: Promise<unknown> };
type Shell = HTMLElement & {
  updateComplete?: Promise<unknown>;
  navOpen: boolean;
  asideOpen: boolean;
  toggleNav(open?: boolean): Promise<unknown>;
  toggleAside(open?: boolean): Promise<unknown>;
};

type Viewer = HTMLElement & { user?: unknown; access?: unknown };

class ExplodeBlank extends HTMLElement {
  #user: unknown;
  #access: unknown;

  get user() {
    return this.#user;
  }

  set user(value: unknown) {
    this.#user = value;
    const inner = this.firstElementChild as Viewer | null;
    if (inner) inner.user = value;
  }

  get access() {
    return this.#access;
  }

  set access(value: unknown) {
    this.#access = value;
    const inner = this.firstElementChild as Viewer | null;
    if (inner) inner.access = value;
  }

  connectedCallback() {
    if (new URLSearchParams(location.search).get("open") !== "widgets" || this.firstElementChild) return;
    const inner = document.createElement("explode-widgets") as Viewer;
    inner.user = this.#user;
    inner.access = this.#access;
    this.append(inner);
  }
}
if (!customElements.get("explode-blank")) customElements.define("explode-blank", ExplodeBlank);

const BASE = import.meta.env.BASE_URL;
const ROOT = BASE.replace(/\/$/, "");
const project: DashboardConfig = dashboard;
const userSlug = config.admin?.user ?? config.collections.find((c) => c.auth)?.slug ?? "users";
const people = (seedsFromGlob(seedModules).collections[userSlug] ?? []).filter(
  (u): u is Person => typeof u.email === "string" && typeof u.password === "string" && !!u.password,
);

const params = new URLSearchParams(location.search);
const wanted = params.get("as")?.toLowerCase();
const asked = params.get("open");
const open =
  asked === "nav" ||
  asked === "aside" ||
  asked === "both" ||
  asked === "none" ||
  asked === "page" ||
  asked === "widgets"
    ? asked
    : null;

const PAGE_ONLY = `
ui-frame-header, ui-frame-column, ui-frame-main footer[data-frame-region], dashboard-agent { display: none !important; }
body { min-width: 0 !important; }
ui-frame > div { grid-template-columns: minmax(0, 1fr) !important; grid-template-rows: minmax(0, 1fr) !important; }
ui-frame-main > div { grid-area: 1 / 1 / -1 / -1 !important; margin: 0 !important; min-width: 0 !important; grid-template-rows: minmax(0, 1fr) !important; }
ui-frame-main > div > div { grid-row: 1 / -1 !important; }
`;

if (open === "page" || open === "widgets") {
  const style = document.createElement("style");
  style.textContent = PAGE_ONLY;
  document.head.append(style);
}
const person =
  people.find((u) => wanted && (String(u.id).toLowerCase() === wanted || u.email.toLowerCase() === wanted)) ??
  people[0];

const pathOf = (route: string) => (route === "/" ? `${ROOT}/` : `${ROOT}${route}`);
const routeOf = () => {
  const path = decodeURI(location.pathname);
  const route = path.startsWith(ROOT) ? path.slice(ROOT.length) || "/" : path;
  return route.replace(/(.)\/$/, "$1") === BLANK_ROUTE ? BLANK_ROUTE : route;
};

const start = params.get("route");
const enter = () => {
  if (!start || !start.startsWith("/") || start === BLANK_ROUTE) return;
  history.replaceState(null, "", pathOf(start));
  window.dispatchEvent(new PopStateEvent("popstate"));
};

type Field = { name?: string; type?: string; fields?: Field[]; tabs?: { fields?: Field[] }[] };
type Collection = {
  slug: string;
  fields?: Field[];
  labels?: { plural?: unknown };
  admin?: { useAsTitle?: string; hidden?: unknown };
};
type Global = { slug: string; admin?: { hidden?: unknown } };

const shown = (c: { admin?: { hidden?: unknown } }) =>
  c.admin?.hidden !== true && typeof c.admin?.hidden !== "function";
const collections = () => (project.collections as unknown as Collection[]).filter(shown);
const globals = () => ((project.globals ?? []) as unknown as Global[]).filter(shown);

async function firstId(slug: string): Promise<string | null> {
  const response = await fetch(`${BASE}api/${slug}?limit=1&depth=0`).catch(() => null);
  const body = (await response?.json().catch(() => null)) as { docs?: { id?: string | number }[] } | null;
  const id = body?.docs?.[0]?.id;
  return typeof id === "string" || typeof id === "number" ? String(id) : null;
}

async function routes(): Promise<string[]> {
  await ready;
  const found = ["/"];
  for (const c of collections()) found.push(`/collections/${c.slug}`);
  for (const g of globals()) found.push(`/globals/${g.slug}`);
  for (const view of Object.values(project.admin?.components?.views ?? {}))
    if (view.path && !view.path.includes(":") && !view.path.startsWith("/explode")) found.push(view.path);
  for (const c of collections()) {
    const id = await firstId(c.slug);
    if (id !== null) found.push(`/collections/${c.slug}/${encodeURIComponent(id)}`);
  }
  return [...new Set(found)];
}

const SIMPLE = new Set(["text", "textarea", "email", "number", "select", "radio", "date", "checkbox", "relationship"]);

const leaves = (fields: Field[] = []): Field[] =>
  fields.flatMap((f) =>
    f.name ? [f] : f.fields ? leaves(f.fields) : f.tabs ? f.tabs.flatMap((t) => leaves(t.fields)) : [],
  );

async function widgets() {
  await ready;
  let chosen: Collection | undefined;
  let id: string | null = null;
  for (const c of collections()) {
    id = await firstId(c.slug);
    if (id !== null) {
      chosen = c;
      break;
    }
  }
  if (!chosen) return [];
  const slug = chosen.slug;
  const fields = leaves(chosen.fields).filter((f) => f.name && f.type && SIMPLE.has(f.type));
  const title = chosen.admin?.useAsTitle ?? fields[0]?.name ?? "id";
  const columns = [title, ...fields.map((f) => f.name!).filter((n) => n !== title)].slice(0, 5);
  const date = fields.find((f) => f.type === "date")?.name ?? "updatedAt";
  const choice = fields.find((f) => f.type === "select" || f.type === "radio")?.name;
  const plural = typeof chosen.labels?.plural === "string" ? chosen.labels.plural : slug;
  const global = globals()[0];
  return [
    { size: "s", metrics: { collection: slug, items: [{ label: plural, main: true }] } },
    { title: plural, size: "s", records: { collection: slug, columns: columns.slice(0, 3), layout: "list", limit: 5 } },
    {
      title: plural,
      size: "m",
      records: { collection: slug, columns: columns.slice(0, 4), layout: "entries", limit: 4 },
    },
    {
      title: plural,
      size: "m",
      records: { collection: slug, columns: [title, date], layout: "timeline", sort: `-${date}`, limit: 5 },
    },
    { title: plural, size: "m", breakdown: { collection: slug, by: date, bucket: "month", chart: "bars" } },
    ...(choice ? [{ title: plural, size: "m", breakdown: { collection: slug, by: choice, as: "ring" } }] : []),
    { title: plural, size: "l", records: { collection: slug, columns, limit: 6 } },
    { size: "l", collection: { collection: slug } },
    ...(id !== null ? [{ size: "l", document: { collection: slug, id } }] : []),
    ...(global ? [{ size: "l", global: { global: global.slug } }] : []),
  ];
}

type Board = HTMLElement & { board?: string; page?: unknown; user?: unknown; access?: unknown };

class ExplodeWidgets extends HTMLElement {
  #user: unknown;
  #access: unknown;

  get access() {
    return this.#access;
  }

  set access(value: unknown) {
    this.#access = value;
    const board = this.querySelector<Board>("app-widgets");
    if (board) board.access = value;
  }
  #drawn = false;

  connectedCallback() {
    this.setAttribute("aria-busy", "true");
    void this.#draw();
  }

  get user() {
    return this.#user;
  }

  set user(value: unknown) {
    this.#user = value;
    const board = this.querySelector<Board>("app-widgets");
    if (board) board.user = value;
  }

  async #draw() {
    if (this.#drawn) return;
    this.#drawn = true;
    const board = document.createElement("app-widgets") as Board;
    board.setAttribute("board", "explode-widgets");
    board.page = { widgets: await widgets() };
    board.user = this.#user;
    board.access = this.#access;
    this.replaceChildren(board);
    this.removeAttribute("aria-busy");
  }
}
if (!customElements.get("explode-widgets")) customElements.define("explode-widgets", ExplodeWidgets);

const blank: DashboardConfig = {
  ...project,
  admin: {
    ...project.admin,
    components: {
      ...project.admin?.components,
      views: {
        ...project.admin?.components?.views,
        "explode-blank": { path: `/${FRAME_PATH}`, Component: "explode-blank", meta: { title: "Blank" } },
      },
    },
  },
};

const auth = `${BASE}api/${userSlug}`;

async function signedIn(): Promise<string | null> {
  const response = await fetch(`${auth}/me`, { credentials: "same-origin" }).catch(() => null);
  if (!response?.ok) return null;
  const body = (await response.json().catch(() => null)) as { user?: { email?: unknown } | null } | null;
  const email = body?.user?.email;
  return typeof email === "string" ? email.toLowerCase() : null;
}

async function signIn() {
  await startMockBackend();
  if (!person) return;
  if ((await signedIn()) === person.email.toLowerCase()) return;
  await fetch(`${auth}/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ email: person.email, password: person.password }),
  });
}

const nextFrame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
const app = () => document.querySelector<App>("dashboard-app");

async function go(route: string) {
  const target = pathOf(route);
  if (decodeURI(location.pathname) === target || routeOf() === route) return;
  const shell = app();
  const before = shell?.route;
  history.pushState(null, "", target);
  window.dispatchEvent(new PopStateEvent("popstate"));
  while (shell && shell.route === before) await nextFrame();
  await shell?.updateComplete;
}

const ready = signIn().then(enter);

async function apply() {
  if (!open) return;
  let shell = document.querySelector<Shell>("ui-app-shell");
  while (!shell) {
    await nextFrame();
    shell = document.querySelector<Shell>("ui-app-shell");
  }
  await shell.updateComplete;
  const nav = open === "nav" || open === "both";
  const aside = open === "aside" || open === "both";
  if (shell.navOpen !== nav) await shell.toggleNav(nav);
  if (shell.asideOpen !== aside) await shell.toggleAside(aside);
}

const opening = ready.then(apply);

const moving = () =>
  document
    .getAnimations()
    .filter((a) => a.playState === "running" && a.effect?.getComputedTiming().endTime !== Infinity);

async function settle(): Promise<true> {
  await opening;
  for (;;) {
    while (!shellSettled()) await nextFrame();
    await nextFrame();
    await document.fonts.ready;
    await Promise.all(
      [...document.images].filter((i) => i.loading !== "lazy").map((i) => i.decode().catch(() => undefined)),
    );
    for (let running = moving(); running.length; running = moving()) {
      for (const animation of running) animation.finish();
      await nextFrame();
    }
    await nextFrame();
    await nextFrame();
    if (shellSettled()) return true;
  }
}

async function shot(route: string) {
  await go(route);
  await apply();
  await settle();
  return (await renderKey()) ?? OPAQUE;
}

window.explode = { ready, route: routeOf, go, settle, shot, routes };

import.meta.hot?.on("vite:beforeFullReload", () => {
  history.replaceState(null, "", `${BASE}${FRAME_PATH}/${frameSearch(routeOf(), wanted, open)}`);
});

void startDashboard({ config: blank, seedUsers: people, ready });
