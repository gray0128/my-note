import { describe, expect, it } from "vitest";
import { WasmClipCodec, initPwaWasmSync } from "../src/wasm/pwa";

interface ShortcutAction {
  WFWorkflowActionIdentifier: string;
  WFWorkflowActionParameters?: Record<string, unknown>;
}

interface ParsedShortcutPlist {
  WFWorkflowActions: ShortcutAction[];
}

interface NodeChildProcess {
  execFileSync(file: string, args: readonly string[], options?: { encoding?: "utf8"; input?: string }): string;
}

interface NodeFs {
  mkdtempSync(prefix: string): string;
  readFileSync(path: string, encoding: "utf8"): string;
  readdirSync(path: string): string[];
  rmSync(path: string, options?: { recursive?: boolean; force?: boolean }): void;
}

interface NodeOs {
  tmpdir(): string;
}

interface NodePath {
  join(...parts: string[]): string;
  resolve(...parts: string[]): string;
}

interface NodeVm {
  runInNewContext(code: string, sandbox: Record<string, unknown>): unknown;
}

interface ClipPushApi {
  base64ToBytes(b64: string): Uint8Array;
}

interface CapturedRequest {
  url: string;
  method: string;
  headers: Record<string, string>;
  body: unknown;
}

interface DecryptedTextClipMeta {
  v: number;
  kind: string;
  mime: string;
  text: string | null;
}

interface DecryptedImageClipMeta {
  v: number;
  kind: string;
  mime: string;
  text: string | null;
  blob: {
    byte_size: number;
    sha256_hex: string;
    width: number | null;
    height: number | null;
  } | null;
}

// Minimal valid 1x1 baseline JPEG (SOI + APP0 JFIF + SOF0 + EOI header bytes sufficient for magic + binary round-trip).
const SAMPLE_JPEG_BYTES = new Uint8Array([
  0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
  0x00, 0x01, 0x00, 0x00, 0xff, 0xd9,
]);

function getHostPlatform(): string {
  const g = globalThis as { process?: { platform?: unknown } };
  return typeof g.process?.platform === "string" ? g.process.platform : "unknown";
}

function isRecord(val: unknown): val is Record<string, unknown> {
  return typeof val === "object" && val !== null && !Array.isArray(val);
}

function parseShortcutPlistJson(rawJson: string): ParsedShortcutPlist {
  const parsed: unknown = JSON.parse(rawJson);
  if (!isRecord(parsed) || !Array.isArray(parsed.WFWorkflowActions)) {
    throw new Error("Expected WFWorkflowActions array in parsed shortcut plist");
  }
  const actions: ShortcutAction[] = parsed.WFWorkflowActions.map((item) => {
    if (!isRecord(item) || typeof item.WFWorkflowActionIdentifier !== "string") {
      throw new Error("Malformed WFWorkflowAction entry");
    }
    return {
      WFWorkflowActionIdentifier: item.WFWorkflowActionIdentifier,
      WFWorkflowActionParameters: isRecord(item.WFWorkflowActionParameters)
        ? item.WFWorkflowActionParameters
        : undefined,
    };
  });
  return { WFWorkflowActions: actions };
}

async function loadNodeBuiltins(): Promise<{
  cp: NodeChildProcess;
  fs: NodeFs;
  os: NodeOs;
  path: NodePath;
  vm: NodeVm;
}> {
  const cp = (await import(/* @vite-ignore */ "node:" + "child_process")) as NodeChildProcess;
  const fs = (await import(/* @vite-ignore */ "node:" + "fs")) as NodeFs;
  const os = (await import(/* @vite-ignore */ "node:" + "os")) as NodeOs;
  const path = (await import(/* @vite-ignore */ "node:" + "path")) as NodePath;
  const vm = (await import(/* @vite-ignore */ "node:" + "vm")) as NodeVm;
  return { cp, fs, os, path, vm };
}

