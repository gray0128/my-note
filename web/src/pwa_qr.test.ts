import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLocale } from "./i18n";
import { MobilePwaApp } from "./pwa/pwaApp";
import {
  MAX_VIDEO_SCAN_DIM,
  computeBoundedDimensions,
  decodePairingQrFromImageBlob,
  decodePairingQrFromRgba,
  detectCameraPrecheckError,
  parsePairingCodePayload,
  startLiveQrScanner,
} from "./pwa/qrScanner";

const FORBIDDEN_EMOJIS = ["\u{1F512}", "\u{1F513}", "\u26A1", "\u26A0", "\u{1F5BC}"];

interface RgbaFrame {
  readonly width: number;
  readonly height: number;
  readonly data: Uint8ClampedArray;
}

/**
 * Deterministic ISO/IEC 18004 Version 4-L (33x33, single RS block: 80 data + 20 EC codewords)
 * Byte-Mode QR encoder for generating real scannable RGBA QR matrices in unit tests.
 */
function encodeQrVersion4LRgba(
  payload: string,
  opts?: { scale?: number; quietZone?: number; invert?: boolean },
): RgbaFrame {
  const utf8 = new TextEncoder().encode(payload);
  if (utf8.length > 78) {
    throw new Error(`QR V4-L test encoder supports <= 78 bytes, got ${utf8.length}`);
  }

  // 1. Bit stream: Byte mode (0100) + 8-bit length + payload + terminator + 0xEC/0x11 pad to 80 bytes
  const bits: number[] = [];
  const pushBits = (val: number, len: number): void => {
    for (let i = len - 1; i >= 0; i--) {
      bits.push((val >>> i) & 1);
    }
  };
  pushBits(0b0100, 4);
  pushBits(utf8.length, 8);
  for (const b of utf8) pushBits(b, 8);
  const maxDataBits = 80 * 8;
  const termLen = Math.min(4, maxDataBits - bits.length);
  pushBits(0, termLen);
  while (bits.length % 8 !== 0) bits.push(0);

  const dataBytes = new Uint8Array(80);
  for (let i = 0; i < bits.length / 8; i++) {
    let byte = 0;
    for (let b = 0; b < 8; b++) byte = (byte << 1) | bits[i * 8 + b];
    dataBytes[i] = byte;
  }
  for (let i = bits.length / 8, padIdx = 0; i < 80; i++, padIdx++) {
    dataBytes[i] = padIdx % 2 === 0 ? 0xec : 0x11;
  }

  // 2. Reed-Solomon 20 EC codewords over GF(256) (primitive polynomial 0x11d)
  const gfExp = new Uint8Array(512);
  const gfLog = new Uint8Array(256);
  let x = 1;
  for (let i = 0; i < 255; i++) {
    gfExp[i] = x;
    gfExp[i + 255] = x;
    gfLog[x] = i;
    x <<= 1;
    if (x & 0x100) x ^= 0x11d;
  }
  const gfMul = (a: number, b: number): number => (a === 0 || b === 0 ? 0 : gfExp[gfLog[a] + gfLog[b]]);

  const ecCount = 20;
  let gen = new Uint8Array([1]);
  for (let i = 0; i < ecCount; i++) {
    const next = new Uint8Array(gen.length + 1);
    const root = gfExp[i];
    for (let j = 0; j < gen.length; j++) {
      next[j] ^= gen[j];
      next[j + 1] ^= gfMul(gen[j], root);
    }
    gen = next;
  }

  const ecBytes = new Uint8Array(ecCount);
  for (const d of dataBytes) {
    const factor = d ^ ecBytes[0];
    ecBytes.copyWithin(0, 1);
    ecBytes[ecCount - 1] = 0;
    for (let j = 0; j < ecCount; j++) {
      ecBytes[j] ^= gfMul(gen[j + 1], factor);
    }
  }

  const allCodewords = new Uint8Array(100);
  allCodewords.set(dataBytes, 0);
  allCodewords.set(ecBytes, 80);

  // 3. Build 33x33 Version 4 matrix
  const size = 33;
  const modules: boolean[][] = Array.from({ length: size }, () => Array<boolean>(size).fill(false));
  const isFunc: boolean[][] = Array.from({ length: size }, () => Array<boolean>(size).fill(false));

  const setFunc = (r: number, c: number, dark: boolean): void => {
    if (r < 0 || r >= size || c < 0 || c >= size) return;
    modules[r][c] = dark;
    isFunc[r][c] = true;
  };

  const drawFinder = (topR: number, leftC: number): void => {
    for (let dr = -1; dr <= 7; dr++) {
      for (let dc = -1; dc <= 7; dc++) {
        const dist = Math.max(Math.abs(dr - 3), Math.abs(dc - 3));
        const dark = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6 && dist !== 2;
        setFunc(topR + dr, leftC + dc, dark);
      }
    }
  };
  drawFinder(0, 0);
  drawFinder(0, size - 7);
  drawFinder(size - 7, 0);

  // Alignment pattern at (26, 26)
  for (let dr = -2; dr <= 2; dr++) {
    for (let dc = -2; dc <= 2; dc++) {
      setFunc(26 + dr, 26 + dc, Math.max(Math.abs(dr), Math.abs(dc)) !== 1);
    }
  }

  // Timing patterns
  for (let i = 8; i < size - 8; i++) {
    setFunc(6, i, i % 2 === 0);
    setFunc(i, 6, i % 2 === 0);
  }

  // Dark module & format info reservations
  setFunc(4 * 4 + 9, 8, true);
  for (const c of [0, 1, 2, 3, 4, 5, 7, 8]) setFunc(8, c, false);
  for (const r of [0, 1, 2, 3, 4, 5, 7, 8]) setFunc(r, 8, false);
  for (let c = size - 8; c < size; c++) setFunc(8, c, false);
  for (let r = size - 7; r < size; r++) setFunc(r, 8, false);

  // 4. Zigzag data placement with Mask 0 ((r + c) % 2 === 0)
  let bitIdx = 0;
  let upward = true;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let step = 0; step < size; step++) {
      const r = upward ? size - 1 - step : step;
      for (const c of [right, right - 1]) {
        if (isFunc[r][c]) continue;
        const cwByte = allCodewords[bitIdx >>> 3] ?? 0;
        const rawBit = ((cwByte >>> (7 - (bitIdx & 7))) & 1) === 1;
        bitIdx++;
        const maskBit = (r + c) % 2 === 0;
        modules[r][c] = rawBit !== maskBit;
      }
    }
    upward = !upward;
  }

  // 5. Format bits for ECC-L (01) + Mask 0 (000) -> BCH(15, 5) masked with 0x5412
  const formatData = 0b01_000;
  let rem = formatData << 10;
  for (let i = 14; i >= 10; i--) {
    if ((rem >>> i) & 1) rem ^= 0b10100110111 << (i - 10);
  }
  const formatBits = ((formatData << 10) | rem) ^ 0b101010000010010;
  const fBit = (idx: number): boolean => ((formatBits >>> idx) & 1) === 1;

  for (let i = 0; i <= 5; i++) setFunc(i, 8, fBit(i));
  setFunc(7, 8, fBit(6));
  setFunc(8, 8, fBit(7));
  setFunc(8, 7, fBit(8));
  for (let i = 9; i <= 14; i++) setFunc(8, 14 - i, fBit(i));

  for (let i = 0; i <= 7; i++) setFunc(8, size - 1 - i, fBit(i));
  for (let i = 8; i <= 14; i++) setFunc(size - 15 + i, 8, fBit(i));

  // 6. Rasterize to RGBA buffer
  const scale = opts?.scale ?? 4;
  const qz = opts?.quietZone ?? 4;
  const invert = opts?.invert ?? false;
  const totalModules = size + qz * 2;
  const pxDim = totalModules * scale;
  const data = new Uint8ClampedArray(pxDim * pxDim * 4);
  const fg = invert ? 255 : 0;
  const bg = invert ? 18 : 255;

  for (let py = 0; py < pxDim; py++) {
    const mr = Math.floor(py / scale) - qz;
    for (let px = 0; px < pxDim; px++) {
      const mc = Math.floor(px / scale) - qz;
      const isDark = mr >= 0 && mr < size && mc >= 0 && mc < size ? modules[mr][mc] : false;
      const lum = isDark ? fg : bg;
      const off = (py * pxDim + px) * 4;
      data[off] = lum;
      data[off + 1] = lum;
      data[off + 2] = lum;
      data[off + 3] = 255;
    }
  }
  return { width: pxDim, height: pxDim, data };
}

