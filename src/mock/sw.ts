import config, { seedModules, views } from "virtual:mock-backend";
import { ViewApi } from "saastemlycrm-design-system/payload";
import { Engine } from "./runtime/engine.ts";
import { RestApi } from "./runtime/rest.ts";
import { seedsFromGlob } from "./runtime/seed.ts";
import { IndexedDbStore } from "./runtime/store.ts";
import { apiRoute, hostFor, serve } from "./sw-shell.ts";

// Projects published side by side on one origin (github.io/<project>/) each get their own database.
const scope = new URL((self as unknown as { registration: { scope: string } }).registration.scope).pathname;
const store = new IndexedDbStore(scope === "/" ? undefined : `shippy-mock-backend${scope.replace(/\/$/, "")}`);
const engine = new Engine(config, store, { apiRoute });
const api = new RestApi(engine, seedsFromGlob(seedModules));
const users = config.admin?.user ?? config.collections.find((c) => c.auth)?.slug ?? "users";

serve((request, clientId) => {
  const host = hostFor(clientId);
  return new ViewApi(views, (r) => api.handle(r, host), { apiRoute, users }).handle(request);
});
