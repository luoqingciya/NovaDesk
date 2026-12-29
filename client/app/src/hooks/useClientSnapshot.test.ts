import { describe, expect, it } from "vitest";
import { createTestBridge } from "../api/clientBridge";
import type { ClientSnapshot } from "../types/session";
import { stabilizeSnapshot } from "./useClientSnapshot";

async function baseSnapshot(): Promise<ClientSnapshot> {
  const { bridge } = createTestBridge(true);
  await bridge.saveDevice("555666777", "Studio");
  return bridge.getSnapshot();
}

describe("stabilizeSnapshot", () => {
  it("returns next directly when prev is null", async () => {
    const next = await baseSnapshot();
    expect(stabilizeSnapshot(null, next)).toBe(next);
  });

  it("returns the exact prev reference on an identical cloned snapshot", async () => {
    const prev = await baseSnapshot();
    const cloned = structuredClone(prev);
    const out = stabilizeSnapshot(prev, cloned);
    expect(out).toBe(prev);
  });

  it("preserves unchanged slice identities when only RTT and video stats change", async () => {
    const prev = await baseSnapshot();
    const next: ClientSnapshot = {
      ...structuredClone(prev),
      connection: { ...prev.connection, rtt_ms: 42 },
      video_stats: { ...prev.video_stats, fps: 59 },
    };

    const out = stabilizeSnapshot(prev, next);
    expect(out).not.toBe(prev);
    expect(out.connection.rtt_ms).toBe(42);
    expect(out.video_stats.fps).toBe(59);

    // Unchanged slices keep strict referential identity so React.memo skips re-renders.
    expect(out.signal_state).toBe(prev.signal_state);
    expect(out.mobile).toBe(prev.mobile);
    expect(out.capabilities).toBe(prev.capabilities);
    expect(out.session).toBe(prev.session);
    expect(out.saved_devices).toBe(prev.saved_devices);
    expect(out.recent_devices).toBe(prev.recent_devices);
    expect(out.displays).toBe(prev.displays);
    expect(out.activity_log).toBe(prev.activity_log);
    expect(out.host_auth).toBe(prev.host_auth);
  });

  it("updates only the mutated host_auth sub-slice while preserving siblings", async () => {
    const prev = await baseSnapshot();
    prev.host_auth.known_peers = { "999888777": "aa".repeat(32) };
    const next = structuredClone(prev);
    next.host_auth.unattended.enabled = true;

    const out = stabilizeSnapshot(prev, next);
    expect(out.host_auth).not.toBe(prev.host_auth);
    expect(out.host_auth.unattended.enabled).toBe(true);
    expect(out.host_auth.known_peers).toBe(prev.host_auth.known_peers);
    expect(out.saved_devices).toBe(prev.saved_devices);
    expect(out.displays).toBe(prev.displays);
  });

  it("detects display geometry changes and replaces the displays slice", async () => {
    const prev = await baseSnapshot();
    const next = structuredClone(prev);
    next.displays = [
      { id: 1, x: 0, y: 0, width: 3840, height: 1080, primary: true, scale_factor: 1 },
      { id: 2, x: 1920, y: 0, width: 1920, height: 1080, primary: false, scale_factor: 1 },
    ];

    const out = stabilizeSnapshot(prev, next);
    expect(out.displays).not.toBe(prev.displays);
    expect(out.displays).toHaveLength(2);
    expect(out.saved_devices).toBe(prev.saved_devices);
    expect(out.host_auth).toBe(prev.host_auth);
  });
});
