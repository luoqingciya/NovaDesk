import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import App from "./App";
import { createMockBridge } from "./api/clientBridge";

describe("NovaDesk M0 UI", () => {
  it("supports outbound call, remote accept, revoke control, and end session", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} />);

    expect(await screen.findByText(/Local Device: linux-desk-01/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Request Control" }));
    expect(
      await screen.findByRole("button", { name: "Simulate Peer Accept (Control)" }),
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: "Simulate Peer Accept (Control)" }),
    );
    expect(await screen.findByText("Scope: control")).toBeInTheDocument();
    expect(screen.getByText("Scale: fit")).toBeInTheDocument();

    const testInputBtn = screen.getByRole("button", { name: "Send Test Pointer Input" });
    expect(testInputBtn).toBeEnabled();
    await user.click(testInputBtn);
    await user.click(screen.getByRole("button", { name: "Scale: 100% Actual" }));
    expect(await screen.findByText("Scale: actual")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Revoke Control" }));
    expect(await screen.findByText("Scope: view_only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send Test Pointer Input" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "End Session" }));
    expect(await screen.findByText(/Fresh approval required/)).toBeInTheDocument();
  });

  it("handles incoming call dialog accept and reject", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} />);

    await screen.findByText(/Local Device: linux-desk-01/);
    await user.click(
      screen.getByRole("button", { name: "Simulate Incoming (Control)" }),
    );

    const dialogTitle = await screen.findByText("Incoming Remote Session Request");
    expect(dialogTitle).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Reject" }));
    await waitFor(() => {
      expect(screen.getByText(/ended \(revoked\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Return to Idle" }));
    await user.click(
      screen.getByRole("button", { name: "Simulate Incoming (View-Only)" }),
    );
    expect(screen.getByRole("button", { name: "Allow Control" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Accept View-Only" }));
    expect(await screen.findByText("Role: host")).toBeInTheDocument();
    expect(screen.getByText("Scope: view_only")).toBeInTheDocument();
  });

  it("switches direct to relay fallback while preserving scope and cleans up on failure", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} />);

    expect(await screen.findByText("Path: disconnected")).toBeInTheDocument();

    // Start View-Only call and accept as view_only -> direct path starts, input stays blocked
    await user.click(screen.getByRole("button", { name: "Request View-Only" }));
    await user.click(
      await screen.findByRole("button", { name: "Simulate Peer Accept (View)" }),
    );
    expect(await screen.findByText("Path: direct")).toBeInTheDocument();
    expect(screen.getByText("Scope: view_only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();

    // Relay fallback preserves View-Only and input remains blocked
    await user.click(screen.getByRole("button", { name: "Simulate Relay Fallback" }));
    expect(await screen.findByText("Path: relay")).toBeInTheDocument();
    expect(
      screen.getByText("Fallback Reason: direct_timeout"),
    ).toBeInTheDocument();
    expect(screen.getByText("Scope: view_only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send Test Pointer Input" })).toBeDisabled();

    // Switch back to direct then simulate transport failure -> ends session and resets path
    await user.click(screen.getByRole("button", { name: "Use Direct (LAN)" }));
    expect(await screen.findByText("Path: direct")).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: "Simulate Transport Failure" }),
    );
    expect(await screen.findByText("Path: disconnected")).toBeInTheDocument();
    expect(screen.getByText(/ended \(timeout\)/)).toBeInTheDocument();
  });

  it("enforces controller-only Android UI with orientation, zoom, soft keyboard, and background release", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(false)} />);

    expect(await screen.findByText(/Local Device: android-ctrl-01/)).toBeInTheDocument();
    expect(screen.getByText("Host: Controller-Only")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Simulate Incoming (Control)" }),
    ).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Request Control" }));
    await user.click(
      await screen.findByRole("button", { name: "Simulate Peer Accept (Control)" }),
    );
    expect(await screen.findByText("Orientation: portrait")).toBeInTheDocument();
    expect(screen.getByText("Zoom: 1.0x")).toBeInTheDocument();
    expect(screen.getByText("Lifecycle: foreground")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Toggle Orientation" }));
    expect(await screen.findByText("Orientation: landscape")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Zoom +" }));
    expect(await screen.findByText("Zoom: 1.5x")).toBeInTheDocument();

    const kbInput = screen.getByLabelText("Soft keyboard input");
    await user.type(kbInput, "TopSecret42");
    await user.click(screen.getByRole("button", { name: "Send Soft Keyboard" }));
    expect(await screen.findByText(/Sent soft keyboard batch/)).toBeInTheDocument();
    expect(screen.queryByText(/TopSecret42/)).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Background (Release Keys)" }));
    expect(await screen.findByText("Lifecycle: background")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Resume Foreground" }));
    expect(await screen.findByText("Lifecycle: foreground")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Revoke Control" }));
    expect(screen.getByRole("button", { name: "Send Soft Keyboard" })).toBeDisabled();
  });

  it("supports UU-style device card quick selection and sidebar views", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} />);

    expect(await screen.findByText(/v0\.1\.0-Alpha\.1/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Select linux-desk-02" }));
    expect(screen.getByLabelText("Remote Device ID")).toHaveValue("linux-desk-02");

    await user.click(screen.getByRole("button", { name: "远程桌面" }));
    expect(screen.getByRole("heading", { name: "远程桌面控制台" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "运行日志" }));
    expect(screen.getByRole("heading", { name: "运行与安全审计日志" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "我的设备" }));
    expect(screen.getByRole("heading", { name: "我的设备与快速连接" })).toBeInTheDocument();
  });
});
