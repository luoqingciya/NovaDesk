import { createTauriBridge, isTauriRuntime } from "./tauriBridge";
import { createTestBridge } from "./testBridge";
import type { ClientBridge } from "./types";

export type {
  ClientBridge,
  DesktopStatus,
  HostAuthConfigOptions,
  LoginStatus,
  PresenceServiceStatus,
  ShareAction,
  ShareStatus,
  TestBridgeHandle,
  WaylandPortalStatus,
} from "./types";
export type { ParsedTileDiff, TileDiffPatch } from "./wire";
export { decodeVideoFrameBuffer, parseTileDiff, toContiguousBytes } from "./wire";
export { isValidDeviceId, normalizeTestSignalUrl, parseSharedCredentials } from "./validators";
export { createTestBridge } from "./testBridge";
export { createTauriBridge, isTauriRuntime } from "./tauriBridge";

export function createClientBridge(): ClientBridge {
  if (isTauriRuntime()) {
    return createTauriBridge();
  }
  if (!import.meta.env.PROD) {
    return createTestBridge(true).bridge;
  }
  return createTauriBridge();
}
