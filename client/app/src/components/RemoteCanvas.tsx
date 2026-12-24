import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type TouchEvent as ReactTouchEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";
import type { ClientBridge } from "../api/clientBridge";
import type {
  PointerButton,
  RemoteInputEvent,
  ScaleMode,
  VideoFrameMessage,
} from "../types/session";
import { AvcDecoder } from "./avc";
import { TouchViewport } from "./touchViewport";
import { keyboardEventToVk } from "../utils/keyMap";

import { sourceRect, type Geometry } from "./displayRegion";

interface RemoteCanvasProps {
  region?: Geometry;
  bridge: ClientBridge;
  inputEnabled: boolean;
  scaleMode: ScaleMode;
  zoom: number;
  onTouchZoom?: (zoom: number) => Promise<void>;
  resetView?: number;
  waitingText: string;
  readOnlyHint: string;
  controlHint: string;
  fullscreenBtnLabel: string;
  exitFullscreenBtnLabel: string;
  embedded?: boolean;
  onDecodedFrame?: (frame: VideoFrameMessage, decodeMs: number, renderMs: number, video?: VideoFrame) => void;
}

interface DrawRect {
  dx: number;
  dy: number;
  dw: number;
  dh: number;
  srcW: number;
  srcH: number;
}

function computeDrawRect(
  cw: number,
  ch: number,
  srcW: number,
  srcH: number,
  mode: ScaleMode,
  zoom: number,
): DrawRect {
  if (cw <= 0 || ch <= 0 || srcW <= 0 || srcH <= 0) {
    return { dx: 0, dy: 0, dw: cw, dh: ch, srcW: 1, srcH: 1 };
  }
  let baseW = cw;
  let baseH = ch;
  if (mode === "fit") {
    const ratio = Math.min(cw / srcW, ch / srcH);
    baseW = srcW * ratio;
    baseH = srcH * ratio;
  } else if (mode === "actual") {
    baseW = srcW;
    baseH = srcH;
  }
  const dw = baseW * Math.max(1.0, zoom);
  const dh = baseH * Math.max(1.0, zoom);
  const dx = (cw - dw) * 0.5;
  const dy = (ch - dh) * 0.5;
  return { dx, dy, dw, dh, srcW, srcH };
}

function mapPointerButton(button: number): PointerButton | null {
  switch (button) {
    case 0:
      return "left";
    case 1:
      return "middle";
    case 2:
      return "right";
    default:
      return null;
  }
}

