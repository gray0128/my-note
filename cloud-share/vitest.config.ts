import { defineConfig } from "vitest/config";
import { cloudflareTest } from "@cloudflare/vitest-pool-workers";

export default defineConfig({
  test: {
    testTimeout: 15_000,
  },
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.test.jsonc" },
      miniflare: {
        bindings: {
          SHARE_PUBLISH_TOKEN: "test-share-publish-secret-token",
          ALLOW_TEST_HOOKS: "1",
        },
      },
    }),
  ],
});
