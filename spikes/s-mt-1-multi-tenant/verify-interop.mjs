#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = dirname(fileURLToPath(import.meta.url));
const rustManifest = join(dir, "rust-ed25519", "Cargo.toml");
const rustVectorsPath = join(dir, "vectors", "ed25519_recover_vectors.json");
const webcryptoVectorsPath = join(dir, "vectors", "webcrypto_generated.json");

function run(cmd, args, cwd = dir) {
  return execFileSync(cmd, args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    timeout: 120_000,
  });
}

console.log("[1/4] Running Rust ed25519-dalek unit tests & generating vectors...");
run("cargo", ["test", "--manifest-path", rustManifest]);
const genOut = run("cargo", [
  "run",
  "--release",
  "--manifest-path",
  rustManifest,
  "--",
  "--out",
  rustVectorsPath,
]);
process.stdout.write(genOut);

console.log("[2/4] Running Rust HKDF + Ed25519 sign/verify release benchmark...");
const rustBenchOut = run("cargo", ["run", "--release", "--manifest-path", rustManifest, "--", "--bench"]);
process.stdout.write(rustBenchOut);

console.log("[3/4] Running TypeScript check + real workerd Vitest suite...");
run("pnpm", ["typecheck"], dir);
const vitestOut = run("pnpm", ["test"], dir);
process.stdout.write(vitestOut);

let webcryptoVectors = null;
for (const line of vitestOut.split("\n")) {
  const trimmed = line.trim();
  if (!trimmed.startsWith("{") || !trimmed.includes('"ed25519_workerd_interop"')) continue;
  const parsed = JSON.parse(trimmed);
  webcryptoVectors = parsed.webcrypto_export_vectors;
}
if (!Array.isArray(webcryptoVectors) || webcryptoVectors.length === 0) {
  throw new Error("Failed to extract webcrypto_export_vectors from workerd test output");
}
writeFileSync(webcryptoVectorsPath, `${JSON.stringify(webcryptoVectors, null, 2)}\n`);

console.log("[4/4] Verifying workerd WebCrypto Ed25519 signatures in Rust ed25519-dalek (verify_strict)...");
const revOut = run("cargo", [
  "run",
  "--release",
  "--manifest-path",
  rustManifest,
  "--",
  "--verify-webcrypto",
  webcryptoVectorsPath,
]);
process.stdout.write(revOut);
console.log("S-MT-1 bidirectional verification ALL PASS.");
