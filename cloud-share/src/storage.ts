// Plane 3: Pluggable private BlobStore abstraction (`cf_r2` native binding + `s3` SigV4).
// Backing buckets stay 100% private (no public ACLs or CORS required).

import { Env, ShareHttpError, StorageBackendId, sha256Hex } from "./types";

export interface BlobStore {
  readonly backendId: StorageBackendId;
  put(objectKey: string, body: Uint8Array, contentType: string): Promise<void>;
  get(objectKey: string): Promise<Uint8Array | null>;
  delete(objectKey: string): Promise<void>;
}

export function canonicalObjectKey(shareId: string, prefix = ""): string {
  const cleanPrefix = prefix.trim().replace(/^\/+|\/+$/g, "");
  return cleanPrefix ? `${cleanPrefix}/shares/blobs/${shareId}.bin` : `shares/blobs/${shareId}.bin`;
}

export class R2BlobStore implements BlobStore {
  readonly backendId: StorageBackendId = "cf_r2";

  constructor(private readonly bucket: R2Bucket) {}

  async put(objectKey: string, body: Uint8Array, contentType: string): Promise<void> {
    await this.bucket.put(objectKey, body, {
      httpMetadata: {
        contentType,
        cacheControl: "no-store, no-cache, max-age=0, must-revalidate",
      },
    });
  }

  async get(objectKey: string): Promise<Uint8Array | null> {
    const obj = await this.bucket.get(objectKey);
    if (!obj) return null;
    return new Uint8Array(await obj.arrayBuffer());
  }

  async delete(objectKey: string): Promise<void> {
    await this.bucket.delete(objectKey);
  }
}

export interface S3SigV4Config {
  endpoint: string;
  bucket: string;
  region: string;
  accessKeyId: string;
  secretAccessKey: string;
  pathStyle?: boolean;
  fetchImpl?: typeof fetch;
}

