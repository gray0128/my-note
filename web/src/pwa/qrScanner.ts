import type { MessageKey } from "../i18n";

export const PAIRING_CODE_PREFIX = "mynote-pair:v1:";
export const MAX_VIDEO_SCAN_DIM = 640;
const PHOTO_SCAN_DIMS = [1024, 1600] as const;
const SCAN_INTERVAL_MS = 180;

export type PairingCode = string & { readonly __brand: "PairingCode" };

export type QrScanErrorKind =
  | "insecure_context"
  | "permission_denied"
  | "no_camera"
  | "camera_unavailable"
  | "invalid_qr_image";

export interface NativeBarcodeHit {
  readonly rawValue?: string;
}

export interface NativeBarcodeDetector {
  detect(source: ImageBitmapSource): Promise<readonly NativeBarcodeHit[]>;
}

interface NativeBarcodeDetectorConstructor {
  new (options?: { formats?: string[] }): NativeBarcodeDetector;
  getSupportedFormats?: () => Promise<readonly string[]>;
}

type JsQrFn = typeof import("jsqr").default;

let jsQrPromise: Promise<JsQrFn> | null = null;

/** Lazily load the `jsqr` decoder chunk only when native `BarcodeDetector` is unavailable or photo fallback runs. */
export function loadJsQr(): Promise<JsQrFn> {
  if (!jsQrPromise) {
    jsQrPromise = import("jsqr")
      .then((mod) => mod.default)
      .catch((err: unknown) => {
        jsQrPromise = null;
        throw err;
      });
  }
  return jsQrPromise;
}

export function isPairingCode(input: unknown): input is PairingCode {
  return (
    typeof input === "string" &&
    input.startsWith(PAIRING_CODE_PREFIX) &&
    input.length > PAIRING_CODE_PREFIX.length &&
    !/\s/.test(input)
  );
}

/** Parse and validate an untrusted QR payload at the boundary; accepts ONLY `mynote-pair:v1:...`. */
export function parsePairingCodePayload(raw: string | null | undefined): PairingCode | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return isPairingCode(trimmed) ? trimmed : null;
}

export function qrErrorMessageKey(kind: QrScanErrorKind): MessageKey {
  switch (kind) {
    case "insecure_context":
      return "pwa.qrInsecureContext";
    case "permission_denied":
      return "pwa.qrDenied";
    case "no_camera":
      return "pwa.qrNoCamera";
    case "camera_unavailable":
      return "pwa.qrUnavailable";
    case "invalid_qr_image":
      return "pwa.qrPhotoInvalid";
    default: {
      const _exhaustive: never = kind;
      return _exhaustive;
    }
  }
}

export interface CameraEnvSnapshot {
  readonly isSecureContext?: boolean;
  readonly protocol?: string;
  readonly hostname?: string;
  readonly mediaDevices?: Pick<MediaDevices, "getUserMedia"> | null;
}

function snapshotCameraEnv(): CameraEnvSnapshot {
  const hasWindow = typeof window !== "undefined";
  const hasNav = typeof navigator !== "undefined";
  return {
    isSecureContext: hasWindow ? window.isSecureContext : undefined,
    protocol: hasWindow ? window.location?.protocol : undefined,
    hostname: hasWindow ? window.location?.hostname : undefined,
    mediaDevices: hasNav ? navigator.mediaDevices : undefined,
  };
}

export function isLoopbackHost(hostname: string | undefined): boolean {
  if (!hostname) return false;
  const h = hostname.toLowerCase();
  return (
    h === "localhost" ||
    h === "127.0.0.1" ||
    h === "::1" ||
    h === "[::1]" ||
    h.endsWith(".localhost")
  );
}

export function isSecureCameraEnv(env: CameraEnvSnapshot = snapshotCameraEnv()): boolean {
  if (typeof env.isSecureContext === "boolean") {
    return env.isSecureContext;
  }
  const proto = (env.protocol ?? "").toLowerCase();
  if (proto === "https:" || proto === "about:" || proto === "file:") {
    return true;
  }
  if (proto === "http:") {
    return isLoopbackHost(env.hostname);
  }
  return true;
}

export function detectCameraPrecheckError(
  env: CameraEnvSnapshot = snapshotCameraEnv(),
): QrScanErrorKind | null {
  if (!isSecureCameraEnv(env)) {
    return "insecure_context";
  }
  if (!env.mediaDevices || typeof env.mediaDevices.getUserMedia !== "function") {
    if ((env.protocol ?? "").toLowerCase() === "http:" && !isLoopbackHost(env.hostname)) {
      return "insecure_context";
    }
    return "camera_unavailable";
  }
  return null;
}