function scaleRgbaNearest(src: RgbaFrame, dstW: number, dstH: number): RgbaFrame {
  const out = new Uint8ClampedArray(dstW * dstH * 4);
  for (let y = 0; y < dstH; y++) {
    const sy = Math.min(src.height - 1, Math.floor((y * src.height) / dstH));
    for (let x = 0; x < dstW; x++) {
      const sx = Math.min(src.width - 1, Math.floor((x * src.width) / dstW));
      const sOff = (sy * src.width + sx) * 4;
      const dOff = (y * dstW + x) * 4;
      out[dOff] = src.data[sOff];
      out[dOff + 1] = src.data[sOff + 1];
      out[dOff + 2] = src.data[sOff + 2];
      out[dOff + 3] = src.data[sOff + 3];
    }
  }
  return { width: dstW, height: dstH, data: out };
}

/** Attach a software 2D rasterizer to an HTMLCanvasElement in `happy-dom` that reads from registered sources. */
function installSoftwareCanvas2d(frameResolver: (source: unknown) => RgbaFrame | null): {
  createdCanvases: HTMLCanvasElement[];
} {
  const createdCanvases: HTMLCanvasElement[] = [];
  const origCreate = document.createElement.bind(document);

  vi.spyOn(document, "createElement").mockImplementation(((tagName: string, options?: ElementCreationOptions) => {
    const el = origCreate(tagName, options);
    if (tagName.toLowerCase() === "canvas") {
      const canvas = el as HTMLCanvasElement;
      createdCanvases.push(canvas);
      let backing: RgbaFrame = { width: 0, height: 0, data: new Uint8ClampedArray(0) };
      const ctx = {
        clearRect: () => {
          backing = {
            width: canvas.width,
            height: canvas.height,
            data: new Uint8ClampedArray(Math.max(0, canvas.width * canvas.height * 4)),
          };
        },
        drawImage: (source: unknown, _dx: number, _dy: number, dw?: number, dh?: number) => {
          const srcFrame = frameResolver(source);
          const w = dw ?? canvas.width;
          const h = dh ?? canvas.height;
          if (srcFrame && w > 0 && h > 0) {
            backing = scaleRgbaNearest(srcFrame, w, h);
          }
        },
        getImageData: (_sx: number, _sy: number, sw: number, sh: number) => ({
          width: sw,
          height: sh,
          data:
            backing.width === sw && backing.height === sh
              ? backing.data
              : new Uint8ClampedArray(Math.max(0, sw * sh * 4)),
        }),
      } as unknown as CanvasRenderingContext2D;
      canvas.getContext = (() => ctx) as unknown as typeof canvas.getContext;
    }
    return el;
  }) as typeof document.createElement);

  return { createdCanvases };
}