function encodeRfc3986(seg: string): string {
  return encodeURIComponent(seg).replace(/[!'()*]/g, (ch) => `%${ch.charCodeAt(0).toString(16).toUpperCase()}`);
}

function encodeCanonicalPath(pathname: string): string {
  return pathname
    .split("/")
    .map((s) => encodeRfc3986(s))
    .join("/");
}

function formatAmzDate(now: Date): { amzDate: string; dateStamp: string } {
  const y = now.getUTCFullYear().toString().padStart(4, "0");
  const m = (now.getUTCMonth() + 1).toString().padStart(2, "0");
  const d = now.getUTCDate().toString().padStart(2, "0");
  const hh = now.getUTCHours().toString().padStart(2, "0");
  const mm = now.getUTCMinutes().toString().padStart(2, "0");
  const ss = now.getUTCSeconds().toString().padStart(2, "0");
  const dateStamp = `${y}${m}${d}`;
  return { amzDate: `${dateStamp}T${hh}${mm}${ss}Z`, dateStamp };
}

async function hmacSha256(key: Uint8Array, data: string): Promise<Uint8Array> {
  const cryptoKey = await crypto.subtle.importKey(
    "raw",
    key,
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const sig = await crypto.subtle.sign("HMAC", cryptoKey, new TextEncoder().encode(data));
  return new Uint8Array(sig);
}

function toHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export class S3SigV4BlobStore implements BlobStore {
  readonly backendId: StorageBackendId = "s3";
  private readonly endpointUrl: URL;
  private readonly pathStyle: boolean;
  private readonly fetchImpl: typeof fetch;

  constructor(private readonly cfg: S3SigV4Config) {
    this.endpointUrl = new URL(cfg.endpoint.trim());
    if (this.endpointUrl.protocol !== "https:" && this.endpointUrl.hostname !== "localhost" && this.endpointUrl.hostname !== "127.0.0.1") {
      throw new ShareHttpError(500, "S3_INVALID_CONFIG", "S3_ENDPOINT must use HTTPS");
    }
    this.pathStyle = cfg.pathStyle ?? true;
    this.fetchImpl = cfg.fetchImpl ?? fetch;
  }

  private buildObjectUrl(objectKey: string): URL {
    const cleanKey = objectKey.replace(/^\/+/, "");
    const u = new URL(this.endpointUrl.toString());
    const basePath = u.pathname.replace(/\/+$/, "");
    if (this.pathStyle) {
      u.pathname = `${basePath}/${encodeURIComponent(this.cfg.bucket)}/${encodeCanonicalPath(cleanKey)}`;
    } else {
      u.hostname = `${this.cfg.bucket}.${u.hostname}`;
      u.pathname = `${basePath}/${encodeCanonicalPath(cleanKey)}`;
    }
    u.search = "";
    u.hash = "";
    return u;
  }

  private async signedHeaders(
    method: "PUT" | "GET" | "DELETE",
    url: URL,
    payload: Uint8Array,
    extra: Record<string, string> = {},
  ): Promise<Headers> {
    const { amzDate, dateStamp } = formatAmzDate(new Date());
    const payloadHash = await sha256Hex(payload);
    const canonicalMap: Record<string, string> = {
      host: url.host,
      "x-amz-content-sha256": payloadHash,
      "x-amz-date": amzDate,
    };
    for (const [k, v] of Object.entries(extra)) {
      canonicalMap[k.toLowerCase()] = v.trim().replace(/\s+/g, " ");
    }
    const headerNames = Object.keys(canonicalMap).sort();
    const canonicalHeaders = headerNames.map((k) => `${k}:${canonicalMap[k]}\n`).join("");
    const signedHeaderList = headerNames.join(";");
    const canonicalRequest = [
      method,
      url.pathname || "/",
      "",
      canonicalHeaders,
      signedHeaderList,
      payloadHash,
    ].join("\n");

    const credentialScope = `${dateStamp}/${this.cfg.region}/s3/aws4_request`;
    const stringToSign = [
      "AWS4-HMAC-SHA256",
      amzDate,
      credentialScope,
      await sha256Hex(canonicalRequest),
    ].join("\n");

    const enc = new TextEncoder();
    const kDate = await hmacSha256(enc.encode(`AWS4${this.cfg.secretAccessKey}`), dateStamp);
    const kRegion = await hmacSha256(kDate, this.cfg.region);
    const kService = await hmacSha256(kRegion, "s3");
    const kSigning = await hmacSha256(kService, "aws4_request");
    const signature = toHex(await hmacSha256(kSigning, stringToSign));

    const headers = new Headers();
    for (const [k, v] of Object.entries(canonicalMap)) {
      if (k !== "host") headers.set(k, v);
    }
    headers.set(
      "authorization",
      `AWS4-HMAC-SHA256 Credential=${this.cfg.accessKeyId}/${credentialScope}, SignedHeaders=${signedHeaderList}, Signature=${signature}`,
    );
    return headers;
  }

  async put(objectKey: string, body: Uint8Array, contentType: string): Promise<void> {
    const url = this.buildObjectUrl(objectKey);
    const headers = await this.signedHeaders("PUT", url, body, {
      "content-type": contentType,
      "cache-control": "no-store, no-cache, max-age=0, must-revalidate",
    });
    const resp = await this.fetchImpl(url.toString(), {
      method: "PUT",
      headers,
      body,
      redirect: "manual",
    });
    if (!resp.ok) {
      throw new ShareHttpError(502, "STORAGE_PUT_FAILED", `S3 PUT failed with HTTP ${resp.status}`);
    }
  }

  async get(objectKey: string): Promise<Uint8Array | null> {
    const url = this.buildObjectUrl(objectKey);
    const headers = await this.signedHeaders("GET", url, new Uint8Array(0));
    const resp = await this.fetchImpl(url.toString(), {
      method: "GET",
      headers,
      redirect: "manual",
    });
    if (resp.status === 404) return null;
    if (!resp.ok) {
      throw new ShareHttpError(502, "STORAGE_GET_FAILED", `S3 GET failed with HTTP ${resp.status}`);
    }
    return new Uint8Array(await resp.arrayBuffer());
  }

  async delete(objectKey: string): Promise<void> {
    const url = this.buildObjectUrl(objectKey);
    const headers = await this.signedHeaders("DELETE", url, new Uint8Array(0));
    const resp = await this.fetchImpl(url.toString(), {
      method: "DELETE",
      headers,
      redirect: "manual",
    });
    if (resp.status === 404) return;
    if (!resp.ok) {
      throw new ShareHttpError(502, "STORAGE_DELETE_FAILED", `S3 DELETE failed with HTTP ${resp.status}`);
    }
  }
}

export function buildS3StoreFromEnv(env: Env, fetchImpl?: typeof fetch): S3SigV4BlobStore | null {
  const endpoint = env.S3_ENDPOINT?.trim();
  const bucket = env.S3_BUCKET?.trim();
  const region = env.S3_REGION?.trim() || "auto";
  const accessKeyId = env.S3_ACCESS_KEY_ID?.trim();
  const secretAccessKey = env.S3_SECRET_ACCESS_KEY?.trim();
  if (!endpoint || !bucket || !accessKeyId || !secretAccessKey) return null;
  const pathStyle = (env.S3_PATH_STYLE ?? "1").trim() !== "0";
  return new S3SigV4BlobStore({
    endpoint,
    bucket,
    region,
    accessKeyId,
    secretAccessKey,
    pathStyle,
    fetchImpl,
  });
}

export class StorageRegistry {
  private readonly stores = new Map<StorageBackendId, BlobStore>();
  readonly defaultBackend: StorageBackendId;
  readonly s3Prefix: string;

  constructor(env: Env, s3FetchImpl?: typeof fetch) {
    if (env.SHARE_BUCKET) {
      this.stores.set("cf_r2", new R2BlobStore(env.SHARE_BUCKET));
    }
    const s3 = buildS3StoreFromEnv(env, s3FetchImpl);
    if (s3) {
      this.stores.set("s3", s3);
    }
    this.s3Prefix = env.S3_KEY_PREFIX ?? "";
    const configured = (env.SHARE_STORAGE_BACKEND ?? "cf_r2").trim().toLowerCase();
    if (configured === "s3" && this.stores.has("s3")) {
      this.defaultBackend = "s3";
    } else if (this.stores.has("cf_r2")) {
      this.defaultBackend = "cf_r2";
    } else if (this.stores.has("s3")) {
      this.defaultBackend = "s3";
    } else {
      throw new ShareHttpError(500, "NO_STORAGE_BACKEND", "neither SHARE_BUCKET (R2) nor S3 secrets are configured");
    }
  }

  availableBackends(): StorageBackendId[] {
    return Array.from(this.stores.keys());
  }

  resolve(requested?: StorageBackendId): BlobStore {
    const id = requested ?? this.defaultBackend;
    const store = this.stores.get(id);
    if (!store) {
      throw new ShareHttpError(
        400,
        "STORAGE_BACKEND_UNAVAILABLE",
        `storage backend '${id}' is not configured on this Cloudflare Share Worker`,
      );
    }
    return store;
  }

  objectKeyFor(backendId: StorageBackendId, shareId: string): string {
    return canonicalObjectKey(shareId, backendId === "s3" ? this.s3Prefix : "");
  }
}
