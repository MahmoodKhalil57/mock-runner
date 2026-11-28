import { views, users } from "virtual:mock-backend";
import { ViewApi } from "saastemlycrm-design-system/payload";
import { apiRoute, serve } from "./sw-shell.ts";

const api = new ViewApi(views, (request) => fetch(request), { apiRoute, users });

serve((request) => api.handle(request));