export function classifyCameraAccessError(
  err: unknown,
  env: CameraEnvSnapshot = snapshotCameraEnv(),
): QrScanErrorKind {
  if (!isSecureCameraEnv(env)) {
    return "insecure_context";
  }
  const name =
    err && typeof err === "object" && "name" in err && typeof err.name === "string"
      ? err.name
      : "";
  if (name === "NotAllowedError" || name === "PermissionDeniedError" || name === "SecurityError") {
    return "permission_denied";
  }
  if (name === "NotFoundError" || name === "DevicesNotFoundError" || name === "OverconstrainedError") {
    return "no_camera";
  }
  return "camera_unavailable";
}

export function computeBoundedDimensions(
  srcWidth: number,
  srcHeight: number,
  maxDim = MAX_VIDEO_SCAN_DIM,
): { width: number; height: number } {
  const w = Math.max(1, Math.floor(srcWidth));
  const h = Math.max(1, Math.floor(srcHeight));
  const largest = Math.max(w, h);
  if (largest <= maxDim) {
    return { width: w, height: h };
  }
  const scale = maxDim / largest;
  return {
    width: Math.max(1, Math.round(w * scale)),
    height: Math.max(1, Math.round(h * scale)),
  };
}

export function releaseCanvas(canvas: HTMLCanvasElement | null | undefined): void {
  if (!canvas) return;
  canvas.width = 0;
  canvas.height = 0;
}

function get2dReadbackContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D | null {
  try {
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (ctx) return ctx;
  } catch {
    // Fall back for minimal DOM shims that reject context attributes
  }
  return canvas.getContext("2d");
}

/** Instantiate native `BarcodeDetector` only when present AND confirmed to support `'qr_code'`. */
export async function createNativeQrDetector(): Promise<NativeBarcodeDetector | null> {
  const rawCtor = (globalThis as { BarcodeDetector?: unknown }).BarcodeDetector;
  if (typeof rawCtor !== "function") return null;
  const Ctor = rawCtor as NativeBarcodeDetectorConstructor;
  try {
    if (typeof Ctor.getSupportedFormats === "function") {
      const supported = await Ctor.getSupportedFormats();
      if (!Array.isArray(supported) || !supported.includes("qr_code")) {
        return null;
      }
    }
    return new Ctor({ formats: ["qr_code"] });
  } catch {
    return null;
  }
}

/** Decode an RGBA pixel buffer via lazy `jsQR` (`attemptBoth` handles dark/inverted screenshots). */
export async function decodePairingQrFromRgba(
  data: Uint8ClampedArray,
  width: number,
  height: number,
): Promise<PairingCode | null> {
  if (width <= 0 || height <= 0 || data.length < width * height * 4) {
    return null;
  }
  const jsQR = await loadJsQr();
  const hit = jsQR(data, width, height, { inversionAttempts: "attemptBoth" });
  return parsePairingCodePayload(hit?.data);
}

interface DecodedImageDrawable {
  readonly width: number;
  readonly height: number;
  readonly source: ImageBitmapSource;
  draw(ctx: CanvasRenderingContext2D, targetWidth: number, targetHeight: number): void;
  close(): void;
}

async function decodeImageBlobForQr(blob: Blob): Promise<DecodedImageDrawable | null> {
  if (typeof createImageBitmap === "function") {
    try {
      const bmp = await createImageBitmap(blob);
      if (bmp.width > 0 && bmp.height > 0) {
        return {
          width: bmp.width,
          height: bmp.height,
          source: bmp,
          draw: (ctx, w, h) => ctx.drawImage(bmp, 0, 0, w, h),
          close: () => {
            try {
              bmp.close();
            } catch {
              // ignore close error
            }
          },
        };
      }
      try {
        bmp.close();
      } catch {
        // ignore
      }
    } catch {
      // Fall through to HTMLImageElement + URL.createObjectURL
    }
  }

  if (typeof Image === "undefined" || typeof URL?.createObjectURL !== "function") {
    return null;
  }
  const objUrl = URL.createObjectURL(blob);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("QR image load failed"));
      el.src = objUrl;
    });
    const width = img.naturalWidth || img.width;
    const height = img.naturalHeight || img.height;
    if (width <= 0 || height <= 0) {
      URL.revokeObjectURL(objUrl);
      return null;
    }
    return {
      width,
      height,
      source: img,
      draw: (ctx, w, h) => ctx.drawImage(img, 0, 0, w, h),
      close: () => URL.revokeObjectURL(objUrl),
    };
  } catch {
    URL.revokeObjectURL(objUrl);
    return null;
  }
}

/**
 * Decode a user-selected camera photo or QR screenshot locally in memory.
 * Rejects SVG inputs for XSS hygiene, cleans up `ImageBitmap` / `ObjectURL`, and zeroes offscreen canvas dimensions.
 */