function assertZeroCoercionShortcutGraph(
  plist: ParsedShortcutPlist,
  expectedSourceType: "ExtensionInput" | "ActionOutput",
): string {
  const actions = plist.WFWorkflowActions;
  const actionIds = actions.map((a) => a.WFWorkflowActionIdentifier);

  // 1. NEVER invoke ContentKit image-coercing detectors before knowing WFContentItem's native type.
  expect(actionIds).not.toContain("is.workflow.actions.detect.images");
  expect(actionIds).not.toContain("is.workflow.actions.properties.images");

  // 2. Ordered pipeline: getitemtype -> text.match -> conditional (If) -> resize -> convert -> Scriptable -> Otherwise -> Scriptable -> End If
  const idxGetType = actionIds.indexOf("is.workflow.actions.getitemtype");
  const idxMatch = actionIds.indexOf("is.workflow.actions.text.match");
  const idxIf = actionIds.indexOf("is.workflow.actions.conditional");
  expect(idxGetType).toBeGreaterThanOrEqual(0);
  expect(idxMatch).toBe(idxGetType + 1);
  expect(idxIf).toBe(idxMatch + 1);

  const getTypeParams = actions[idxGetType].WFWorkflowActionParameters ?? {};
  const itemTypeUuid = getTypeParams.UUID;
  expect(typeof itemTypeUuid).toBe("string");
  const getTypeInput = getTypeParams.WFInput;
  expect(isRecord(getTypeInput) && isRecord(getTypeInput.Value)).toBe(true);
  if (isRecord(getTypeInput) && isRecord(getTypeInput.Value)) {
    expect(getTypeInput.Value.Type).toBe(expectedSourceType);
  }

  const matchParams = actions[idxMatch].WFWorkflowActionParameters ?? {};
  const matchUuid = matchParams.UUID;
  expect(typeof matchUuid).toBe("string");
  expect(matchParams.WFMatchTextCaseSensitive).toBe(false);
  const pattern = matchParams.WFMatchTextPattern;
  expect(typeof pattern).toBe("string");
  if (typeof pattern !== "string") {
    throw new Error("Expected string WFMatchTextPattern");
  }

  const matchTextToken = matchParams.text;
  expect(isRecord(matchTextToken) && matchTextToken.WFSerializationType === "WFTextTokenString").toBe(true);
  if (isRecord(matchTextToken) && isRecord(matchTextToken.Value) && isRecord(matchTextToken.Value.attachmentsByRange)) {
    const range0 = matchTextToken.Value.attachmentsByRange["{0, 1}"];
    expect(isRecord(range0)).toBe(true);
    if (isRecord(range0)) {
      expect(range0.OutputName).toBe("Type");
      expect(range0.OutputUUID).toBe(itemTypeUuid);
    }
  }

  const ifParams = actions[idxIf].WFWorkflowActionParameters ?? {};
  expect(ifParams.WFCondition).toBe(100);
  expect(ifParams.WFControlFlowMode).toBe(0);
  if (isRecord(ifParams.WFInput) && isRecord(ifParams.WFInput.Variable) && isRecord(ifParams.WFInput.Variable.Value)) {
    expect(ifParams.WFInput.Variable.Value.OutputName).toBe("Matches");
    expect(ifParams.WFInput.Variable.Value.OutputUUID).toBe(matchUuid);
  } else {
    throw new Error("Conditional action missing Matches variable attachment");
  }

  // True branch: Resize Image (<= 1920) -> Convert Image (JPEG 0.8, strip metadata) -> Scriptable
  const resizeAction = actions[idxIf + 1];
  expect(resizeAction.WFWorkflowActionIdentifier).toBe("is.workflow.actions.image.resize");
  expect(resizeAction.WFWorkflowActionParameters?.WFImageResizeKey).toBe("Longest Edge");
  expect(resizeAction.WFWorkflowActionParameters?.WFImageResizeLength).toBe("1920");

  const convertAction = actions[idxIf + 2];
  expect(convertAction.WFWorkflowActionIdentifier).toBe("is.workflow.actions.image.convert");
  expect(convertAction.WFWorkflowActionParameters?.WFImageFormat).toBe("JPEG");
  expect(convertAction.WFWorkflowActionParameters?.WFImageCompressionQuality).toBe(0.8);
  expect(convertAction.WFWorkflowActionParameters?.WFImagePreserveMetadata).toBe(false);

  const scriptImgAction = actions[idxIf + 3];
  expect(scriptImgAction.WFWorkflowActionIdentifier).toBe("dk.simonbs.Scriptable.ParameterizedRunScriptIntent");
  expect(scriptImgAction.WFWorkflowActionParameters?.fileName).toBe("mynote-clip-push");
  expect(scriptImgAction.WFWorkflowActionParameters?.ShowWhenRun).toBe(false);
  expect(scriptImgAction.WFWorkflowActionParameters?.runInApp).toBe(false);

  // Otherwise branch: Scriptable receives WFTextTokenString so RichText / URLs coerce cleanly to UTF-8 text, never .rtf temp files
  const otherwiseAction = actions[idxIf + 4];
  expect(otherwiseAction.WFWorkflowActionIdentifier).toBe("is.workflow.actions.conditional");
  expect(otherwiseAction.WFWorkflowActionParameters?.WFControlFlowMode).toBe(1);

  const scriptTxtAction = actions[idxIf + 5];
  expect(scriptTxtAction.WFWorkflowActionIdentifier).toBe("dk.simonbs.Scriptable.ParameterizedRunScriptIntent");
  const txtParam = scriptTxtAction.WFWorkflowActionParameters?.parameter;
  expect(isRecord(txtParam)).toBe(true);
  if (isRecord(txtParam)) {
    expect(txtParam.WFSerializationType).toBe("WFTextTokenString");
    expect(isRecord(txtParam.Value)).toBe(true);
    if (isRecord(txtParam.Value)) {
      expect(txtParam.Value.string).toBe("\ufffc");
      const attachments = txtParam.Value.attachmentsByRange;
      expect(isRecord(attachments)).toBe(true);
      if (isRecord(attachments) && isRecord(attachments["{0, 1}"])) {
        expect(attachments["{0, 1}"].Type).toBe(expectedSourceType);
      } else {
        throw new Error("Expected {0, 1} attachment range in WFTextTokenString");
      }
    }
  }

  return pattern;
}

