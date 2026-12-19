import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { DesktopWait } from "./DesktopWait";
import { createTestBridge } from "./api/clientBridge";

it("stops status checks at five minutes and never starts a call after expiry", async () => {
  vi.useFakeTimers();
  try {
    const { bridge } = createTestBridge(true);
    const check = vi.spyOn(bridge, "checkDesktop").mockResolvedValue("locked");
    const ready = vi.fn();
    render(<DesktopWait initial="Offline" bridge={bridge} sessionId="ended" zh={false} onReady={ready} />);
    fireEvent.click(screen.getByText("Wait for desktop"));
    await act(() => vi.advanceTimersByTimeAsync(305000));
    expect(screen.getByRole("status")).toHaveTextContent("Wait expired");
    expect(check).toHaveBeenCalledTimes(60);
    expect(ready).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});
