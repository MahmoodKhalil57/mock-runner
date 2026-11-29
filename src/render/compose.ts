import dashboardConfig from "virtual:mock-dashboard";
import { seedModules } from "virtual:mock-backend";
import { localizeConfig } from "saastemlycrm-design-system/src/lib/i18n/index.ts";
import { createDashboardStores } from "saastemlycrm-design-system/src/lib/stores/index.ts";
import { memoryData } from "saastemlycrm-design-system/src/lib/dashboard/memory.ts";
import { memoryPlace } from "saastemlycrm-design-system/src/lib/dashboard/address.ts";
import { createProject } from "saastemlycrm-design-system/src/lib/dashboard/project.ts";
import type { Dashboard } from "saastemlycrm-design-system/src/lib/dashboard/context.ts";
import "saastemlycrm-design-system/src/components/dashboard/dashboard-provider.ts";
import * as builtIn from "saastemlycrm-design-system/src/lib/agent/built-in-ai.ts";
import * as codex from "saastemlycrm-design-system/src/lib/agent/codex.ts";
import * as identity from "saastemlycrm-design-system/src/lib/agent/identity.ts";
import * as polyfill from "saastemlycrm-design-system/src/lib/agent/ai-polyfill.ts";
import * as webmcp from "saastemlycrm-design-system/src/lib/agent/webmcp.ts";
import { seedsFromGlob } from "../mock/runtime/seed.ts";

type Doc = Record<string, unknown> & { id: string };

const allowed = { permission: true };

export async function compose(route: string) {
  const config = localizeConfig(dashboardConfig);
  const seeds = seedsFromGlob(seedModules);
  const users = config.admin?.user ?? config.collections.find((c) => c.auth)?.slug ?? "users";
  const person = (seeds.collections[users] ?? [])[0] as Doc | undefined;
  const place = memoryPlace();
  place.go(route, true);
  const project = createProject({ config });
  const dashboard: Dashboard = {
    project,
    site: {
      branding: { name: "Preview", icon: "grid", backgrounds: [] },
      assistant: {
        name: "Assistant",
        business: "",
        ask: "/ask",
        roleNotes: [],
        suggestions: [],
        businessKeywords: [],
        examples: [],
      },
      tours: () => Promise.resolve([]),
      guide: () => Promise.resolve([]),
    },
    data: memoryData({
      docs: seeds.collections as Record<string, Doc[]>,
      globals: seeds.globals,
      user: person ? { ...person, collection: users } : null,
      access: {
        canAccessAdmin: true,
        collections: Object.fromEntries(
          config.collections.map((c) => [c.slug, { create: allowed, read: allowed, update: allowed, delete: allowed }]),
        ),
        globals: Object.fromEntries((config.globals ?? []).map((g) => [g.slug, { read: allowed, update: allowed }])),
      },
    }),
    stores: createDashboardStores({ persist: false }),
    ai: { builtIn, codex, identity, polyfill, webmcp },
    address: () => place.address(),
    navigate: (to, replace = false) => {
      place.go(project.withBase(to), replace);
      window.dispatchEvent(new PopStateEvent("popstate"));
    },
    back: () => place.back(),
    notify: () => undefined,
  } as Dashboard;
  await import("saastemlycrm-design-system/src/components/shell/app.ts");
  const provider = document.createElement("dashboard-provider") as HTMLElement & { dashboard?: Dashboard };
  provider.dashboard = dashboard;
  provider.append(document.createElement("dashboard-app"));
  document.body.replaceChildren(provider);
  return provider;
}
