import { describe, expect, it } from "vitest";
import { S3SigV4BlobStore, canonicalObjectKey } from "../src/storage";

describe("cloud-share Plane 3 S3SigV4BlobStore", () => {
  it("signs PUT/GET/DELETE with AWS4-HMAC-SHA256, redirect=manual, and handles 404 cleanly", async () => {
    const objects = new Map<string, Uint8Array>();
    const calls: { method: string; url: string; auth: string; sha: string; redirect: string | undefined }[] = [];

    const mockFetch: typeof fetch = async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      const headers = new Headers(init?.headers);
      calls.push({
        method,
        url,
        auth: headers.get("authorization") ?? "",
        sha: headers.get("x-amz-content-sha256") ?? "",
        redirect: init?.redirect,
      });

      if (method === "PUT") {
        const body = init?.body as Uint8Array;
        objects.set(url, new Uint8Array(body));
        return new Response(null, { status: 200 });
      }
      if (method === "GET") {
        const hit = objects.get(url);
        if (!hit) return new Response("NotFound", { status: 404 });
        return new Response(hit, { status: 200 });
      }
      if (method === "DELETE") {
        if (!objects.has(url)) return new Response("NotFound", { status: 404 });
        objects.delete(url);
        return new Response(null, { status: 204 });
      }
      return new Response("MethodNotAllowed", { status: 405 });
    };

    const store = new S3SigV4BlobStore({
      endpoint: "https://s3.example.test",
      bucket: "private-share-bucket",
      region: "us-east-1",
      accessKeyId: "AKIAEXAMPLE123",
      secretAccessKey: "SECRETEXAMPLE456",
      pathStyle: true,
      fetchImpl: mockFetch,
    });

    const key = canonicalObjectKey("01JSHARES3TEST000000000001", "mynote");
    expect(key).toBe("mynote/shares/blobs/01JSHARES3TEST000000000001.bin");

    const payload = new TextEncoder().encode("encrypted-payload-bytes");
    await store.put(key, payload, "application/octet-stream");
    const got = await store.get(key);
    expect(got).toEqual(payload);

    await store.delete(key);
    expect(await store.get(key)).toBeNull();
    // Deleting missing object is idempotent (404 -> ok).
    await store.delete(key);

    expect(calls.length).toBe(5);
    for (const c of calls) {
      expect(c.redirect).toBe("manual");
      expect(c.auth).toMatch(/^AWS4-HMAC-SHA256 Credential=AKIAEXAMPLE123\/\d{8}\/us-east-1\/s3\/aws4_request, SignedHeaders=.*host.*x-amz-content-sha256.*x-amz-date, Signature=[0-9a-f]{64}$/);
      expect(c.sha).toMatch(/^[0-9a-f]{64}$/);
      expect(c.url).toBe(`https://s3.example.test/private-share-bucket/${key}`);
    }
  });
});
