import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import App from "./App";
import { createMockBridge } from "./api/clientBridge";

describe("NovaDesk UI", () => {
  it("supports outbound call, remote accept, revoke control, and end session", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} initialLocale="en-US" />);

    expect(await screen.findByText(/Local Device: linux-desk-01/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Request Control" }));
    expect(
      await screen.findByRole("button", { name: "Simulate Peer Accept (Control)" }),
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: "Simulate Peer Accept (Control)" }),
    );
    expect(await screen.findByText("Scope: Control")).toBeInTheDocument();
    expect(screen.getByText("Active Control Viewport (Fit)")).toBeInTheDocument();

    const testInputBtn = screen.getByRole("button", { name: "Send Test Pointer Input" });
    expect(testInputBtn).toBeEnabled();
    await user.click(testInputBtn);
    await user.click(screen.getByRole("button", { name: "Scale: 100% Actual" }));
    expect(
      await screen.findByText("Active Control Viewport (100% Actual)"),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Revoke Control" }));
    expect(await screen.findByText("Scope: View-Only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send Test Pointer Input" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "End Session" }));
    expect(await screen.findByText(/Fresh approval required/)).toBeInTheDocument();
  });

  it("handles incoming call dialog accept and reject", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} initialLocale="en-US" />);

    await screen.findByText(/Local Device: linux-desk-01/);
    await user.click(
      screen.getByRole("button", { name: "Simulate Incoming (Control)" }),
    );

    const dialogTitle = await screen.findByText("Incoming Remote Session Request");
    expect(dialogTitle).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Reject" }));
    await waitFor(() => {
      expect(screen.getByText(/ended \(Revoked or rejected\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Return to Idle" }));
    await user.click(
      screen.getByRole("button", { name: "Simulate Incoming (View-Only)" }),
    );
    expect(screen.getByRole("button", { name: "Allow Control" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Accept View-Only" }));
    expect(await screen.findByText("Role: Host")).toBeInTheDocument();
    expect(screen.getByText("Scope: View-Only")).toBeInTheDocument();
  });

  it("switches direct to relay fallback while preserving scope and cleans up on failure", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} initialLocale="en-US" />);

    expect(await screen.findByText("Path: Disconnected")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Request View-Only" }));
    await user.click(
      await screen.findByRole("button", { name: "Simulate Peer Accept (View)" }),
    );
    expect(await screen.findByText("Path: Direct (LAN)")).toBeInTheDocument();
    expect(screen.getByText("Scope: View-Only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Simulate Relay Fallback" }));
    expect(await screen.findByText("Path: Relay")).toBeInTheDocument();
    expect(
      screen.getByText("Fallback Reason: Direct P2P timed out; using encrypted relay"),
    ).toBeInTheDocument();
    expect(screen.getByText("Scope: View-Only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send Test Pointer Input" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Use Direct (LAN)" }));
    expect(await screen.findByText("Path: Direct (LAN)")).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: "Simulate Transport Failure" }),
    );
    expect(await screen.findByText("Path: Disconnected")).toBeInTheDocument();
    expect(screen.getByText(/ended \(Timed out\)/)).toBeInTheDocument();
  });

  it("enforces controller-only Android UI with orientation, zoom, soft keyboard, and background release", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(false)} initialLocale="en-US" />);

    expect(await screen.findByText(/Local Device: android-ctrl-01/)).toBeInTheDocument();
    expect(screen.getByText("Host: Controller-Only")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Simulate Incoming (Control)" }),
    ).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Request Control" }));
    await user.click(
      await screen.findByRole("button", { name: "Simulate Peer Accept (Control)" }),
    );
    expect(await screen.findByText("Orientation: Portrait")).toBeInTheDocument();
    expect(screen.getByText("Zoom: 1.0x")).toBeInTheDocument();
    expect(screen.getByText("Lifecycle: Foreground")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Toggle Orientation" }));
    expect(await screen.findByText("Orientation: Landscape")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Zoom +" }));
    expect(await screen.findByText("Zoom: 1.5x")).toBeInTheDocument();

    const kbInput = screen.getByLabelText("Soft keyboard input");
    await user.type(kbInput, "TopSecret42");
    await user.click(screen.getByRole("button", { name: "Send Soft Keyboard" }));
    expect(await screen.findByText(/Sent soft keyboard batch/)).toBeInTheDocument();
    expect(screen.queryByText(/TopSecret42/)).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Background (Release Keys)" }));
    expect(await screen.findByText("Lifecycle: Background")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Resume Foreground" }));
    expect(await screen.findByText("Lifecycle: Foreground")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Revoke Control" }));
    expect(screen.getByRole("button", { name: "Send Soft Keyboard" })).toBeDisabled();
  });

  it("supports device card quick selection and sidebar views in pure English", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} initialLocale="en-US" />);

    expect(await screen.findByText(/v0\.1\.0-Alpha\.\d+/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Select linux-desk-02" }));
    expect(screen.getByLabelText("Remote Device ID")).toHaveValue("linux-desk-02");

    await user.click(screen.getByRole("button", { name: "Remote Desktop" }));
    expect(screen.getByRole("heading", { name: "Remote Desktop Console" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Activity Log" }));
    expect(
      screen.getByRole("heading", { name: "Runtime & Security Audit Log" }),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "My Devices" }));
    expect(
      screen.getByRole("heading", { name: "My Devices & Quick Connect" }),
    ).toBeInTheDocument();
  });

  it("switches cleanly between zh-CN and en-US without mixed labels", async () => {
    const user = userEvent.setup();
    render(<App bridge={createMockBridge(true)} initialLocale="zh-CN" />);

    expect(
      await screen.findByRole("heading", { name: "我的设备与快速连接" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "我的设备" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "远程桌面" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "请求远程控制" })).toBeInTheDocument();
    expect(screen.queryByText("My Devices")).not.toBeInTheDocument();
    expect(screen.queryByText("Request Control")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "模拟呼入（完整控制）" }));
    expect(await screen.findByText("收到远程桌面连接请求")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "拒绝" }));

    await user.click(screen.getByRole("button", { name: "English" }));
    expect(
      await screen.findByRole("heading", { name: "My Devices & Quick Connect" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remote Desktop" })).toBeInTheDocument();
    expect(screen.queryByText("我的设备")).not.toBeInTheDocument();
    expect(screen.queryByText("请求远程控制")).not.toBeInTheDocument();
  });

  it("exposes desktop tray residency controls and hides them on Android", async () => {
    const user = userEvent.setup();
    const { unmount } = render(
      <App bridge={createMockBridge(true)} initialLocale="zh-CN" />,
    );

    const checkbox = await screen.findByRole("checkbox", { name: "关闭窗口时驻留托盘" });
    expect(checkbox).toBeChecked();
    await user.click(checkbox);
    expect(checkbox).not.toBeChecked();

    await user.click(screen.getByRole("button", { name: "隐藏到托盘" }));
    expect(await screen.findByText(/Window hidden to system tray/)).toBeInTheDocument();
    unmount();

    render(<App bridge={createMockBridge(false)} initialLocale="zh-CN" />);
    expect(await screen.findByText(/android-ctrl-01/)).toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: "关闭窗口时驻留托盘" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "隐藏到托盘" }),
    ).not.toBeInTheDocument();
  });
});
