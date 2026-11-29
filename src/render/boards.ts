import type { ExplodeFrame } from "../explode/pages.ts";
import { componentOf } from "saastemlycrm-design-system/src/lib/dashboard/project.ts";

type Field = { name?: string; type?: string; fields?: Field[]; tabs?: { fields?: Field[] }[] };
type Collection = {
  slug: string;
  fields?: Field[];
  labels?: { plural?: unknown };
  admin?: { useAsTitle?: string; hidden?: unknown; components?: { views?: Record<string, unknown> } };
};
type Global = { slug: string; admin?: { hidden?: unknown } };
type View = { path?: string; Component?: unknown };
export type Project = {
  collections: unknown[];
  globals?: unknown[];
  admin?: { components?: { views?: Record<string, View> } };
};
export type FirstId = (slug: string) => string | null;
export type Source = { key: string; page: unknown; slug?: string; docId?: string };

const shown = (c: { admin?: { hidden?: unknown } }) =>
  c.admin?.hidden !== true && typeof c.admin?.hidden !== "function";
const collectionsOf = (project: Project) => (project.collections as Collection[]).filter(shown);
const globalsOf = (project: Project) => ((project.globals ?? []) as Global[]).filter(shown);

const SHEET_WIDTHS = [320, 424, 635];
const SHEETS = "Sheets and menus";
const PICKERS = [
  { kind: "background", title: "Background picker", width: 1080 },
  { kind: "scheme", title: "Theme picker", width: 1080 },
  { kind: "language", title: "Language picker", width: 1080 },
  { kind: "all", title: "Appearance menu", width: 424 },
];
const RECORD_WIDTHS = [1080, 424];
const quoted = (value: string) => `"${value.replace(/["\\]/g, "\\$&")}"`;
const labelOf = (c: Collection) => {
  const singular = (c.labels as { singular?: unknown } | undefined)?.singular;
  return typeof singular === "string" ? singular : c.slug;
};

export function overlayFrames(project: Project, firstId: FirstId, blank: string): ExplodeFrame[] {
  const sheets = (["nav", "aside"] as const).flatMap((side) =>
    SHEET_WIDTHS.map((width) => ({
      id: `sheet-${side}-${width}x640`,
      route: blank,
      width,
      height: 640,
      open: side,
      group: SHEETS,
      row: `sheet-${side}`,
      title: side === "nav" ? "Left sidebar sheet" : "Right sidebar sheet",
    })),
  );
  const pickers = PICKERS.map(({ kind, title, width }) => ({
    id: `picker-${kind}-${width}x640`,
    route: blank,
    width,
    height: 640,
    open: "none" as const,
    steps: [`ui-appearance[kind="${kind}"] [data-trigger]`],
    group: SHEETS,
    row: "pickers",
    title,
  }));
  const records = RECORD_WIDTHS.flatMap((width) =>
    collectionsOf(project).flatMap((c) => {
      if (firstId(c.slug) === null) return [];
      return [
        {
          id: `record-${c.slug}-${width}x640`,
          route: `/collections/${c.slug}`,
          width,
          height: 640,
          open: "none" as const,
          steps: [`a[href*=${quoted(`/collections/${c.slug}/`)}]:not([href$="/create"])`],
          group: SHEETS,
          row: `records-${width}`,
          title: `${labelOf(c)} record sheet`,
        },
      ];
    }),
  );
  return [...sheets, ...pickers, ...records];
}

export function routesOf(project: Project, firstId: FirstId, hidden: string) {
  const found = ["/"];
  for (const c of collectionsOf(project)) found.push(`/collections/${c.slug}`);
  for (const g of globalsOf(project)) found.push(`/globals/${g.slug}`);
  for (const view of Object.values(project.admin?.components?.views ?? {}))
    if (view.path && !view.path.includes(":") && !view.path.startsWith(hidden)) found.push(view.path);
  for (const c of collectionsOf(project)) {
    const id = firstId(c.slug);
    if (id !== null) found.push(`/collections/${c.slug}/${encodeURIComponent(id)}`);
  }
  return [...new Set(found)];
}

