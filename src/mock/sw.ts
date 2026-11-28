import config, { seedModules, views } from "virtual:mock-backend";
import { ViewApi } from "saastemlycrm-design-system/payload";
import { Engine } from "./runtime/engine.ts";
import { RestApi } from "./runtime/rest.ts";
import { seedsFromGlob } from "./runtime/seed.ts";
import { IndexedDbStore } from "./runtime/store.ts";
import { apiRoute, hostFor, serve } from "./sw-shell.ts";

const engine = new Engine(config, new IndexedDbStore(), { apiRoute });
const api = new RestApi(engine, seedsFromGlob(seedModules));
const users = config.admin?.user ?? config.collections.find((c) => c.auth)?.slug ?? "users";

serve((request, clientId) => {
  const host = clientId ? hostFor(clientId) : undefined;
  return new ViewApi(views, (r) => api.handle(r, host), { apiRoute, users }).handle(request);
});