function assertContentKitImageRegex(pattern: string): void {
  const rx = new RegExp(pattern, "i");

  const mustMatch = [
    "Image",
    "Photo Media",
    "图像",
    "照片媒体",
    "照片",
    "影像",
    "相片媒體",
    "画像",
    "写真メディア",
    "Photo Media\nImage",
    "照片媒体\r\n图像",
  ];
  for (const sample of mustMatch) {
    expect(rx.test(sample), `Expected WFMatchTextPattern to match image type ${JSON.stringify(sample)}`).toBe(true);
  }

  const mustNotMatch = [
    "Text",
    "文本",
    "文字",
    "Rich Text",
    "多信息文本",
    "RTF",
    "URL",
    "PDF",
    "Article",
    "https://example.com/test.jpg",
    "Hello\nImage",
    "Image\nText",
  ];
  for (const sample of mustNotMatch) {
    expect(rx.test(sample), `Expected WFMatchTextPattern NOT to match non-image type ${JSON.stringify(sample)}`).toBe(
      false,
    );
  }
}

describe("Issue #118 — iOS Shortcuts zero-coercion type routing & Scriptable local-path defense", () => {
  it(
    "1. build-shortcuts.py (--unsigned-only and macOS signed output) emits getitemtype -> text.match -> conditional with WFTextTokenString and 44-locale ContentKit regex",
    async () => {
      const { cp, fs, os, path } = await loadNodeBuiltins();
      const builderPath = path.resolve("../deploy/ios-shortcuts/build-shortcuts.py");
      const tmpUnsigned = fs.mkdtempSync(path.join(os.tmpdir(), "mynote-sc-unsigned-"));

      const readBinaryPlistViaPython = (plistPath: string): ParsedShortcutPlist => {
        const jsonOut = cp.execFileSync(
          "python3",
          [
            "-c",
            "import json, plistlib, sys\nwith open(sys.argv[1], 'rb') as fh:\n    print(json.dumps(plistlib.load(fh)))",
            plistPath,
          ],
          { encoding: "utf8" },
        );
        return parseShortcutPlistJson(jsonOut);
      };

      try {
        cp.execFileSync("python3", [builderPath, "--unsigned-only", "--out-dir", tmpUnsigned], { encoding: "utf8" });
        const generatedFiles = fs.readdirSync(tmpUnsigned).sort();
        expect(generatedFiles).toEqual(["unsigned-发送到 MyNote.plist", "unsigned-推送剪贴板到 MyNote.plist"]);

        const sharePlist = readBinaryPlistViaPython(path.join(tmpUnsigned, "unsigned-发送到 MyNote.plist"));
        const clipPlist = readBinaryPlistViaPython(path.join(tmpUnsigned, "unsigned-推送剪贴板到 MyNote.plist"));

        const sharePattern = assertZeroCoercionShortcutGraph(sharePlist, "ExtensionInput");
        const clipPattern = assertZeroCoercionShortcutGraph(clipPlist, "ActionOutput");
        expect(sharePattern).toBe(clipPattern);
        assertContentKitImageRegex(sharePattern);
      } finally {
        fs.rmSync(tmpUnsigned, { recursive: true, force: true });
      }

      if (getHostPlatform() === "darwin") {
        const tmpSigned = fs.mkdtempSync(path.join(os.tmpdir(), "mynote-sc-signed-"));
        try {
          cp.execFileSync("python3", [builderPath, "--out-dir", tmpSigned], { encoding: "utf8" });
          const signedFiles = fs.readdirSync(tmpSigned).sort();
          expect(signedFiles).toEqual(["发送到 MyNote.shortcut", "推送剪贴板到 MyNote.shortcut"]);

          const extractSignedPlistViaPython = (signedPath: string): ParsedShortcutPlist => {
            const pyExtract = [
              "import json, plistlib, struct, subprocess, sys, tempfile",
              "from pathlib import Path",
              "sf = Path(sys.argv[1]).read_bytes()",
              "assert sf[:4] == b'AEA1', f'expected AEA1 signed header, got {sf[:8]!r}'",
              "_, auth_len = struct.unpack('<II', sf[4:12])",
              "auth_plist = plistlib.loads(sf[12:12 + auth_len])",
              "leaf_der = auth_plist['SigningCertificateChain'][0]",
              "with tempfile.TemporaryDirectory() as td:",
              "    t = Path(td)",
              "    (t / 'leaf.der').write_bytes(leaf_der)",
              "    subprocess.run(['openssl', 'x509', '-inform', 'DER', '-in', str(t / 'leaf.der'), '-pubkey', '-noout', '-out', str(t / 'leaf.pub')], check=True)",
              "    spki = subprocess.check_output(['openssl', 'pkey', '-pubin', '-in', str(t / 'leaf.pub'), '-outform', 'DER'])",
              "    x963_hex = spki[-65:].hex()",
              "    subprocess.run(['/usr/bin/aea', 'decrypt', '-i', sys.argv[1], '-o', str(t / 'inner.aa'), '-sign-pub-value', f'hex:{x963_hex}'], check=True)",
              "    ext = t / 'ext'",
              "    ext.mkdir()",
              "    subprocess.run(['/usr/bin/aa', 'extract', '-i', str(t / 'inner.aa'), '-d', str(ext)], check=True)",
              "    wflow = plistlib.loads((ext / 'Shortcut.wflow').read_bytes())",
              "    print(json.dumps(wflow))",
            ].join("\n");
            const jsonOut = cp.execFileSync("python3", ["-c", pyExtract, signedPath], { encoding: "utf8" });
            return parseShortcutPlistJson(jsonOut);
          };

          const signedSharePlist = extractSignedPlistViaPython(path.join(tmpSigned, "发送到 MyNote.shortcut"));
          const signedClipPlist = extractSignedPlistViaPython(path.join(tmpSigned, "推送剪贴板到 MyNote.shortcut"));
          assertZeroCoercionShortcutGraph(signedSharePlist, "ExtensionInput");
          assertZeroCoercionShortcutGraph(signedClipPlist, "ActionOutput");
        } finally {
          fs.rmSync(tmpSigned, { recursive: true, force: true });
        }
      }
    },
    30_000,
  );

  it("2. mynote-clip-push.js VM simulation: plain text, URL, copied '/etc/hosts' string, and converted JPEG file path", async () => {
    const { fs, path, vm } = await loadNodeBuiltins();
    const wasmPath = path.resolve("./src/wasm/pkg-pwa/mynote_wasm_bg.wasm");
    const wasmBytes = await (await import(/* @vite-ignore */ "node:" + "fs/promises")).readFile(wasmPath);
    initPwaWasmSync(wasmBytes);

    const scriptPath = path.resolve("../deploy/ios-shortcuts/mynote-clip-push.js");
    const scriptSource = fs.readFileSync(scriptPath, "utf8");

    const clipKey = new Uint8Array(32).fill(0x42);
    const clipKeyB64 = btoa(String.fromCharCode(...Array.from(clipKey)));
    const clipKid = "01JCK000000000000000000118";
    const iosDeviceId = "dev_iphone_sc_118";
    const verifierCodec = new WasmClipCodec("dev_desktop_verifier_118", clipKid, clipKey);

    const credsJson = JSON.stringify({
      sync_url: "https://note.example.com",
      device_id: iosDeviceId,
      device_token: "mnt_test_clip_write_118",
      clip_kid: clipKid,
      clip_key_b64: clipKeyB64,
    });

    const tmpJpegPath = "/private/var/mobile/Containers/Data/PluginKitPlugin/Converted.jpg";
    const fakeEtcHostsBytes = new TextEncoder().encode("127.0.0.1 localhost\nSECRET_INTERNAL_HOST\n");

    const runShortcut = async (
      shortcutParameter: string | null,
      fileURLs: string[] = [],
    ): Promise<{ req: CapturedRequest; api: ClipPushApi }> => {
      const captured: CapturedRequest[] = [];
      let exportedApi: ClipPushApi | null = null;
      await new Promise<void>((resolveDone, rejectDone) => {
        class MockRequest {
          url: string;
          method = "GET";
          headers: Record<string, string> = {};
          body: unknown = null;
          constructor(url: string) {
            this.url = url;
          }
          async loadJSON() {
            captured.push({
              url: this.url,
              method: this.method,
              headers: { ...this.headers },
              body: this.body,
            });
            return { ok: true };
          }
        }
        const moduleObj: { filename: string; exports: Record<string, unknown> } = {
          filename: scriptPath,
          exports: {},
        };
        const sandbox: Record<string, unknown> = {
          module: moduleObj,
          config: { runsInApp: false },
          args: { shortcutParameter, fileURLs, images: [], plainTexts: [], urls: [] },
          Request: MockRequest,
          FileManager: {
            local: () => ({
              fileExists: (p: string) => p === "/etc/hosts" || p === tmpJpegPath,
              read: (p: string) => {
                if (p === "/etc/hosts") {
                  return {
                    getBytes: () => Array.from(fakeEtcHostsBytes),
                    toRawString: () => "127.0.0.1 localhost\nSECRET_INTERNAL_HOST\n",
                  };
                }
                if (p === tmpJpegPath) {
                  return { getBytes: () => Array.from(SAMPLE_JPEG_BYTES) };
                }
                return null;
              },
            }),
          },
          Data: {
            fromFile: (p: string) => {
              if (p === "/etc/hosts") {
                return {
                  getBytes: () => Array.from(fakeEtcHostsBytes),
                  toRawString: () => "127.0.0.1 localhost\nSECRET_INTERNAL_HOST\n",
                };
              }
              if (p === tmpJpegPath) {
                return { getBytes: () => Array.from(SAMPLE_JPEG_BYTES) };
              }
              return null;
            },
            fromBytes: (arr: number[]) => new Uint8Array(arr),
          },
          Image: {
            fromFile: (p: string) => (p === tmpJpegPath ? { size: { width: 1463, height: 1920 } } : null),
          },
          UUID: {
            string: () => globalThis.crypto.randomUUID(),
          },
          Keychain: {
            contains: (k: string) => k === "mynote.clip.credentials.v1",
            get: () => credsJson,
            set: () => {},
          },
          Script: {
            setShortcutOutput: (v: string) => {
              if (v.startsWith("ERROR:")) {
                rejectDone(new Error(v));
              }
            },
            complete: () => {
              exportedApi = moduleObj.exports as unknown as ClipPushApi;
              resolveDone();
            },
          },
          console,
          Uint8Array,
          Int8Array,
          Uint32Array,
          ArrayBuffer,
          DataView,
          TextEncoder,
          TextDecoder,
        };
        sandbox.globalThis = sandbox;
        vm.runInNewContext(scriptSource, sandbox);
      });

      expect(captured.length).toBe(1);
      if (!exportedApi) {
        throw new Error("Expected MyNoteClipPush exports");
      }
      return { req: captured[0], api: exportedApi };
    };

    try {
      // (1) Plain text -> POST /v1/clip, kind: "text", decrypted ClipMetaV1.text === "Hello 纯文本 123"
      {
        const { req, api } = await runShortcut("Hello 纯文本 123");
        expect(req.method).toBe("POST");
        expect(req.url).toBe("https://note.example.com/v1/clip");
        const body = JSON.parse(String(req.body)) as {
          clip_id: string;
          kind: string;
          meta_envelope_b64: string;
        };
        expect(body.kind).toBe("text");
        const meta = JSON.parse(
          verifierCodec.decryptMeta(body.clip_id, iosDeviceId, false, api.base64ToBytes(body.meta_envelope_b64)),
        ) as DecryptedTextClipMeta;
        expect(meta.kind).toBe("text");
        expect(meta.mime).toBe("text/plain");
        expect(meta.text).toBe("Hello 纯文本 123");
      }

      // (2) URL -> POST /v1/clip, kind: "text", decrypted ClipMetaV1.text === "https://mynote.bobocai.win/docs?x=1"
      {
        const { req, api } = await runShortcut("https://mynote.bobocai.win/docs?x=1");
        expect(req.method).toBe("POST");
        expect(req.url).toBe("https://note.example.com/v1/clip");
        const body = JSON.parse(String(req.body)) as {
          clip_id: string;
          kind: string;
          meta_envelope_b64: string;
        };
        expect(body.kind).toBe("text");
        const meta = JSON.parse(
          verifierCodec.decryptMeta(body.clip_id, iosDeviceId, false, api.base64ToBytes(body.meta_envelope_b64)),
        ) as DecryptedTextClipMeta;
        expect(meta.kind).toBe("text");
        expect(meta.mime).toBe("text/plain");
        expect(meta.text).toBe("https://mynote.bobocai.win/docs?x=1");
      }

      // (3) Copied Unix path text ("/etc/hosts") -> POST /v1/clip, kind: "text", decrypted ClipMetaV1.text === "/etc/hosts" (NEVER reads /etc/hosts!)
      {
        const { req, api } = await runShortcut("/etc/hosts");
        expect(req.method).toBe("POST");
        expect(req.url).toBe("https://note.example.com/v1/clip");
        const body = JSON.parse(String(req.body)) as {
          clip_id: string;
          kind: string;
          meta_envelope_b64: string;
        };
        expect(body.kind).toBe("text");
        const meta = JSON.parse(
          verifierCodec.decryptMeta(body.clip_id, iosDeviceId, false, api.base64ToBytes(body.meta_envelope_b64)),
        ) as DecryptedTextClipMeta;
        expect(meta.kind).toBe("text");
        expect(meta.mime).toBe("text/plain");
        expect(meta.text).toBe("/etc/hosts");
      }

      // (3b) Explicit file share via args.fileURLs or file:// URL still reads the shared text file
      {
        const { req, api } = await runShortcut(null, ["/etc/hosts"]);
        const body = JSON.parse(String(req.body)) as {
          clip_id: string;
          kind: string;
          meta_envelope_b64: string;
        };
        const meta = JSON.parse(
          verifierCodec.decryptMeta(body.clip_id, iosDeviceId, false, api.base64ToBytes(body.meta_envelope_b64)),
        ) as DecryptedTextClipMeta;
        expect(meta.text).toBe("127.0.0.1 localhost\nSECRET_INTERNAL_HOST\n");
      }
      {
        const { req, api } = await runShortcut("file:///etc/hosts");
        const body = JSON.parse(String(req.body)) as {
          clip_id: string;
          kind: string;
          meta_envelope_b64: string;
        };
        const meta = JSON.parse(
          verifierCodec.decryptMeta(body.clip_id, iosDeviceId, false, api.base64ToBytes(body.meta_envelope_b64)),
        ) as DecryptedTextClipMeta;
        expect(meta.text).toBe("127.0.0.1 localhost\nSECRET_INTERNAL_HOST\n");
      }

      // (4) Converted JPEG file path ("/private/var/mobile/.../Converted.jpg") -> PUT /v1/clip/blob, kind: "image", mime: "image/jpeg"
      {
        const { req, api } = await runShortcut(tmpJpegPath);
        expect(req.method).toBe("PUT");
        expect(req.url).toBe("https://note.example.com/v1/clip/blob");
        expect(req.headers["X-Clip-Kind"]).toBe("image");
        const clipId = req.headers["X-Clip-Id"];
        const metaB64 = req.headers["X-Clip-Meta-B64"];
        const meta = JSON.parse(
          verifierCodec.decryptMeta(clipId, iosDeviceId, false, api.base64ToBytes(metaB64)),
        ) as DecryptedImageClipMeta;
        expect(meta.kind).toBe("image");
        expect(meta.mime).toBe("image/jpeg");
        expect(meta.blob?.byte_size).toBe(SAMPLE_JPEG_BYTES.length);
        const decryptedBytes = verifierCodec.decryptBlob(clipId, iosDeviceId, req.body as Uint8Array);
        expect(Array.from(decryptedBytes)).toEqual(Array.from(SAMPLE_JPEG_BYTES));
      }
    } finally {
      verifierCodec.free();
    }
  });
});
