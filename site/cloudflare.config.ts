import { bindings, defineConfig } from "cf/config";

export default defineConfig(({ mode }) => ({
  worker: {
    name: "iasis",
    compatibilityDate: "2026-12-01",
    entrypoint: "@tanstack/react-start/server-entry",
    cache: {
      enabled: true,
    },
    observability: {
      enabled: true,
    },
    domains: ["iasis.tools"],
    env: {
      WAITLIST: bindings.d1({
        name: "iasis-waitlist",
        id:
          mode === "development" || mode === "preview"
            ? "00000000-0000-4000-8000-000000000001"
            : undefined,
      }),
    },
  },
}));
