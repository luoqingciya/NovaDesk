import type { ClientBridge } from "../api/clientBridge";

export async function sendComboKeyToBridge(
  bridge: ClientBridge,
  modifiers: number[],
  key: number,
): Promise<void> {
  for (const m of modifiers) {
    await bridge.sendRemoteInput({ kind: "key", code: m, pressed: true });
  }
  await bridge.sendRemoteInput({ kind: "key", code: key, pressed: true });
  await bridge.sendRemoteInput({ kind: "key", code: key, pressed: false });
  for (const m of [...modifiers].reverse()) {
    await bridge.sendRemoteInput({ kind: "key", code: m, pressed: false });
  }
}
