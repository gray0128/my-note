import { defineConfig } from "vitest/config";
import { cloudflareTest } from "@cloudflare/vitest-pool-workers";

export default defineConfig({
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.jsonc" },
      miniflare: {
        bindings: {
          SPACE_MASTER_SECRET: "s-mt-1-master-secret-32bytes-minimum-key!!",
          ALLOW_TEST_HOOKS: "1",
        },
      },
    }),
  ],
});
