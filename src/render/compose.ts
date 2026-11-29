import dashboardConfig from "virtual:mock-dashboard";
import backendConfig, { seedModules, views } from "virtual:mock-backend";
import { ViewApi } from "saastemlycrm-design-system/payload";
import { dashboardOf } from "saastemlycrm-design-system/src/app/index.ts";
import { API_ROUTE, DASHBOARD_ROUTE, setReauth, api } from "saastemlycrm-design-system/src/lib/api/client.ts";
import { dir, locale, localizeConfig } from "saastemlycrm-design-system/src/lib/i18n/index.ts";
import { memoryPlace } from "saastemlycrm-design-system/src/lib/dashboard/address.ts";
import { resetSite } from "saastemlycrm-design-system/src/app/site.ts";
import { Engine } from "../mock/runtime/engine.ts";
import { RestApi } from "../mock/runtime/rest.ts";
import { MemoryStore } from "../mock/runtime/store.ts";
import { seedsFromGlob } from "../mock/runtime/seed.ts";
import {
  BLANK_ROUTE,
  defaultFrames,
  layout,
  paneFrames,
  type ExplodeFrame,
  type Open,
  type PlacedFrame,
} from "../explode/pages.ts";
import { defineBlank, overlayFrames, routesOf, sourcesOf, type Project, type Source } from "./boards.ts";

type Doc = Record<string, unknown> & { id: string };
type Person = { id: string; email: string; password: string };
type Shell = HTMLElement & {
  updateComplete?: Promise<unknown>;
  navOpen: boolean;
  asideOpen: boolean;
  toggleNav(open?: boolean): Promise<unknown>;
  toggleAside(open?: boolean): Promise<unknown>;
};

const PAGE_ONLY = `
ui-frame-header, ui-frame-column, ui-frame-main footer[data-frame-region], dashboard-agent { display: none !important; }
body { min-width: 0 !important; }
ui-frame > div { grid-template-columns: minmax(0, 1fr) !important; grid-template-rows: minmax(0, 1fr) !important; }
ui-frame-main > div { grid-area: 1 / 1 / -1 / -1 !important; margin: 0 !important; min-width: 0 !important; grid-template-rows: minmax(0, 1fr) !important; }
ui-frame-main > div > div { grid-row: 1 / -1 !important; }
`;
const STILL = `*, *::before, *::after { transition: none !important; animation: none !important; }
[data-popover-open], dialog[data-modal] { position: fixed !important; z-index: 2147483647 !important; }
[data-backdrop] { z-index: 2147483646 !important; }`;

const config = localizeConfig(dashboardConfig);
const seeds = seedsFromGlob(seedModules);
const users = backendConfig.admin?.user ?? backendConfig.collections.find((c) => c.auth)?.slug ?? "users";
const people = ((seeds.collections[users] ?? []) as Partial<Person>[]).filter(
  (u): u is Person => typeof u.email === "string" && typeof u.password === "string" && !!u.password,
);
const firstId = (slug: string) => {
  const id = (seeds.collections[slug] as Doc[] | undefined)?.[0]?.id;
  return typeof id === "string" || typeof id === "number" ? String(id) : null;
};
const project = config as unknown as Project;
let widgets: Source[] | null = null;
defineBlank(() => widgets);

const blank = {
  ...config,
  admin: {
    ...config.admin,
    components: {
      ...config.admin?.components,
      views: {
        ...config.admin?.components?.views,
        "render-blank": { path: BLANK_ROUTE, Component: "render-blank", meta: { title: "Blank" } },
      },
    },
  },
} as typeof config;

const host = () => Promise.resolve(null);
let backend: ViewApi | null = null;
const passThrough = globalThis.fetch.bind(globalThis);
const routed: typeof fetch = (input, init) => {
  const request = input instanceof Request ? input : new Request(new URL(String(input), location.href), init);
  if (backend && new URL(request.url).origin === location.origin) return backend.handle(request);
  return passThrough(input, init);
};
globalThis.fetch = routed;
window.fetch = routed;

const extraFrames = (): ExplodeFrame[] =>
  (process.env.RENDER_EXTRA ?? "")
    .split(",")
    .filter(Boolean)
    .map((spec) => {
      const [route = "/", size = "1080x640", open] = spec.split("@");
      const [width, height] = size.split("x").map(Number) as [number, number];
      return {
        id: `extra-${route.replace(/[^a-z0-9]+/gi, "-")}-${size}${open ? `-${open}` : ""}`,
        route,
        width,
        height,
        ...(open ? { open: open as Open } : {}),
        group: "Extra",
        row: "extra",
        title: route,
      };
    });

export function frames(): PlacedFrame[] {
  return layout([
    ...extraFrames(),
    ...defaultFrames(),
    ...overlayFrames(project, firstId, BLANK_ROUTE),
    ...paneFrames(routesOf(project, firstId, BLANK_ROUTE)),
  ]);
}

export async function compose(route: string, open?: Open) {
  const engine = new Engine(backendConfig, new MemoryStore(), { apiRoute: API_ROUTE });
  const rest = new RestApi(engine, seeds);
  backend = new ViewApi(views, (r) => rest.handle(r, host), { apiRoute: API_ROUTE, users });
  const person = people[0];
  setReauth(person ? () => api.login(users, person.email, person.password) : undefined);
  if (person) await api.login(users, person.email, person.password).catch(() => undefined);
  resetSite();
  widgets = open === "widgets" ? sourcesOf(project, firstId, BLANK_ROUTE) : null;
  const place = memoryPlace();
  place.go(`${DASHBOARD_ROUTE}${route === "/" ? "/" : route}`, true);
  document.documentElement.lang = locale();
  document.documentElement.dir = dir();
  document.documentElement.dataset.glass = "refract";
  const dashboard = dashboardOf({ config: blank, seedUsers: people, autoSignIn: person, place });
  await import("saastemlycrm-design-system/src/components/shell/app.ts");
  for (const s of document.head.querySelectorAll("style[data-render]")) s.remove();
  const style = document.createElement("style");
  style.setAttribute("data-render", "");
  style.textContent = STILL + (open === "page" || open === "widgets" ? PAGE_ONLY : "");
  document.head.append(style);
  const provider = document.createElement("dashboard-provider") as HTMLElement & { dashboard?: unknown };
  provider.dashboard = dashboard;
  provider.append(document.createElement("dashboard-app"));
  document.body.replaceChildren(provider);
  return provider;
}

export async function openSides(open?: Open) {
  if (open !== "nav" && open !== "aside" && open !== "both" && open !== "none") return false;
  const shell = document.querySelector<Shell>("ui-app-shell");
  if (!shell) return false;
  await shell.updateComplete;
  const nav = open === "nav" || open === "both";
  const aside = open === "aside" || open === "both";
  const toggles: Promise<unknown>[] = [];
  if (shell.navOpen !== nav) toggles.push(shell.toggleNav(nav));
  if (shell.asideOpen !== aside) toggles.push(shell.toggleAside(aside));
  void Promise.allSettled(toggles);
  return true;
}