export function RemoteCanvas({
  bridge,
  inputEnabled,
  scaleMode,
  zoom,
  onTouchZoom,
  region, resetView,
  waitingText,
  readOnlyHint,
  controlHint,
  fullscreenBtnLabel,
  exitFullscreenBtnLabel,
  embedded = false,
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
  const latestBitmapRef = useRef<ImageBitmap | HTMLImageElement | HTMLCanvasElement | VideoFrame | null>(null);
  const tileCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const hostCroppedRef = useRef(false);
  const ctxRef = useRef<CanvasRenderingContext2D | null>(null);
  const boundsRef = useRef<DOMRect | null>(null);
  const pendingMoveRef = useRef<{ nx: number; ny: number } | null>(null);
  const lastMoveSentAtRef = useRef(0);
  const moveTimerRef = useRef<number | null>(null);

  const [hasFrame, setHasFrame] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);

  const releaseDrawable = (img: ImageBitmap | HTMLImageElement | HTMLCanvasElement | VideoFrame | null) => {
    if (img && img !== tileCanvasRef.current && "close" in img && typeof img.close === "function") {
      img.close();
    }
  };

  const mobileCanvas = !!onTouchZoom;
  const drawCurrentBitmap = useCallback(() => {
    const canvas = canvasRef.current;
    const bmp = latestBitmapRef.current;
    if (!canvas || !bmp) {
      return;
    }
    const fullW = "displayWidth" in bmp ? bmp.displayWidth : "naturalWidth" in bmp ? bmp.naturalWidth : bmp.width;
    const fullH = "displayHeight" in bmp ? bmp.displayHeight : "naturalHeight" in bmp ? bmp.naturalHeight : bmp.height;
    const dpr = window.devicePixelRatio || 1;
    const effectiveRegion = hostCroppedRef.current ? undefined : region;
    const [sx, sy, imgW, imgH] = sourceRect(fullW, fullH, effectiveRegion);
    const cssW = canvas.clientWidth || imgW;
    const cssH = canvas.clientHeight || imgH;
    const targetW = Math.max(1, Math.round(cssW * dpr));
    const targetH = Math.max(1, Math.round(cssH * dpr));
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
      ctxRef.current = null;
    }
    let ctx = ctxRef.current;
    if (!ctx || ctx.canvas !== canvas) {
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
    );
    touch.position(rect);
    drawRectRef.current = {
      ...rect,
      srcW: imgW,
      srcH: imgH,
    };
    const fill = mobileCanvas ? "#000" : "#080d16";
    // Only paint letterbox margins instead of filling the full canvas under the frame.
    if (rect.dx > 0.5 || rect.dy > 0.5 || rect.dx + rect.dw < cssW - 0.5 || rect.dy + rect.dh < cssH - 0.5) {
      ctx.fillStyle = fill;
      if (rect.dy > 0) ctx.fillRect(0, 0, cssW, rect.dy);
      const bottomY = rect.dy + rect.dh;
      if (bottomY < cssH) ctx.fillRect(0, bottomY, cssW, cssH - bottomY);
      if (rect.dx > 0) ctx.fillRect(0, rect.dy, rect.dx, rect.dh);
      const rightX = rect.dx + rect.dw;
      if (rightX < cssW) ctx.fillRect(rightX, rect.dy, cssW - rightX, rect.dh);
    }
    const isExactScale = Math.abs(rect.dw - imgW) < 0.5 && Math.abs(rect.dh - imgH) < 0.5;
    ctx.imageSmoothingEnabled = !isExactScale;
    ctx.imageSmoothingQuality = "low";
    ctx.drawImage(bmp, sx, sy, imgW, imgH, rect.dx, rect.dy, rect.dw, rect.dh);
  }, [scaleMode, zoom, touch, mobileCanvas, region]);

  const drawRef = useRef(drawCurrentBitmap);
  useEffect(() => {
    touch.reset();
    drawRef.current();
  }, [touch, resetView, scaleMode]);

  useEffect(() => {
    drawRef.current = drawCurrentBitmap;
    drawCurrentBitmap();
  }, [drawCurrentBitmap]);

  useEffect(() => {
    const container = containerRef.current;
    const canvas = canvasRef.current;
    const onViewportResize = () => {
      boundsRef.current = null;
      drawCurrentBitmap();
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
    return () => {
      window.removeEventListener("resize", onViewportResize);
      window.removeEventListener("orientationchange", onViewportResize);
      window.removeEventListener("scroll", invalidateBounds, true);
      observer?.disconnect();
    };
  }, [drawCurrentBitmap]);

  useEffect(() => {
    let mounted = true;
    let detach: (() => void) | undefined;
    let failed = false;
    const advertise = (available: boolean) => {
      if (mounted) void bridge.setDecoderAvailable?.(available).catch(() => {});
    };
    const avc = new AvcDecoder(
      () => {
        failed = true;
        advertise(false);
      },
      () => {
        if (mounted) void bridge.requestKeyframe?.().catch(() => {});
      },
    );
    void avc.available().then(supported => advertise(supported && !failed));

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

    const parseTileDiff = (view: Uint8Array) => {
      if (view.byteLength < 10) return null;
      const dv = new DataView(view.buffer, view.byteOffset, view.byteLength);
      if (dv.getUint32(0) !== 0x4e445654) return null; // "NDVT"
      const encW = dv.getUint16(4, true);
      const encH = dv.getUint16(6, true);
      const count = dv.getUint16(8, true);
      if (!encW || !encH || !count || count > 256) return null;
      const patches: { x: number; y: number; w: number; h: number; bytes: Uint8Array<ArrayBuffer> }[] = [];
      let pos = 10;
      for (let i = 0; i < count; i++) {
        if (pos + 12 > view.byteLength) return null;
        const x = dv.getUint16(pos, true);
        const y = dv.getUint16(pos + 2, true);
        const w = dv.getUint16(pos + 4, true);
        const h = dv.getUint16(pos + 6, true);
        const len = dv.getUint32(pos + 8, true);
        pos += 12;
        if (pos + len > view.byteLength) return null;
        const slice = view.subarray(pos, pos + len);
        const bytes = slice.buffer instanceof ArrayBuffer
          ? new Uint8Array(slice.buffer, slice.byteOffset, slice.byteLength)
          : slice.slice();
        patches.push({ x, y, w, h, bytes });
        pos += len;
      }
      return { encW, encH, patches };
    };

    // Keep pending work local to this subscription. A failed decode must
    // still drain the newest arrival, even if the desktop then stays static.
    let decoding = false;
    let pending: VideoFrameMessage | null = null;
    const processFrame = async (frame: VideoFrameMessage) => {
      if (!mounted) return;
      if (pending) {
        const droppedCodec = pending.stream?.codec;
        if (droppedCodec === "H.264") {
          avc.resetForKeyframe();
        } else if (droppedCodec === "JPEG-TILES") {
          void bridge.requestKeyframe?.().catch(() => {});
        }
      }
      pending = frame;
      if (decoding) return;
      decoding = true;
      try {
        while (mounted && pending) {
          const current: VideoFrameMessage = pending;
          pending = null;
          const bytes = current.encodedBytes;
          // Blob snapshots the view itself. Only shared buffers require a copy.
          const view = bytes.buffer instanceof ArrayBuffer
            ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
            : bytes.slice();
          const started = performance.now();
          let decoded: ImageBitmap | HTMLImageElement | HTMLCanvasElement | VideoFrame | null = null;

          if (current.stream?.codec === "H.264") {
            decoded = await avc.decode(view, current.stream.keyframe !== false);
          } else if (current.stream?.codec === "JPEG-TILES") {
            const parsed = parseTileDiff(view);
            const backing = tileCanvasRef.current;
            if (!parsed || !backing || backing.width !== parsed.encW || backing.height !== parsed.encH) {
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            const tctx = backing.getContext("2d", { alpha: false });
            if (!tctx) {
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            const imgs = await Promise.all(
              parsed.patches.map(p => decodeBlob(new Blob([p.bytes], { type: "image/jpeg" })).catch(() => null)),
            );
            if (!mounted) {
              for (const img of imgs) releaseDrawable(img);
              break;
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
              void bridge.requestKeyframe?.().catch(() => {});
              continue;
            }
            decoded = backing;
          } else {
            const img = await decodeBlob(new Blob([view], { type: "image/jpeg" })).catch(() => null);
            if (img && current.stream) {
              const w = "naturalWidth" in img ? img.naturalWidth : img.width;
              const h = "naturalHeight" in img ? img.naturalHeight : img.height;
              if (w > 0 && h > 0) {
                let backing = tileCanvasRef.current;
                if (!backing) {
                  backing = document.createElement("canvas");
                  tileCanvasRef.current = backing;
                }
                if (backing.width !== w || backing.height !== h) {
                  backing.width = w;
                  backing.height = h;
                }
                const tctx = backing.getContext("2d", { alpha: false });
                if (tctx) {
                  tctx.drawImage(img, 0, 0, w, h);
                }
              }
            }
            decoded = img;
          }

          if (!decoded) continue;
          if (!mounted) {
            releaseDrawable(decoded);
            break;
          }
          hostCroppedRef.current = Boolean(current.stream?.hostCropped);
          if (latestBitmapRef.current !== decoded) {
            releaseDrawable(latestBitmapRef.current);
          }
          latestBitmapRef.current = decoded;
          const ready = performance.now();
          drawRef.current();
          onDecodedFrame?.(current, ready - started, performance.now() - ready, "displayWidth" in decoded ? decoded : undefined);
          setHasFrame(true);
        }
      } finally {
        decoding = false;
      }
    };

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
      avc.close();
      pending = null;
      detach?.();
      releaseDrawable(latestBitmapRef.current);
      latestBitmapRef.current = null;
    };
  }, [bridge, onDecodedFrame]);

  useEffect(() => {
    const handleBlurOrHidden = () => {
      pendingMoveRef.current = null;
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
      setIsFullscreen(document.fullscreenElement === containerRef.current);
    };
    window.addEventListener("blur", handleBlurOrHidden);
    document.addEventListener("visibilitychange", onVisibility);
    document.addEventListener("fullscreenchange", onFsChange);
    return () => {
      pendingMoveRef.current = null;
      touch.cancel();
      window.removeEventListener("blur", handleBlurOrHidden);
      document.removeEventListener("visibilitychange", onVisibility);
      document.removeEventListener("fullscreenchange", onFsChange);
      if (moveTimerRef.current !== null) {
        window.clearTimeout(moveTimerRef.current);
        moveTimerRef.current = null;
      }
    };
  }, [bridge, inputEnabled, touch, region?.id]);

  const sendInput = useCallback(
    (ev: RemoteInputEvent) => {
      if (!inputEnabled) {
        return;
      }
      void bridge.sendRemoteInput(ev.kind === "pointer_move" ? { ...ev, monitor_id: region?.id ?? 1 } : ev).catch(() => {});
    },
    [bridge, inputEnabled, region?.id],
  );

  const handleTouch = (e: ReactTouchEvent<HTMLCanvasElement>) => {
    if (!onTouchZoom || !hasFrame) return;
    const bounds = e.currentTarget.getBoundingClientRect();
    const points = Array.from(e.touches, p => ({ x: p.clientX - bounds.left, y: p.clientY - bounds.top }));
    touch.update(e.type, points, e.timeStamp, drawRectRef.current, zoom, sendInput);
    if (!points.length && touch.zoom !== undefined) {
      const next = touch.zoom;
      touch.zoom = undefined;
      void onTouchZoom(next).finally(() => drawRef.current());
    } else if (touch.zoom !== undefined || e.type === "touchcancel") {
      drawRef.current();
    }
  };

  const clientToNorm = (e: ReactPointerEvent<HTMLCanvasElement>): [number, number] | null => {
    const canvas = canvasRef.current;
    if (!canvas) {
      return null;
    }
    let bounds = boundsRef.current;
    if (!bounds || bounds.width <= 0 || bounds.height <= 0) {
      const measured = canvas.getBoundingClientRect();
      if (measured.width > 0 && measured.height > 0) {
        boundsRef.current = measured;
      }
      bounds = measured;
    }
    const cx = e.clientX - bounds.left;
    const cy = e.clientY - bounds.top;
    const { dx, dy, dw, dh } = drawRectRef.current;
    if (dw <= 0 || dh <= 0) {
      return null;
    }
    const nx = Math.min(1, Math.max(0, (cx - dx) / dw));
    const ny = Math.min(1, Math.max(0, (cy - dy) / dh));
    return [nx, ny];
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
    if (!inputEnabled || (onTouchZoom && e.pointerType === "touch")) return;
    const coords = clientToNorm(e);
    if (!coords) return;
    pendingMoveRef.current = { nx: coords[0], ny: coords[1] };
    // Cap high-polling mice at 125 Hz while preserving the final drag position.
    const wait = 8 - (performance.now() - lastMoveSentAtRef.current);
    if (wait <= 0) flushMove();
    else if (moveTimerRef.current === null) {
      moveTimerRef.current = window.setTimeout(flushMove, Math.ceil(wait));
    }
  };

  const handlePointerDown = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (onTouchZoom && e.pointerType === "touch") return;
    canvasRef.current?.focus();
    if (!inputEnabled) {
      return;
    }
    const coords = clientToNorm(e);
    pendingMoveRef.current = coords ? { nx: coords[0], ny: coords[1] } : null;
    flushMove();
    const btn =
      e.pointerType === "touch" ? "left" : mapPointerButton(e.button);
    if (btn) {
      sendInput({ kind: "pointer_button", button: btn, pressed: true });
    }
  };

  const handlePointerUp = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (onTouchZoom && e.pointerType === "touch") return;
    if (!inputEnabled) {
      return;
    }
    const btn =
      e.pointerType === "touch" ? "left" : mapPointerButton(e.button);
    if (btn) {
      flushMove();
      sendInput({ kind: "pointer_button", button: btn, pressed: false });
    }
  };

  const handleWheel = (e: ReactWheelEvent<HTMLCanvasElement>) => {
    if (!inputEnabled) {
      return;
    }
    e.preventDefault();
    const dy = e.deltaY === 0 ? 0 : e.deltaY < 0 ? 1 : -1;
    const dx = e.deltaX === 0 ? 0 : e.deltaX > 0 ? 1 : -1;
    if (dx !== 0 || dy !== 0) {
      sendInput({ kind: "pointer_scroll", dx, dy });
    }
  };

  const handleKeyDown = (e: ReactKeyboardEvent<HTMLCanvasElement>) => {
    if (!inputEnabled) {
      return;
    }
    const vk = keyboardEventToVk(e.code, e.key);
    if (vk !== null) {
      e.preventDefault();
      if (!e.repeat) {
        sendInput({ kind: "key", code: vk, pressed: true });
      }
    }
  };

  const handleKeyUp = (e: ReactKeyboardEvent<HTMLCanvasElement>) => {
    if (!inputEnabled) {
      return;
    }
    const vk = keyboardEventToVk(e.code, e.key);
    if (vk !== null) {
      e.preventDefault();
      sendInput({ kind: "key", code: vk, pressed: false });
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
          className={`uu-remote-canvas${inputEnabled ? " is-interactive" : ""}`}
          onTouchStart={handleTouch}
          onTouchMove={handleTouch}
          onTouchEnd={handleTouch}
          onTouchCancel={handleTouch}
          onPointerMove={handlePointerMove}
          onPointerDown={handlePointerDown}
          onPointerUp={handlePointerUp}
          onWheel={handleWheel}
          onBlur={() => { pendingMoveRef.current = null; if (inputEnabled) void bridge.releaseAllInputs().catch(() => {}); }}
          onKeyDown={handleKeyDown}
          onKeyUp={handleKeyUp}
          onContextMenu={(e) => e.preventDefault()}
        />
        {!hasFrame && (
          <div className="uu-canvas-overlay">
            <span>{waitingText}</span>
          </div>
        )}
      </div>
    </div>
  );
}