export async function decodePairingQrFromImageBlob(
  blob: Blob,
  opts?: { createCanvas?: () => HTMLCanvasElement },
): Promise<PairingCode | null> {
  if (!blob || blob.size <= 0 || typeof document === "undefined") {
    return null;
  }
  const normMime = (blob.type ?? "").split(";")[0].trim().toLowerCase();
  if (normMime === "image/svg+xml" || normMime.includes("svg")) {
    return null;
  }

  const decoded = await decodeImageBlobForQr(blob);
  if (!decoded) return null;

  try {
    const nativeDetector = await createNativeQrDetector();
    if (nativeDetector) {
      try {
        const hits = await nativeDetector.detect(decoded.source);
        for (const h of hits) {
          const code = parsePairingCodePayload(h.rawValue);
          if (code) return code;
        }
      } catch {
        // Fall through to lazy jsQR offscreen canvas decode
      }
    }

    const jsQR = await loadJsQr();
    const canvas = (opts?.createCanvas ?? (() => document.createElement("canvas")))();
    try {
      const maxOriginal = Math.max(decoded.width, decoded.height);
      const passes = maxOriginal > PHOTO_SCAN_DIMS[0] ? PHOTO_SCAN_DIMS : [PHOTO_SCAN_DIMS[0]];
      for (const maxDim of passes) {
        const { width, height } = computeBoundedDimensions(decoded.width, decoded.height, maxDim);
        canvas.width = width;
        canvas.height = height;
        const ctx = get2dReadbackContext(canvas);
        if (!ctx) return null;
        ctx.clearRect(0, 0, width, height);
        decoded.draw(ctx, width, height);
        const imageData = ctx.getImageData(0, 0, width, height);
        const hit = jsQR(imageData.data, width, height, { inversionAttempts: "attemptBoth" });
        const code = parsePairingCodePayload(hit?.data);
        if (code) return code;
      }
      return null;
    } finally {
      releaseCanvas(canvas);
    }
  } finally {
    decoded.close();
  }
}

export interface QrScannerController {
  stop(): void;
  readonly isStopped: () => boolean;
}

export interface LiveQrScannerOptions {
  readonly host: HTMLElement;
  readonly stopButtonLabel: string;
  readonly isPageHidden?: () => boolean;
  readonly onDetected: (code: PairingCode) => void | Promise<void>;
  readonly onError: (kind: QrScanErrorKind) => void;
  readonly onStop?: () => void;
  readonly createCanvas?: () => HTMLCanvasElement;
}

/**
 * Start live rear-camera QR scanning inside `options.host`.
 * Prefers native `BarcodeDetector` when `'qr_code'` is supported; otherwise lazily loads `jsqr`
 * and scans bounded (`<= 640px`) offscreen `<canvas>` frames with idempotent stream/timer/canvas teardown.
 */
