declare module "virtual:mock-backend" {
  const config: import("./types.ts").BackendConfig;
  export default config;
  export const seedModules: Record<string, unknown>;
  export const views: import("saastemlycrm-design-system/payload").ViewEndpoint[];
  export const users: string;
}
