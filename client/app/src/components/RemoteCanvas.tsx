import { LoaderCircle, RefreshCw } from "lucide-react";
import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MutableRefObject,
  type PointerEvent as ReactPointerEvent,
  type TouchEvent as ReactTouchEvent,
} from "react";
import type { ClientBridge } from "../api/clientBridge";
import { parseTileDiff } from "../api/wire";
import type {
  RemoteInputEvent,
  ScaleMode,
  VideoFrameMessage,
} from "../types/session";
import { keyboardEventToVk } from "../utils/keyMap";
import { AvcDecoder } from "./avc";
import { sourceRect, type Geometry } from "./displayRegion";
import { TouchViewport } from "./touchViewport";
import {
  computeDrawRect,
  isModifierVk,
  mapPointerButton,
  type DrawRect,
} from "./viewer/viewportMath";
import { accumulateWheelEvent } from "./viewer/wheelAccumulator";

export interface RemoteCanvasHandle {
  focus: () => void;
  captureBlob: (type?: string, quality?: number) => Promise<Blob | null>;
}

interface RemoteCanvasProps {
  region?: Geometry;
  bridge: ClientBridge;
  inputEnabled: boolean;
  scaleMode: ScaleMode;
  zoom: number;
  onTouchZoom?: (zoom: number) => Promise<void>;
  resetView?: number;
  waitingText: string;
  stalledText?: string;
  readOnlyHint: string;
  controlHint: string;
  fullscreenBtnLabel: string;
  exitFullscreenBtnLabel: string;
  embedded?: boolean;
  handleRef?: MutableRefObject<RemoteCanvasHandle | null>;
  onDecodedFrame?: (frame: VideoFrameMessage, decodeMs: number, renderMs: number) => void;
}

type DrawableFrame = ImageBitmap | HTMLImageElement | HTMLCanvasElement | VideoFrame;

