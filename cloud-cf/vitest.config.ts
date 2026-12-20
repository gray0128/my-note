import { defineConfig } from "vitest/config";
import { cloudflareTest } from "@cloudflare/vitest-pool-workers";

export default defineConfig({
  test: {
    testTimeout: 15_000,
  },
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.jsonc" },
      miniflare: {
        bindings: {
          BOOTSTRAP_TOKEN: "test-bootstrap-secret-token",
          SPACE_MASTER_SECRET: "test-space-master-secret-for-workerd-m6-3-32b!",
          ALLOW_TEST_HOOKS: "1",
        },
      },
    }),
  ],
});