const SIMPLE = new Set(["text", "textarea", "email", "number", "select", "radio", "date", "checkbox", "relationship"]);

const leaves = (fields: Field[] = []): Field[] =>
  fields.flatMap((f) =>
    f.name ? [f] : f.fields ? leaves(f.fields) : f.tabs ? f.tabs.flatMap((t) => leaves(t.fields)) : [],
  );

const pageOf = (component: unknown) => {
  const c = componentOf(component);
  return c?.tag === "app-widgets" ? c.props.page : undefined;
};

export function sourcesOf(project: Project, firstId: FirstId, hidden: string): Source[] {
  const found: Source[] = [];
  for (const [key, view] of Object.entries(project.admin?.components?.views ?? {})) {
    const page = pageOf(view.Component);
    if (page && !view.path?.startsWith(hidden)) found.push({ key, page });
  }
  for (const c of project.collections as Collection[]) {
    const views = c.admin?.components?.views ?? {};
    const tabs = Object.entries(views).flatMap(([name, v]) =>
      name === "edit" && v && typeof v === "object"
        ? Object.entries(v as Record<string, { Component?: unknown }>).map(
            ([tab, t]) => [`${name}.${tab}`, t?.Component] as const,
          )
        : [[name, (v as { Component?: unknown } | undefined)?.Component] as const],
    );
    const pages = tabs.flatMap(([name, component]) => {
      const page = pageOf(component);
      return page ? [{ name, page }] : [];
    });
    if (!pages.length) continue;
    const docId = firstId(c.slug) ?? undefined;
    for (const { name, page } of pages) found.push({ key: `${c.slug}.${name}`, page, slug: c.slug, docId });
  }
  return found.length ? found : [{ key: "generated", page: { widgets: generated(project, firstId) } }];
}

function generated(project: Project, firstId: FirstId) {
  const chosen = collectionsOf(project).find((c) => firstId(c.slug) !== null);
  if (!chosen) return [];
  const slug = chosen.slug;
  const fields = leaves(chosen.fields).filter((f) => f.name && f.type && SIMPLE.has(f.type));
  const title = chosen.admin?.useAsTitle ?? fields[0]?.name ?? "id";
  const columns = [title, ...fields.map((f) => f.name!).filter((n) => n !== title)].slice(0, 5);
  const date = fields.find((f) => f.type === "date")?.name ?? "updatedAt";
  const choice = fields.find((f) => f.type === "select" || f.type === "radio")?.name;
  const plural = typeof chosen.labels?.plural === "string" ? chosen.labels.plural : slug;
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
  ];
}

type Viewer = HTMLElement & { user?: unknown; access?: unknown };
type Board = Viewer & { board?: string; page?: unknown; slug?: string; docId?: string };

export function defineBlank(widgets: () => Source[] | null) {
  class RenderBlank extends HTMLElement {
    #user: unknown;
    #access: unknown;

    #inner() {
      return [...this.querySelectorAll<Viewer>("app-widgets")];
    }

    get user() {
      return this.#user;
    }

    set user(value: unknown) {
      this.#user = value;
      for (const inner of this.#inner()) inner.user = value;
    }

    get access() {
      return this.#access;
    }

    set access(value: unknown) {
      this.#access = value;
      for (const inner of this.#inner()) inner.access = value;
    }

    connectedCallback() {
      const sources = widgets();
      if (!sources || this.firstElementChild) return;
      this.replaceChildren(
        ...sources.map((source) => {
          const board = document.createElement("app-widgets") as Board;
          board.setAttribute("board", `render-${source.key}`);
          board.page = source.page;
          if (source.slug) board.slug = source.slug;
          if (source.docId) board.docId = source.docId;
          board.user = this.#user;
          board.access = this.#access;
          return board;
        }),
      );
    }
  }
  if (!customElements.get("render-blank")) customElements.define("render-blank", RenderBlank);
}