export const RemoteCanvas = memo(function RemoteCanvas({
  bridge,
  inputEnabled,
  scaleMode,
  zoom,
  onTouchZoom,
  region,
  resetView,
  waitingText,
  stalledText,
  readOnlyHint,
  controlHint,
  fullscreenBtnLabel,
  exitFullscreenBtnLabel,
  embedded = false,
  handleRef,
  onDecodedFrame,
}: RemoteCanvasProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [touch] = useState(() => new TouchViewport());
  const drawRectRef = useRef<DrawRect>({
    dx: 0,
    dy: 0,
    dw: 1,
    dh: 1,
    srcW: 1920,
    srcH: 1080,
  });
  const latestBitmapRef = useRef<DrawableFrame | null>(null);
  const tileCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const tileCtxRef = useRef<CanvasRenderingContext2D | null>(null);
  const tileBaseSyncedRef = useRef(false);
  const hostCroppedRef = useRef(false);
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null);
  const boundsRef = useRef<DOMRect | null>(null);
  const canvasCssSizeRef = useRef<{ w: number; h: number }>({ w: 0, h: 0 });
  const pendingMoveRef = useRef<{ nx: number; ny: number } | null>(null);
  const lastMoveSentAtRef = useRef(0);
  const moveTimerRef = useRef<number | null>(null);
  const wheelAccumRef = useRef<{ x: number; y: number; lastAt: number }>({
    x: 0,
    y: 0,
    lastAt: 0,
  });
  const hasFrameRef = useRef(false);
  const streamStalledRef = useRef(false);
  const lastFrameAtRef = useRef(0);
  const pressedKeysRef = useRef<Set<number>>(new Set());
  const desktopPanRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const panDragRef = useRef<{ pointerId: number; lastX: number; lastY: number } | null>(null);
  const rafDrawRef = useRef<number | null>(null);
  const onDecodedFrameRef = useRef(onDecodedFrame);
  onDecodedFrameRef.current = onDecodedFrame;

  const [hasFrame, setHasFrame] = useState(false);
  const [streamStalled, setStreamStalled] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [isPanning, setIsPanning] = useState(false);

  const regionId = region?.id;
  const regionX = region?.x;
  const regionY = region?.y;
  const regionW = region?.width;
  const regionH = region?.height;

  useEffect(() => {
    if (!handleRef) return;
    handleRef.current = {
      focus: () => canvasRef.current?.focus({ preventScroll: true }),
      captureBlob: (type = "image/png", quality?: number) =>
        new Promise((resolve) => {
          const canvas = canvasRef.current;
          if (!canvas || !hasFrameRef.current || canvas.width <= 0 || canvas.height <= 0) {
            resolve(null);
            return;
          }
          try {
            canvas.toBlob((blob) => resolve(blob), type, quality);
          } catch {
            resolve(null);
          }
        }),
    };
    return () => {
      handleRef.current = null;
    };
  }, [handleRef]);

  const releaseDrawable = (img: DrawableFrame | null) => {
    if (img && img !== tileCanvasRef.current && "close" in img && typeof img.close === "function") {
      img.close();
    }
  };

  const mobileCanvas = !!onTouchZoom;
  const drawCurrentBitmap = useCallback(() => {
    if (rafDrawRef.current !== null) {
      window.cancelAnimationFrame(rafDrawRef.current);
      rafDrawRef.current = null;
    }
    const canvas = canvasRef.current;
    const bmp = latestBitmapRef.current;
    if (!canvas || !bmp) {
      return;
    }
    const fullW =
      "displayWidth" in bmp
        ? bmp.displayWidth
        : "naturalWidth" in bmp
          ? bmp.naturalWidth
          : bmp.width;
    const fullH =
      "displayHeight" in bmp
        ? bmp.displayHeight
        : "naturalHeight" in bmp
          ? bmp.naturalHeight
          : bmp.height;
    const dpr = window.devicePixelRatio || 1;
    const effectiveRegion: Geometry | undefined =
      hostCroppedRef.current ||
      regionId === undefined ||
      regionX === undefined ||
      regionY === undefined ||
      regionW === undefined ||
      regionH === undefined
        ? undefined
        : { id: regionId, x: regionX, y: regionY, width: regionW, height: regionH };
    const [sx, sy, imgW, imgH] = sourceRect(fullW, fullH, effectiveRegion);
    let cssW = canvasCssSizeRef.current.w;
    let cssH = canvasCssSizeRef.current.h;
    if (cssW <= 0 || cssH <= 0) {
      cssW = canvas.clientWidth || imgW;
      cssH = canvas.clientHeight || imgH;
      if (canvas.clientWidth > 0 && canvas.clientHeight > 0) {
        canvasCssSizeRef.current = { w: canvas.clientWidth, h: canvas.clientHeight };
      }
    }
    const targetW = Math.max(1, Math.round(cssW * dpr));
    const targetH = Math.max(1, Math.round(cssH * dpr));
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    let ctx = ctxRef.current;
    if (!ctx || ctx.canvas !== canvas) {
      // Never request desynchronized:true: on Windows WebView2 and Linux Wayland
      // frameless windows, desynchronized swapchains can detach and freeze canvas updates.
      ctx = canvas.getContext("2d", { alpha: false });
      ctxRef.current = ctx;
    }
    if (!ctx) {
      return;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const rect = computeDrawRect(
      cssW,
      cssH,
      imgW,
      imgH,
      scaleMode,
      touch.zoom ?? zoom,
      dpr,
    );
    if (mobileCanvas) {
      touch.position(rect);
    } else {
      const maxPanX = Math.max(0, -rect.dx);
      const maxPanY = Math.max(0, -rect.dy);
      desktopPanRef.current.x = Math.min(maxPanX, Math.max(-maxPanX, desktopPanRef.current.x));
      desktopPanRef.current.y = Math.min(maxPanY, Math.max(-maxPanY, desktopPanRef.current.y));
      rect.dx += desktopPanRef.current.x;
      rect.dy += desktopPanRef.current.y;
    }
    drawRectRef.current = {
      ...rect,
      srcW: imgW,
      srcH: imgH,
    };
    const fill = mobileCanvas ? "#000" : "#080d16";
    // Only paint letterbox margins instead of filling the full canvas under the frame.
    if (
      rect.dx > 0.5 ||
      rect.dy > 0.5 ||
      rect.dx + rect.dw < cssW - 0.5 ||
      rect.dy + rect.dh < cssH - 0.5
    ) {
      ctx.fillStyle = fill;
      if (rect.dy > 0) ctx.fillRect(0, 0, cssW, rect.dy);
      const bottomY = rect.dy + rect.dh;
      if (bottomY < cssH) ctx.fillRect(0, bottomY, cssW, cssH - bottomY);
      if (rect.dx > 0) ctx.fillRect(0, rect.dy, rect.dx, rect.dh);
      const rightX = rect.dx + rect.dw;
      if (rightX < cssW) ctx.fillRect(rightX, rect.dy, cssW - rightX, rect.dh);
    }
    const isExactScale =
      Math.abs(rect.dw * dpr - imgW) < 0.5 && Math.abs(rect.dh * dpr - imgH) < 0.5;
    ctx.imageSmoothingEnabled = !isExactScale;
    ctx.imageSmoothingQuality = "medium";
    ctx.drawImage(bmp, sx, sy, imgW, imgH, rect.dx, rect.dy, rect.dw, rect.dh);
  }, [scaleMode, zoom, touch, mobileCanvas, regionId, regionX, regionY, regionW, regionH]);

  const drawRef = useRef(drawCurrentBitmap);
  drawRef.current = drawCurrentBitmap;

  const scheduleDraw = useCallback(() => {
    if (typeof window.requestAnimationFrame !== "function") {
      drawRef.current();
      return;
    }
    if (rafDrawRef.current !== null) {
      return;
    }
    rafDrawRef.current = window.requestAnimationFrame(() => {
      rafDrawRef.current = null;
      drawRef.current();
    });
  }, []);

  useEffect(() => {
    touch.reset();
    desktopPanRef.current = { x: 0, y: 0 };
    drawRef.current();
  }, [touch, resetView, scaleMode]);

  useEffect(() => {
    drawCurrentBitmap();
  }, [drawCurrentBitmap]);

  // Mount ResizeObserver and viewport listeners once; delegate to `drawRef.current()` so
  // switching displays, zoom, or scale mode never tears down observers or forces reflow.
  useEffect(() => {
    const container = containerRef.current;
    const canvas = canvasRef.current;
    const onViewportResize = () => {
      boundsRef.current = null;
      if (canvas) {
        canvasCssSizeRef.current = { w: canvas.clientWidth, h: canvas.clientHeight };
      }
      drawRef.current();
    };
    const invalidateBounds = () => {
      boundsRef.current = null;
    };
    window.addEventListener("resize", onViewportResize);
    window.addEventListener("orientationchange", onViewportResize);
    window.addEventListener("scroll", invalidateBounds, true);

    let observer: ResizeObserver | undefined;
    if (typeof ResizeObserver !== "undefined") {
      observer = new ResizeObserver(onViewportResize);
      if (container) {
        observer.observe(container);
      }
      if (canvas) {
        observer.observe(canvas);
      }
    }
    onViewportResize();
    return () => {
      window.removeEventListener("resize", onViewportResize);
      window.removeEventListener("orientationchange", onViewportResize);
      window.removeEventListener("scroll", invalidateBounds, true);
      observer?.disconnect();
      if (rafDrawRef.current !== null) {
        window.cancelAnimationFrame(rafDrawRef.current);
        rafDrawRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    let mounted = true;
    let detach: (() => void) | undefined;
    let failed = false;
    const advertise = (available: boolean) => {
      if (mounted) void bridge.setDecoderAvailable?.(available).catch(() => {});
    };
    const presentDecoded = (
      current: VideoFrameMessage,
      decoded: DrawableFrame,
      decodeMs: number,
      deferPaint: boolean,
    ): boolean => {
      if (!mounted) {
        releaseDrawable(decoded);
        return false;
      }
      hostCroppedRef.current = Boolean(current.stream?.hostCropped);
      if (latestBitmapRef.current !== decoded) {
        releaseDrawable(latestBitmapRef.current);
      }
      latestBitmapRef.current = decoded;
      let renderMs = 0;
      let painted = false;
      if (!deferPaint) {
        const paintStart = performance.now();
        drawRef.current();
        lastPaintAt = performance.now();
        renderMs = lastPaintAt - paintStart;
        painted = true;
      }
      onDecodedFrameRef.current?.(current, decodeMs, renderMs);
      lastFrameAtRef.current = performance.now();
      if (streamStalledRef.current) {
        streamStalledRef.current = false;
        setStreamStalled(false);
      }
      if (!hasFrameRef.current) {
        hasFrameRef.current = true;
        setHasFrame(true);
      }
      return painted;
    };

    const avc = new AvcDecoder<VideoFrameMessage>(
      () => {
        failed = true;
        advertise(false);
      },
      () => {
        if (mounted) void bridge.requestKeyframe?.().catch(() => {});
      },
      (videoFrame, decodeMs, frameMeta) => {
        tileBaseSyncedRef.current = false;
        presentDecoded(frameMeta, videoFrame, decodeMs, false);
      },
    );
    void avc.available().then((supported) => advertise(supported && !failed));

    const decodeBlobFallback = (blob: Blob): Promise<HTMLImageElement> =>
      new Promise((resolve, reject) => {
        const url = URL.createObjectURL(blob);
        const img = new Image();
        img.onload = () => {
          URL.revokeObjectURL(url);
          resolve(img);
        };
        img.onerror = (err) => {
          URL.revokeObjectURL(url);
          reject(err);
        };
        img.src = url;
      });

    const decodeBlob = async (blob: Blob): Promise<ImageBitmap | HTMLImageElement> => {
      if (typeof createImageBitmap === "function") {
        try {
          return await createImageBitmap(blob);
        } catch {
          return decodeBlobFallback(blob);
        }
      }
      return decodeBlobFallback(blob);
    };

    // Preserve ordered delta chains for JPEG-TILES while feeding H.264 directly
    // into the pipelined WebCodecs decoder and keeping latest-only drops for full JPEG.
    let decoding = false;
    let pendingQueue: VideoFrameMessage[] = [];
    let lastPaintAt = 0;
    let streamGen = 0;
    const processFrame = async (frame: VideoFrameMessage) => {
      if (!mounted) return;
      const incomingCodec = frame.stream?.codec;
      if (incomingCodec === "H.264") {
        // Supersede any stale JPEG/tile work and submit directly to pipelined VideoDecoder.
        streamGen += 1;
        pendingQueue = [];
        const isKey = frame.stream?.keyframe !== false;
        if (!isKey && avc.queueSize >= 12) {
          avc.resetForKeyframe();
          return;
        }
        const bytes = frame.encodedBytes;
        const view =
          bytes.buffer instanceof ArrayBuffer
            ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
            : bytes.slice();
        avc.submit(view, isKey, frame);
        return;
      }

      // Host switched to JPEG / JPEG-TILES: clear any pending H.264 stall watchdog cleanly.
      avc.resetStream();

      if (incomingCodec === "JPEG-TILES") {
        if (pendingQueue.length >= 8) {
          pendingQueue = [];
          tileBaseSyncedRef.current = false;
          void bridge.requestKeyframe?.().catch(() => {});
        } else {
          pendingQueue.push(frame);
        }
      } else {
        // Independent full JPEG frame supersedes any older queued JPEG or tile patches.
        pendingQueue = [frame];
      }

      if (decoding) return;
      decoding = true;
      let needsPaint = false;
      try {
        while (mounted && pendingQueue.length > 0) {
          const current = pendingQueue.shift()!;
          const myGen = ++streamGen;
          const bytes = current.encodedBytes;
          // Blob snapshots the view itself. Only shared buffers require a copy.
          const view =
            bytes.buffer instanceof ArrayBuffer
              ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
              : bytes.slice();
          const started = performance.now();
          let decoded: DrawableFrame | null = null;

          if (current.stream?.codec === "JPEG-TILES") {
            const parsed = parseTileDiff(view);
            if (!parsed) {
              tileBaseSyncedRef.current = false;
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            let backing = tileCanvasRef.current;
            if (!tileBaseSyncedRef.current) {
              const base = latestBitmapRef.current;
              const baseW = base
                ? "displayWidth" in base
                  ? base.displayWidth
                  : "naturalWidth" in base
                    ? base.naturalWidth
                    : base.width
                : 0;
              const baseH = base
                ? "displayHeight" in base
                  ? base.displayHeight
                  : "naturalHeight" in base
                    ? base.naturalHeight
                    : base.height
                : 0;
              if (!base || baseW !== parsed.encW || baseH !== parsed.encH) {
                void bridge.requestKeyframe?.().catch(() => {});
                continue;
              }
              if (!backing) {
                backing = document.createElement("canvas");
                tileCanvasRef.current = backing;
                tileCtxRef.current = null;
              }
              if (backing.width !== parsed.encW || backing.height !== parsed.encH) {
                backing.width = parsed.encW;
                backing.height = parsed.encH;
              }
              let initCtx = tileCtxRef.current;
              if (!initCtx || initCtx.canvas !== backing) {
                initCtx = backing.getContext("2d", { alpha: false });
                tileCtxRef.current = initCtx;
              }
              if (!initCtx) {
                void bridge.requestKeyframe?.().catch(() => {});
                continue;
              }
              initCtx.drawImage(base, 0, 0, parsed.encW, parsed.encH);
              tileBaseSyncedRef.current = true;
            }
            if (!backing || backing.width !== parsed.encW || backing.height !== parsed.encH) {
              tileBaseSyncedRef.current = false;
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            let tctx = tileCtxRef.current;
            if (!tctx || tctx.canvas !== backing) {
              tctx = backing.getContext("2d", { alpha: false });
              tileCtxRef.current = tctx;
            }
            if (!tctx) {
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            const imgs = await Promise.all(
              parsed.patches.map((p) =>
                decodeBlob(new Blob([p.bytes], { type: "image/jpeg" })).catch(() => null),
              ),
            );
            if (!mounted || myGen !== streamGen) {
              for (const img of imgs) releaseDrawable(img);
              if (!mounted) break;
              continue;
            }
            let ok = true;
            for (let i = 0; i < imgs.length; i++) {
              const img = imgs[i];
              if (!img) {
                ok = false;
                continue;
              }
              const p = parsed.patches[i];
              tctx.drawImage(img, p.x, p.y, p.w, p.h);
              releaseDrawable(img);
            }
            if (!ok) {
              tileBaseSyncedRef.current = false;
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            decoded = backing;
          } else {
            const img = await decodeBlob(new Blob([view], { type: "image/jpeg" })).catch(
              () => null,
            );
            if (!mounted || myGen !== streamGen) {
              releaseDrawable(img);
              if (!mounted) break;
              continue;
            }
            if (img) {
              tileBaseSyncedRef.current = false;
            }
            decoded = img;
          }

          if (!decoded) continue;
          const ready = performance.now();
          // If more JPEG-TILES frames are already queued within the same paint turn,
          // apply them before blitting so micro-bursts paint once instead of thrashing GPU.
          const coalesceBurst =
            pendingQueue.length > 0 &&
            ready - lastPaintAt < 12 &&
            pendingQueue[0].stream?.codec === "JPEG-TILES";
          const painted = presentDecoded(current, decoded, ready - started, coalesceBurst);
          needsPaint = !painted;
        }
        if (mounted && needsPaint) {
          drawRef.current();
          lastPaintAt = performance.now();
        }
      } finally {
        decoding = false;
      }
    };

    const stallWatchdog = window.setInterval(() => {
      if (
        hasFrameRef.current &&
        lastFrameAtRef.current > 0 &&
        performance.now() - lastFrameAtRef.current > 6000 &&
        !streamStalledRef.current
      ) {
        streamStalledRef.current = true;
        setStreamStalled(true);
      }
    }, 2000);

    bridge
      .attachVideoChannel((frame) => {
        void processFrame(frame);
      })
      .then((unsub) => {
        if (mounted) {
          detach = unsub;
        } else {
          unsub();
        }
      })
      .catch(() => {});

    return () => {
      mounted = false;
      window.clearInterval(stallWatchdog);
      avc.close();
      pendingQueue = [];
      tileBaseSyncedRef.current = false;
      tileCtxRef.current = null;
      tileCanvasRef.current = null;
      hostCroppedRef.current = false;
      hasFrameRef.current = false;
      streamStalledRef.current = false;
      setHasFrame(false);
      setStreamStalled(false);
      detach?.();
      releaseDrawable(latestBitmapRef.current);
      latestBitmapRef.current = null;
    };
  }, [bridge]);

  useEffect(() => {
    const handleBlurOrHidden = () => {
      pendingMoveRef.current = null;
      panDragRef.current = null;
      setIsPanning(false);
      pressedKeysRef.current.clear();
      touch.cancel();
      drawRef.current();
      if (inputEnabled) {
        void bridge.releaseAllInputs().catch(() => {});
      }
    };
    const onVisibility = () => {
      if (document.hidden) {
        handleBlurOrHidden();
      }
    };
    const onFsChange = () => {
      boundsRef.current = null;
      pressedKeysRef.current.clear();
      setIsFullscreen(document.fullscreenElement === containerRef.current);
      if (inputEnabled) {
        void bridge.releaseAllInputs().catch(() => {});
      }
    };
    window.addEventListener("blur", handleBlurOrHidden);
    document.addEventListener("visibilitychange", onVisibility);
    document.addEventListener("fullscreenchange", onFsChange);
    return () => {
      pendingMoveRef.current = null;
      panDragRef.current = null;
      pressedKeysRef.current.clear();
      touch.cancel();
      window.removeEventListener("blur", handleBlurOrHidden);
      document.removeEventListener("visibilitychange", onVisibility);
      document.removeEventListener("fullscreenchange", onFsChange);
      if (moveTimerRef.current !== null) {
        window.clearTimeout(moveTimerRef.current);
        moveTimerRef.current = null;
      }
    };
  }, [bridge, inputEnabled, touch]);

  const sendInput = useCallback(
    (ev: RemoteInputEvent) => {
      if (!inputEnabled) {
        return;
      }
      void bridge
        .sendRemoteInput(ev.kind === "pointer_move" ? { ...ev, monitor_id: regionId ?? 1 } : ev)
        .catch(() => {});
    },
    [bridge, inputEnabled, regionId],
  );

  // Attach native non-passive wheel listener so e.preventDefault() works without console warnings.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const onWheel = (e: WheelEvent) => {
      if (!inputEnabled) {
        return;
      }
      e.preventDefault();
      const { dx, dy } = accumulateWheelEvent(wheelAccumRef.current, e, performance.now());
      if (dx !== 0 || dy !== 0) {
        sendInput({ kind: "pointer_scroll", dx, dy });
      }
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    return () => canvas.removeEventListener("wheel", onWheel);
  }, [inputEnabled, sendInput]);

  const getCachedBounds = (el: HTMLCanvasElement, refresh = false): DOMRect => {
    let bounds = refresh ? null : boundsRef.current;
    if (!bounds || bounds.width <= 0 || bounds.height <= 0) {
      const measured = el.getBoundingClientRect();
      if (measured.width > 0 && measured.height > 0) {
        boundsRef.current = measured;
      }
      bounds = measured;
    }
    return bounds;
  };

  const handleTouch = (e: ReactTouchEvent<HTMLCanvasElement>) => {
    if (!onTouchZoom || !hasFrame) return;
    const bounds = getCachedBounds(e.currentTarget, e.type === "touchstart");
    const points = Array.from(e.touches, (p) => ({
      x: p.clientX - bounds.left,
      y: p.clientY - bounds.top,
    }));
    touch.update(e.type, points, e.timeStamp, drawRectRef.current, zoom, sendInput);
    if (!points.length && touch.zoom !== undefined) {
      const next = touch.zoom;
      // Retain touch.zoom until the async zoom update settles so pan isn't prematurely clamped to 0.
      void onTouchZoom(next).finally(() => {
        if (touch.zoom === next) {
          touch.zoom = undefined;
        }
        scheduleDraw();
      });
    } else if (touch.zoom !== undefined || e.type === "touchcancel") {
      scheduleDraw();
    }
  };

  const getPointerCoords = (
    e: ReactPointerEvent<HTMLCanvasElement>,
  ): { cx: number; cy: number; inside: boolean; nx: number; ny: number } | null => {
    const canvas = canvasRef.current;
    if (!canvas) {
      return null;
    }
    const bounds = getCachedBounds(canvas);
    const cx = e.clientX - bounds.left;
    const cy = e.clientY - bounds.top;
    const { dx, dy, dw, dh } = drawRectRef.current;
    if (dw <= 0 || dh <= 0) {
      return null;
    }
    const inside = cx >= dx && cx <= dx + dw && cy >= dy && cy <= dy + dh;
    const nx = Math.min(1, Math.max(0, (cx - dx) / dw));
    const ny = Math.min(1, Math.max(0, (cy - dy) / dh));
    return { cx, cy, inside, nx, ny };
  };

  const canDesktopPan = () => {
    if (mobileCanvas) return false;
    const css = canvasCssSizeRef.current;
    const rect = drawRectRef.current;
    return rect.dw > css.w + 1 || rect.dh > css.h + 1;
  };

  const flushMove = () => {
    if (moveTimerRef.current !== null) {
      window.clearTimeout(moveTimerRef.current);
      moveTimerRef.current = null;
    }
    const point = pendingMoveRef.current;
    pendingMoveRef.current = null;
    if (!point) return;
    lastMoveSentAtRef.current = performance.now();
    sendInput({ kind: "pointer_move", norm_x: point.nx, norm_y: point.ny, monitor_id: 1 });
  };

  const handlePointerMove = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (onTouchZoom && e.pointerType === "touch") return;
    if (panDragRef.current && panDragRef.current.pointerId === e.pointerId) {
      const deltaX = e.clientX - panDragRef.current.lastX;
      const deltaY = e.clientY - panDragRef.current.lastY;
      panDragRef.current.lastX = e.clientX;
      panDragRef.current.lastY = e.clientY;
      desktopPanRef.current.x += deltaX;
      desktopPanRef.current.y += deltaY;
      scheduleDraw();
      return;
    }
    if (!inputEnabled) return;
    const coords = getPointerCoords(e);
    if (!coords) return;
    pendingMoveRef.current = { nx: coords.nx, ny: coords.ny };
    // Cap high-polling mice at 125 Hz while preserving the final drag position.
    const wait = 8 - (performance.now() - lastMoveSentAtRef.current);
    if (wait <= 0) flushMove();
    else if (moveTimerRef.current === null) {
      moveTimerRef.current = window.setTimeout(flushMove, Math.ceil(wait));
    }
  };

  const handlePointerDown = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (onTouchZoom && e.pointerType === "touch") return;
    getCachedBounds(e.currentTarget, true);
    e.preventDefault();
    canvasRef.current?.focus({ preventScroll: true });
    // Suppress browser back/forward side buttons.
    if (e.button === 3 || e.button === 4) {
      return;
    }
    // Desktop pan when zoomed/actual viewport overflows (plain drag in view-only, Ctrl+Alt+drag in control).
    if (e.button === 0 && canDesktopPan() && (!inputEnabled || (e.ctrlKey && e.altKey))) {
      panDragRef.current = { pointerId: e.pointerId, lastX: e.clientX, lastY: e.clientY };
      setIsPanning(true);
      try {
        if (typeof e.pointerId === "number") {
          e.currentTarget.setPointerCapture?.(e.pointerId);
        }
      } catch {
        // Ignore synthetic/unsupported pointer capture errors
      }
      return;
    }
    if (!inputEnabled) {
      return;
    }
    const coords = getPointerCoords(e);
    if (hasFrameRef.current && coords && !coords.inside) {
      // Clicking black letterbox margins focuses the canvas without clicking remote desktop edges.
      return;
    }
    try {
      if (typeof e.pointerId === "number") {
        e.currentTarget.setPointerCapture?.(e.pointerId);
      }
    } catch {
      // Ignore synthetic/unsupported pointer capture errors
    }
    pendingMoveRef.current = coords ? { nx: coords.nx, ny: coords.ny } : null;
    flushMove();
    const btn = e.pointerType === "touch" ? "left" : mapPointerButton(e.button);
    if (btn) {
      sendInput({ kind: "pointer_button", button: btn, pressed: true });
    }
  };

  const handlePointerUp = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (onTouchZoom && e.pointerType === "touch") return;
    try {
      if (typeof e.pointerId === "number" && e.currentTarget.hasPointerCapture?.(e.pointerId)) {
        e.currentTarget.releasePointerCapture?.(e.pointerId);
      }
    } catch {
      // Ignore pointer capture release errors
    }
    if (panDragRef.current && panDragRef.current.pointerId === e.pointerId) {
      panDragRef.current = null;
      setIsPanning(false);
      return;
    }
    if (!inputEnabled) {
      return;
    }
    const btn = e.pointerType === "touch" ? "left" : mapPointerButton(e.button);
    if (btn) {
      const coords = getPointerCoords(e);
      if (coords) {
        pendingMoveRef.current = { nx: coords.nx, ny: coords.ny };
      }
      flushMove();
      sendInput({ kind: "pointer_button", button: btn, pressed: false });
    }
  };

  const handlePointerCancel = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (onTouchZoom && e.pointerType === "touch") return;
    try {
      if (typeof e.pointerId === "number" && e.currentTarget.hasPointerCapture?.(e.pointerId)) {
        e.currentTarget.releasePointerCapture?.(e.pointerId);
      }
    } catch {
      // Ignore pointer capture release errors
    }
    panDragRef.current = null;
    setIsPanning(false);
    pendingMoveRef.current = null;
    if (inputEnabled) {
      void bridge.releaseAllInputs().catch(() => {});
    }
  };

  const handleKeyDown = (e: ReactKeyboardEvent<HTMLCanvasElement>) => {
    if (!inputEnabled) {
      return;
    }
    if (e.nativeEvent.isComposing || e.key === "Process" || e.keyCode === 229) {
      return;
    }
    const vk = keyboardEventToVk(e.code, e.key);
    if (vk !== null) {
      e.preventDefault();
      pressedKeysRef.current.add(vk);
      // Forward OS key-repeat for non-modifier keys (e.g. Backspace/Arrows on Windows SendInput)
      // while filtering redundant modifier key repeats.
      if (!e.repeat || !isModifierVk(vk)) {
        sendInput({ kind: "key", code: vk, pressed: true });
      }
    }
  };

  const handleKeyUp = (e: ReactKeyboardEvent<HTMLCanvasElement>) => {
    if (!inputEnabled) {
      return;
    }
    if (e.nativeEvent.isComposing || e.key === "Process" || e.keyCode === 229) {
      return;
    }
    const vk = keyboardEventToVk(e.code, e.key);
    if (vk !== null) {
      e.preventDefault();
      pressedKeysRef.current.delete(vk);
      sendInput({ kind: "key", code: vk, pressed: false });
      // On macOS/some desktops, releasing Meta swallows keyup for keys pressed during Meta+Key.
      if (vk === 0x5b || vk === 0x5c) {
        for (const held of Array.from(pressedKeysRef.current)) {
          if (!isModifierVk(held)) {
            pressedKeysRef.current.delete(held);
            sendInput({ kind: "key", code: held, pressed: false });
          }
        }
      }
    }
  };

  const toggleFullscreen = async () => {
    const el = containerRef.current;
    if (!el) {
      return;
    }
    try {
      if (document.fullscreenElement === el) {
        await document.exitFullscreen();
      } else {
        await el.requestFullscreen();
      }
    } catch {
      // Ignore fullscreen denial
    }
  };

  return (
    <div ref={containerRef} className="uu-remote-stage-wrap">
      {!embedded && (
        <div className="uu-canvas-toolbar">
          <span className="uu-canvas-hint">
            {inputEnabled ? controlHint : readOnlyHint}
          </span>
          <button type="button" onClick={() => void toggleFullscreen()}>
            {isFullscreen ? exitFullscreenBtnLabel : fullscreenBtnLabel}
          </button>
        </div>
      )}
      <div className="uu-canvas-frame">
        <canvas
          ref={canvasRef}
          tabIndex={0}
          aria-label={inputEnabled ? controlHint : readOnlyHint}
          className={`uu-remote-canvas${inputEnabled ? " is-interactive" : ""}${isPanning ? " is-panning" : ""}`}
          onTouchStart={handleTouch}
          onTouchMove={handleTouch}
          onTouchEnd={handleTouch}
          onTouchCancel={handleTouch}
          onPointerMove={handlePointerMove}
          onPointerDown={handlePointerDown}
          onPointerUp={handlePointerUp}
          onPointerCancel={handlePointerCancel}
          onAuxClick={(e) => e.preventDefault()}
          onBlur={() => {
            pendingMoveRef.current = null;
            panDragRef.current = null;
            setIsPanning(false);
            pressedKeysRef.current.clear();
            if (inputEnabled) void bridge.releaseAllInputs().catch(() => {});
          }}
          onKeyDown={handleKeyDown}
          onKeyUp={handleKeyUp}
          onContextMenu={(e) => e.preventDefault()}
        />
        {!hasFrame && (
          <div className="uu-canvas-overlay">
            <div className="uu-canvas-waiting">
              <LoaderCircle className="spinner" size={24} aria-hidden="true" />
              <span>{waitingText}</span>
            </div>
          </div>
        )}
        {hasFrame && streamStalled && stalledText && (
          <button
            type="button"
            className="uu-canvas-stall-pill"
            onClick={() => {
              streamStalledRef.current = false;
              setStreamStalled(false);
              lastFrameAtRef.current = performance.now();
              void bridge.requestKeyframe?.().catch(() => {});
            }}
          >
            <RefreshCw size={14} aria-hidden="true" />
            <span>{stalledText}</span>
          </button>
        )}
      </div>
    </div>
  );
});
