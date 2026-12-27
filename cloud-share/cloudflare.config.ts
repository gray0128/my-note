import { bindings, defineConfig, defineWorker, exports } from "cf/config";

const customDomain = process.env.SHARE_CUSTOM_DOMAIN?.trim();

const worker = defineWorker({
  name: "mynote-share",
  entrypoint: "./src/index.ts",
  compatibilityDate: "2026-12-27",
  previewUrls: false,
  domains: customDomain ? [customDomain] : [],
  observability: {
    enabled: true,
    logs: { enabled: true },
    traces: { enabled: true },
  },
  exports: {
    ShareLedgerDO: exports.durableObject({ storage: "sqlite" }),
  },
  env: {
    SHARE_LEDGER: bindings.durableObject({
      worker: "mynote-share",
      exportName: "ShareLedgerDO",
    }),
    SHARE_BUCKET: bindings.r2({
      name: "mynote-shares",
    }),
    SHARE_PUBLISH_TOKEN: bindings.secret(),
    SHARE_STORAGE_BACKEND: bindings.text("cf_r2"),
    S3_PATH_STYLE: bindings.text("1"),
    S3_KEY_PREFIX: bindings.text(""),
  },
});

export default defineConfig({ worker });