export function startLiveQrScanner(options: LiveQrScannerOptions): QrScannerController {
  const checkHidden =
    options.isPageHidden ?? (() => typeof document !== "undefined" && document.visibilityState === "hidden");

  let stopped = false;
  let stream: MediaStream | null = null;
  let video: HTMLVideoElement | null = null;
  let canvas: HTMLCanvasElement | null = null;
  let timerId: ReturnType<typeof setTimeout> | null = null;
  let rafId: number | null = null;

  const stop = (): void => {
    if (stopped) return;
    stopped = true;
    if (timerId !== null) {
      globalThis.clearTimeout(timerId);
      timerId = null;
    }
    if (rafId !== null && typeof globalThis.cancelAnimationFrame === "function") {
      globalThis.cancelAnimationFrame(rafId);
      rafId = null;
    }
    if (video) {
      try {
        video.pause();
      } catch {
        // ignore
      }
      video.srcObject = null;
      video.remove();
      video = null;
    }
    if (stream) {
      for (const track of stream.getTracks()) {
        try {
          track.stop();
        } catch {
          // ignore
        }
      }
      stream = null;
    }
    releaseCanvas(canvas);
    canvas = null;
  };

  options.host.replaceChildren();
  const precheckError = detectCameraPrecheckError();
  if (precheckError) {
    stopped = true;
    options.onError(precheckError);
    return { stop, isStopped: () => stopped };
  }

  const HAVE_CURRENT_DATA =
    typeof HTMLMediaElement !== "undefined" && typeof HTMLMediaElement.HAVE_CURRENT_DATA === "number"
      ? HTMLMediaElement.HAVE_CURRENT_DATA
      : 2;

  void (async () => {
    let acquired: MediaStream;
    try {
      acquired = await navigator.mediaDevices.getUserMedia({
        audio: false,
        video: { facingMode: { ideal: "environment" } },
      });
    } catch (err) {
      if (stopped) return;
      stop();
      options.onError(classifyCameraAccessError(err));
      return;
    }

    if (stopped || checkHidden()) {
      for (const track of acquired.getTracks()) {
        try {
          track.stop();
        } catch {
          // ignore
        }
      }
      stop();
      return;
    }
    stream = acquired;

    const vid = document.createElement("video");
    vid.className = "qr-video";
    vid.playsInline = true;
    vid.setAttribute("playsinline", "");
    vid.muted = true;
    vid.setAttribute("muted", "");
    video = vid;

    try {
      vid.srcObject = stream;
      await vid.play();
    } catch (err) {
      if (stopped) return;
      stop();
      options.onError(classifyCameraAccessError(err));
      return;
    }

    if (stopped || checkHidden()) {
      stop();
      return;
    }

    let nativeDetector = await createNativeQrDetector();
    let jsQrFn: JsQrFn | null = null;
    if (!nativeDetector) {
      try {
        jsQrFn = await loadJsQr();
      } catch {
        if (!stopped) {
          stop();
          options.onError("camera_unavailable");
        }
        return;
      }
    }

    if (stopped || checkHidden()) {
      stop();
      return;
    }

    if (!nativeDetector) {
      canvas = (options.createCanvas ?? (() => document.createElement("canvas")))();
    }

    const wrap = document.createElement("div");
    wrap.className = "pwa-qr-live";
    wrap.dataset.testid = "pwa-qr-live";
    const stopBtn = document.createElement("button");
    stopBtn.type = "button";
    stopBtn.className = "btn btn-sm";
    stopBtn.dataset.testid = "pwa-stop-camera-btn";
    stopBtn.textContent = options.stopButtonLabel;
    stopBtn.addEventListener("click", () => {
      stop();
      options.host.replaceChildren();
      options.onStop?.();
    });
    wrap.append(vid, stopBtn);
    options.host.replaceChildren(wrap);

    const scanFrame = async (): Promise<void> => {
      if (stopped || !video || !stream) return;
      if (checkHidden()) {
        stop();
        options.host.replaceChildren();
        return;
      }

      if (video.readyState >= HAVE_CURRENT_DATA) {
        let detectedCode: PairingCode | null = null;

        if (nativeDetector) {
          try {
            const hits = await nativeDetector.detect(video);
            for (const h of hits) {
              const parsed = parsePairingCodePayload(h.rawValue);
              if (parsed) {
                detectedCode = parsed;
                break;
              }
            }
          } catch {
            // Native BarcodeDetector threw at runtime; downgrade cleanly to lazy jsQR
            nativeDetector = null;
            try {
              jsQrFn = await loadJsQr();
              if (!stopped && !canvas) {
                canvas = (options.createCanvas ?? (() => document.createElement("canvas")))();
              }
            } catch {
              if (!stopped) {
                stop();
                options.host.replaceChildren();
                options.onError("camera_unavailable");
              }
              return;
            }
          }
        }

        if (!detectedCode && !nativeDetector && jsQrFn && !stopped && video) {
          const vw = video.videoWidth || video.clientWidth;
          const vh = video.videoHeight || video.clientHeight;
          if (vw > 0 && vh > 0) {
            if (!canvas) {
              canvas = (options.createCanvas ?? (() => document.createElement("canvas")))();
            }
            const { width, height } = computeBoundedDimensions(vw, vh, MAX_VIDEO_SCAN_DIM);
            if (canvas.width !== width) canvas.width = width;
            if (canvas.height !== height) canvas.height = height;
            const ctx = get2dReadbackContext(canvas);
            if (ctx) {
              try {
                ctx.drawImage(video, 0, 0, width, height);
                const imageData = ctx.getImageData(0, 0, width, height);
                const hit = jsQrFn(imageData.data, width, height, { inversionAttempts: "attemptBoth" });
                detectedCode = parsePairingCodePayload(hit?.data);
              } catch {
                // Transient video frame read failure; retry on next tick
              }
            }
          }
        }

        if (detectedCode && !stopped) {
          stop();
          options.host.replaceChildren();
          await options.onDetected(detectedCode);
          return;
        }
      }

      if (!stopped) {
        timerId = globalThis.setTimeout(() => {
          timerId = null;
          if (stopped) return;
          if (typeof globalThis.requestAnimationFrame === "function") {
            rafId = globalThis.requestAnimationFrame(() => {
              rafId = null;
              void scanFrame();
            });
          } else {
            void scanFrame();
          }
        }, SCAN_INTERVAL_MS);
      }
    };

    void scanFrame();
  })();

  return {
    stop,
    isStopped: () => stopped,
  };
}