function makeFakeMediaStream(stopTrack: () => void): MediaStream {
  const base = typeof MediaStream === "function" ? new MediaStream() : ({} as MediaStream);
  Object.defineProperty(base, "getTracks", {
    value: () => [{ stop: stopTrack }],
    configurable: true,
  });
  return base;
}

const VALID_PAIR_CODE = "mynote-pair:v1:eyJ1IjoiaHR0cHM6Ly9yZWxheS50ZXN0IiwicCI6InAxIiwiayI6ImFiYyJ9";
const NON_PAIR_QR = "https://evil.example/not-a-mynote-pairing-code";

describe("Mobile PWA QR Scanner Fallback & Granular Camera Errors (Issue #97)", () => {
  beforeEach(() => {
    document.head.innerHTML =
      '<meta name="color-scheme" content="light dark" /><meta name="theme-color" content="#171614" />';
    document.body.innerHTML = "";
    document.documentElement.lang = "en";
    setLocale("en");
    Object.defineProperty(window, "isSecureContext", { value: true, configurable: true });
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    setLocale("en");
  });

  it("(a) decodes real QR matrix via lazy jsqr when BarcodeDetector is undefined and rejects non-mynote QR payloads", async () => {
    vi.stubGlobal("BarcodeDetector", undefined);

    // 1. Direct RGBA boundary verification with real generated QR matrices (normal + inverted)
    const nonPairFrame = encodeQrVersion4LRgba(NON_PAIR_QR);
    const validPairFrame = encodeQrVersion4LRgba(VALID_PAIR_CODE);
    const invertedPairFrame = encodeQrVersion4LRgba(VALID_PAIR_CODE, { invert: true });

    expect(await decodePairingQrFromRgba(nonPairFrame.data, nonPairFrame.width, nonPairFrame.height)).toBeNull();
    expect(await decodePairingQrFromRgba(validPairFrame.data, validPairFrame.width, validPairFrame.height)).toBe(
      VALID_PAIR_CODE,
    );
    expect(
      await decodePairingQrFromRgba(invertedPairFrame.data, invertedPairFrame.width, invertedPairFrame.height),
    ).toBe(VALID_PAIR_CODE);
    expect(parsePairingCodePayload(`  ${VALID_PAIR_CODE}\n`)).toBe(VALID_PAIR_CODE);
    expect(parsePairingCodePayload("mynote-pair:v1:")).toBeNull();
    expect(parsePairingCodePayload("mynote-invite:v1:abc")).toBeNull();

    // 2. Full live <video> scanner loop in MobilePwaApp with 1280x960 camera frames -> <= 640px downscale
    const hdNonPair = scaleRgbaNearest(nonPairFrame, 1280, 960);
    const hdValidPair = scaleRgbaNearest(validPairFrame, 1280, 960);
    let frameIndex = 0;
    const observedCanvasDims: Array<{ width: number; height: number }> = [];

    const { createdCanvases } = installSoftwareCanvas2d((source) => {
      if (source instanceof HTMLVideoElement) {
        const c = createdCanvases[0];
        if (c) observedCanvasDims.push({ width: c.width, height: c.height });
        return frameIndex++ === 0 ? hdNonPair : hdValidPair;
      }
      return null;
    });

    const stopTrack = vi.fn();
    const fakeStream = makeFakeMediaStream(stopTrack);
    const getUserMediaMock = vi.fn(async () => fakeStream);
    Object.defineProperty(navigator, "mediaDevices", {
      value: { getUserMedia: getUserMediaMock },
      configurable: true,
    });

    vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async function (this: HTMLMediaElement) {
      Object.defineProperty(this, "readyState", { value: 4, configurable: true });
      Object.defineProperty(this, "videoWidth", { value: 1280, configurable: true });
      Object.defineProperty(this, "videoHeight", { value: 960, configurable: true });
    });

    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);
    const pwa = new MobilePwaApp(pwaRoot);
    const submitSpy = vi
      .spyOn(pwa as unknown as { handlePairSubmit(code: string, isRefresh: boolean): Promise<void> }, "handlePairSubmit")
      .mockResolvedValue(undefined);
    (pwa as unknown as { render(): void }).render();

    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-scan-qr-btn"]')!.click();

    await vi.waitFor(() => {
      const videoEl = pwaRoot.querySelector<HTMLVideoElement>("video.qr-video");
      if (videoEl) {
        expect(videoEl.playsInline).toBe(true);
        expect(videoEl.getAttribute("playsinline")).toBe("");
        expect(videoEl.muted).toBe(true);
      }
      expect(submitSpy).toHaveBeenCalledTimes(1);
    }, { timeout: 3000 });

    expect(getUserMediaMock).toHaveBeenCalledWith({
      audio: false,
      video: { facingMode: { ideal: "environment" } },
    });
    expect(submitSpy).toHaveBeenCalledWith(VALID_PAIR_CODE, false);
    expect(pwaRoot.querySelector<HTMLInputElement>('[data-testid="pwa-pair-input"]')?.value).toBe(VALID_PAIR_CODE);
    expect(frameIndex).toBeGreaterThanOrEqual(2); // Frame 0 (non-mynote QR) rejected, Frame 1 accepted

    // Bounded offscreen canvas <= 640px during scan, then zeroed on completion
    expect(observedCanvasDims.length).toBeGreaterThanOrEqual(1);
    expect(observedCanvasDims[0]).toEqual(computeBoundedDimensions(1280, 960, MAX_VIDEO_SCAN_DIM));
    expect(observedCanvasDims[0]!.width).toBeLessThanOrEqual(640);
    expect(observedCanvasDims[0]!.height).toBeLessThanOrEqual(640);
    expect(stopTrack).toHaveBeenCalled();
    expect(createdCanvases.every((c) => c.width === 0 && c.height === 0)).toBe(true);

    pwa.destroy();
    pwaRoot.remove();
  });

  it("prefers native BarcodeDetector when qr_code is supported and falls back to lazy jsqr if unsupported or throwing", async () => {
    const validPairFrame = encodeQrVersion4LRgba(VALID_PAIR_CODE);
    const { createdCanvases } = installSoftwareCanvas2d(() => validPairFrame);
    const stopTrack = vi.fn();
    Object.defineProperty(navigator, "mediaDevices", {
      value: { getUserMedia: vi.fn(async () => makeFakeMediaStream(stopTrack)) },
      configurable: true,
    });
    vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async function (this: HTMLMediaElement) {
      Object.defineProperty(this, "readyState", { value: 4, configurable: true });
      Object.defineProperty(this, "videoWidth", { value: validPairFrame.width, configurable: true });
      Object.defineProperty(this, "videoHeight", { value: validPairFrame.height, configurable: true });
    });

    // Case 1: Native BarcodeDetector supports qr_code -> zero offscreen canvas allocated
    const detectNative = vi.fn(async () => [{ rawValue: NON_PAIR_QR }, { rawValue: ` ${VALID_PAIR_CODE} ` }]);
    class FakeNativeDetector {
      static async getSupportedFormats(): Promise<string[]> {
        return ["ean_13", "qr_code"];
      }
      detect = detectNative;
    }
    vi.stubGlobal("BarcodeDetector", FakeNativeDetector);

    const host1 = document.createElement("div");
    let detected1: string | null = null;
    startLiveQrScanner({
      host: host1,
      stopButtonLabel: "Stop",
      onDetected: (code) => {
        detected1 = code;
      },
      onError: () => {},
    });
    await vi.waitFor(() => expect(detected1).toBe(VALID_PAIR_CODE));
    expect(detectNative).toHaveBeenCalledTimes(1);
    expect(createdCanvases.length).toBe(0);
    expect(stopTrack).toHaveBeenCalledTimes(1);

    // Case 2: BarcodeDetector exists without qr_code in getSupportedFormats -> falls back to lazy jsQR
    class NonQrBarcodeDetector {
      static async getSupportedFormats(): Promise<string[]> {
        return ["code_128"];
      }
      async detect(): Promise<never[]> {
        throw new Error("should not be called");
      }
    }
    vi.stubGlobal("BarcodeDetector", NonQrBarcodeDetector);

    const host2 = document.createElement("div");
    let detected2: string | null = null;
    startLiveQrScanner({
      host: host2,
      stopButtonLabel: "Stop",
      onDetected: (code) => {
        detected2 = code;
      },
      onError: () => {},
    });
    await vi.waitFor(() => expect(detected2).toBe(VALID_PAIR_CODE));
    expect(createdCanvases.length).toBe(1);
    expect(createdCanvases[0]!.width).toBe(0);
    expect(createdCanvases[0]!.height).toBe(0);
  });

  it("(b) reports distinct insecure-context error (en & zh-CN) when isSecureContext is false or plain HTTP lacks mediaDevices", () => {
    vi.stubGlobal("BarcodeDetector", undefined);
    Object.defineProperty(window, "isSecureContext", { value: false, configurable: true });
    Object.defineProperty(navigator, "mediaDevices", { value: undefined, configurable: true });

    expect(
      detectCameraPrecheckError({
        isSecureContext: false,
        protocol: "http:",
        hostname: "192.168.1.20",
        mediaDevices: undefined,
      }),
    ).toBe("insecure_context");
    expect(
      detectCameraPrecheckError({
        isSecureContext: undefined,
        protocol: "http:",
        hostname: "192.168.1.20",
        mediaDevices: undefined,
      }),
    ).toBe("insecure_context");
    expect(
      detectCameraPrecheckError({
        isSecureContext: true,
        protocol: "https:",
        hostname: "notes.example.com",
        mediaDevices: undefined,
      }),
    ).toBe("camera_unavailable");

    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);
    const pwa = new MobilePwaApp(pwaRoot);
    (pwa as unknown as { render(): void }).render();

    // Photo fallback input MUST still be rendered even when camera/secure context is unavailable!
    expect(pwaRoot.querySelector('[data-testid="pwa-qr-photo-input"]')).not.toBeNull();

    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-scan-qr-btn"]')!.click();
    const errEn = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-qr-error"]')!;
    expect(errEn).not.toBeNull();
    expect(errEn.dataset.errorKind).toBe("insecure_context");
    expect(errEn.textContent).toContain("HTTPS");
    expect(errEn.textContent).toContain("localhost");

    setLocale("zh-CN");
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-scan-qr-btn"]')!.click();
    const errZh = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-qr-error"]')!;
    expect(errZh.dataset.errorKind).toBe("insecure_context");
    expect(errZh.textContent).toContain("HTTPS");
    expect(errZh.textContent).not.toContain("相机权限被拒绝");

    pwa.destroy();
    pwaRoot.remove();
  });

  it("(c) distinguishes NotAllowedError vs NotFoundError and cleans up tracks, timers, and canvas on cancel / visibilitychange", async () => {
    vi.stubGlobal("BarcodeDetector", undefined);

    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);
    const pwa = new MobilePwaApp(pwaRoot);
    (pwa as unknown as { render(): void }).render();

    // 1. NotAllowedError -> permission_denied
    Object.defineProperty(navigator, "mediaDevices", {
      value: {
        getUserMedia: vi.fn(async () => {
          throw new DOMException("Permission denied by user", "NotAllowedError");
        }),
      },
      configurable: true,
    });
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-scan-qr-btn"]')!.click();
    await vi.waitFor(() => {
      const err = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-qr-error"]');
      expect(err?.dataset.errorKind).toBe("permission_denied");
      expect(err?.textContent).toContain("Camera permission denied");
    });

    // 2. NotFoundError -> no_camera (distinct from permission_denied & insecure_context)
    Object.defineProperty(navigator, "mediaDevices", {
      value: {
        getUserMedia: vi.fn(async () => {
          throw new DOMException("Requested device not found", "NotFoundError");
        }),
      },
      configurable: true,
    });
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-scan-qr-btn"]')!.click();
    await vi.waitFor(() => {
      const err = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-qr-error"]');
      expect(err?.dataset.errorKind).toBe("no_camera");
      expect(err?.textContent).toContain("No camera device found");
    });

    // 3. Active scan cleanup on visibilitychange -> hidden (stops tracks, clears timer, zeroes canvas)
    const blankFrame: RgbaFrame = { width: 320, height: 320, data: new Uint8ClampedArray(320 * 320 * 4).fill(255) };
    const { createdCanvases } = installSoftwareCanvas2d(() => blankFrame);
    const stopTrack = vi.fn();
    Object.defineProperty(navigator, "mediaDevices", {
      value: { getUserMedia: vi.fn(async () => makeFakeMediaStream(stopTrack)) },
      configurable: true,
    });
    vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async function (this: HTMLMediaElement) {
      Object.defineProperty(this, "readyState", { value: 4, configurable: true });
      Object.defineProperty(this, "videoWidth", { value: 800, configurable: true });
      Object.defineProperty(this, "videoHeight", { value: 600, configurable: true });
    });
    const clearTimeoutSpy = vi.spyOn(globalThis, "clearTimeout");

    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-scan-qr-btn"]')!.click();
    await vi.waitFor(() => {
      expect(pwaRoot.querySelector('[data-testid="pwa-stop-camera-btn"]')).not.toBeNull();
      expect(createdCanvases.length).toBeGreaterThanOrEqual(1);
    });

    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));

    expect(stopTrack).toHaveBeenCalledTimes(1);
    expect(clearTimeoutSpy).toHaveBeenCalled();
    expect(pwaRoot.querySelector("video.qr-video")).toBeNull();
    expect(createdCanvases.every((c) => c.width === 0 && c.height === 0)).toBe(true);

    pwa.destroy();
    pwaRoot.remove();
  });

  it("(d) decodes QR photo via <input type='file'> with Image/ObjectURL fallback, guaranteed revokeObjectURL, and CSP/emoji hygiene", async () => {
    vi.stubGlobal("BarcodeDetector", undefined);
    vi.stubGlobal("createImageBitmap", undefined);
    Object.defineProperty(navigator, "mediaDevices", { value: undefined, configurable: true });

    const nonPairFrame = encodeQrVersion4LRgba(NON_PAIR_QR);
    const validPairFrame = encodeQrVersion4LRgba(VALID_PAIR_CODE, { invert: true });
    const framesByUrl = new Map<string, RgbaFrame>();
    let nextUrlId = 0;

    const createUrlSpy = vi.spyOn(URL, "createObjectURL").mockImplementation((obj: Blob | MediaSource) => {
      const url = `blob:mynote-qr-test/${++nextUrlId}`;
      const tag = (obj as File).name ?? "";
      if (tag.includes("valid")) {
        framesByUrl.set(url, validPairFrame);
      } else if (tag.includes("nonpair")) {
        framesByUrl.set(url, nonPairFrame);
      }
      return url;
    });
    const revokeUrlSpy = vi.spyOn(URL, "revokeObjectURL").mockImplementation((url: string) => {
      framesByUrl.delete(url);
    });

    class FakeImage {
      width = 0;
      height = 0;
      naturalWidth = 0;
      naturalHeight = 0;
      onload: (() => void) | null = null;
      onerror: ((err: unknown) => void) | null = null;
      private currentSrc = "";
      get src(): string {
        return this.currentSrc;
      }
      set src(val: string) {
        this.currentSrc = val;
        queueMicrotask(() => {
          const frame = framesByUrl.get(val);
          if (!frame) {
            this.onerror?.(new Error("decode error"));
            return;
          }
          this.width = frame.width;
          this.height = frame.height;
          this.naturalWidth = frame.width;
          this.naturalHeight = frame.height;
          this.onload?.();
        });
      }
    }
    vi.stubGlobal("Image", FakeImage);

    const { createdCanvases } = installSoftwareCanvas2d((src) => {
      if (src instanceof FakeImage) {
        return framesByUrl.get(src.src) ?? null;
      }
      return null;
    });

    // Rejects SVG blobs for XSS hygiene without even calling createObjectURL
    const svgBlob = new File(["<svg></svg>"], "evil.svg", { type: "image/svg+xml" });
    expect(await decodePairingQrFromImageBlob(svgBlob)).toBeNull();
    expect(createUrlSpy).not.toHaveBeenCalled();

    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);
    const pwa = new MobilePwaApp(pwaRoot);
    const submitSpy = vi
      .spyOn(pwa as unknown as { handlePairSubmit(code: string, isRefresh: boolean): Promise<void> }, "handlePairSubmit")
      .mockResolvedValue(undefined);
    (pwa as unknown as { render(): void }).render();

    const photoInput = pwaRoot.querySelector<HTMLInputElement>('[data-testid="pwa-qr-photo-input"]')!;
    expect(photoInput.accept).toBe("image/*");

    // 1. Non-pairing QR image -> invalid_qr_image error + revokeObjectURL + input.value cleared
    const badFile = new File([new Uint8Array([1, 2, 3])], "nonpair.png", { type: "image/png" });
    Object.defineProperty(photoInput, "files", { value: [badFile], configurable: true });
    photoInput.dispatchEvent(new Event("change", { bubbles: true }));

    await vi.waitFor(() => {
      const err = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-qr-error"]');
      expect(err?.dataset.errorKind).toBe("invalid_qr_image");
      expect(err?.textContent).toContain("mynote-pair:v1:");
    });
    expect(photoInput.value).toBe("");
    expect(revokeUrlSpy).toHaveBeenCalledTimes(1);
    expect(submitSpy).not.toHaveBeenCalled();

    // 2. Corrupted image -> revokeObjectURL still guaranteed!
    const brokenFile = new File([new Uint8Array([9, 9])], "corrupt.png", { type: "image/png" });
    Object.defineProperty(photoInput, "files", { value: [brokenFile], configurable: true });
    photoInput.dispatchEvent(new Event("change", { bubbles: true }));
    await vi.waitFor(() => expect(revokeUrlSpy).toHaveBeenCalledTimes(2));

    // 3. Valid pairing QR screenshot -> populates input, submits pairing, revokes URL, zeroes canvas
    const goodFile = new File([new Uint8Array([4, 5, 6])], "valid-qr.png", { type: "image/png" });
    Object.defineProperty(photoInput, "files", { value: [goodFile], configurable: true });
    photoInput.dispatchEvent(new Event("change", { bubbles: true }));

    await vi.waitFor(() => expect(submitSpy).toHaveBeenCalledWith(VALID_PAIR_CODE, false));
    expect(pwaRoot.querySelector<HTMLInputElement>('[data-testid="pwa-pair-input"]')?.value).toBe(VALID_PAIR_CODE);
    expect(photoInput.value).toBe("");
    expect(revokeUrlSpy).toHaveBeenCalledTimes(3);
    expect(framesByUrl.size).toBe(0);
    expect(createdCanvases.every((c) => c.width === 0 && c.height === 0)).toBe(true);

    // Zero inline style attributes & zero forbidden emojis across rendered DOM
    for (const el of pwaRoot.querySelectorAll("*")) {
      expect(el.getAttribute("style")).toBeNull();
    }
    const domText = pwaRoot.textContent ?? "";
    for (const emo of FORBIDDEN_EMOJIS) {
      expect(domText).not.toContain(emo);
    }

    pwa.destroy();
    pwaRoot.remove();
  });
});
