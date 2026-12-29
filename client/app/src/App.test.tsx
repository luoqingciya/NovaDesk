import { mockWindows, mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import App from "./App";
import { createTestBridge, decodeVideoFrameBuffer } from "./api/clientBridge";
import { formatLogEntry } from "./i18n";

describe("NovaDesk UI", () => {
  it("supports outbound call, live controller canvas, quality/scale controls, revoke, and end session", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);

    expect(await screen.findByText(/Device ID: 482910374/)).toBeInTheDocument();

    await user.type(screen.getByLabelText("Remote Device ID"), "918273645");
    await user.click(screen.getByRole("button", { name: "Request Control" }));
    expect(
      await screen.findByText(/Calling 918273645 \(Control\)/),
    ).toBeInTheDocument();

    act(() => {
      harness.pushRemoteAccept("control", "direct");
    });

    await user.click(await screen.findByRole("button", { name: "Control center" }));
    expect(await screen.findByText("Scope: Control")).toBeInTheDocument();
    expect(screen.getByText("Path: Direct (LAN)")).toBeInTheDocument();
    expect(screen.getByText("SAS: A1B2-C3D4")).toBeInTheDocument();
    expect(
      screen.getByLabelText("Click the viewport to send live mouse & keyboard input"),
    ).toBeInTheDocument();

    const pin = screen.getByRole("button", { name: "Pin control center" });
    await user.click(pin);
    expect(pin).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "100% Actual" }));
    expect(await screen.findByText("Scale: 100% Actual")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Sharp" }));
    const lowLatency = screen.getByRole("button", { name: "Low latency" });
    await user.click(lowLatency);
    expect(lowLatency).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText(/Up to 60 FPS/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Ctrl+C" }));
    expect(harness.sentInputs.length).toBeGreaterThanOrEqual(4);

    await user.click(screen.getByRole("button", { name: "Revoke Control" }));
    expect(await screen.findByText("Scope: View-Only")).toBeInTheDocument();
    expect(screen.getByText("Input: Blocked")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Ctrl+C" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "End Session" }));
    expect(
      await screen.findByText(/Capture and input channels released/),
    ).toBeInTheDocument();
  });

  it("handles real incoming call authorization dialog for reject and host sharing accept", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);

    await screen.findByText(/Device ID: 482910374/);

    act(() => {
      harness.pushIncomingCall("719283645", "control");
    });

    const dialogTitle = await screen.findByText("Incoming Remote Session Request");
    expect(dialogTitle).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Reject" }));
    await user.click(screen.getByRole("button", { name: "Remote Desktop" }));
    await waitFor(() => {
      expect(screen.getByText(/ended \(Revoked or rejected\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Return to Idle" }));
    act(() => {
      harness.pushIncomingCall("719283645", "view_only");
    });
    expect(screen.getByRole("button", { name: "Allow Control" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Accept View-Only" }));
    expect(await screen.findByText("Role: Host")).toBeInTheDocument();
    expect(
      screen.getByText("Sharing Local Screen with 719283645"),
    ).toBeInTheDocument();
    expect(screen.getByText("Scope: View-Only")).toBeInTheDocument();
  });

  it("supports saved device management and server URL configuration", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);

    expect(await screen.findByText(/No saved devices yet/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Add Device" }));
    await user.type(screen.getByLabelText("Device ID"), "555666777");
    await user.type(screen.getByLabelText("Alias"), "Studio PC");
    await user.click(screen.getByRole("button", { name: "Save Device" }));

    expect(await screen.findByText("Studio PC")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Select 555666777" }));
    expect(screen.getByLabelText("Remote Device ID")).toHaveValue("555666777");

    await user.click(screen.getByRole("button", { name: "Server & Settings" }));
    const urlInput = screen.getByLabelText("Signaling Server URL / Domain");
    await user.clear(urlInput);
    await user.type(urlInput, "wss://signal.example.com/ws/v1");
    await user.click(screen.getByRole("button", { name: "Save & Reconnect" }));

    await user.click(screen.getByRole("button", { name: "Activity Log" }));
    expect(
      await screen.findByText(/Server config updated -> wss:\/\/signal\.example\.com\/ws\/v1/),
    ).toBeInTheDocument();
  });

  it("isolates credentials when switching targets or connecting from saved devices", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    await bridge.saveDevice("555666777", "Studio");
    const startCall = vi.spyOn(bridge, "startCall");
    render(<App bridge={bridge} initialLocale="en-US" />);
    const remote = await screen.findByLabelText("Remote Device ID");
    const password = screen.getByLabelText("Access Password (optional)");
    await user.type(remote, "123 456 789");
    await user.type(password, "other");
    await user.click(screen.getByRole("button", { name: "Select 555666777" }));
    expect(password).toHaveValue("");
    expect(password).toHaveFocus();
    await user.type(password, "studio");
    await user.clear(remote);
    expect(password).toHaveValue("");
    await user.type(remote, "123456789");
    await user.type(password, "other");
    await user.click(screen.getByRole("button", { name: "Connect" }));
    expect(startCall).toHaveBeenCalledWith("555666777", "control", "");
  });

  it("validates saved IDs and allows canceling removal", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    render(<App bridge={bridge} initialLocale="en-US" />);
    await user.click(await screen.findByRole("button", { name: "Add Device" }));
    const id = screen.getByLabelText("Device ID");
    await user.type(id, "abc{Enter}");
    expect(id).toHaveAttribute("aria-invalid", "true");
    await user.clear(id);
    await user.type(id, "555 666 777{Enter}");
    await user.click(await screen.findByRole("button", { name: "Remove" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("555 666 777")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Remove" }));
    await user.click(screen.getByRole("button", { name: "Confirm removal" }));
    expect(await screen.findByText(/No saved devices yet/)).toBeInTheDocument();
  });

  it("pastes shared credentials without calling and submits the selected scope on Enter", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    const start = vi.spyOn(bridge, "startCall");
    render(<App bridge={bridge} initialLocale="en-US" />);
    const remote = await screen.findByLabelText("Remote Device ID");
    await user.click(remote);
    await user.paste("123 456 789 (A1B2C3)");
    expect(remote).toHaveValue("123456789");
    expect(screen.getByLabelText("Access Password (optional)")).toHaveValue("A1B2C3");
    expect(start).not.toHaveBeenCalled();
    await user.selectOptions(screen.getByLabelText("Connection mode"), "view_only");
    await user.click(remote);
    await user.keyboard("{Enter}");
    expect(start).toHaveBeenCalledWith("123456789", "view_only", "A1B2C3");
    expect((await bridge.getSnapshot()).saved_devices).toEqual([]);
    expect((await bridge.getSnapshot()).recent_devices).toEqual([]);
  });

  it("records only successful connections, independently of saved devices", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    const { bridge } = harness;
    await bridge.startCall("123456789", "control");
    await bridge.endSession();
    expect((await bridge.getSnapshot()).recent_devices).toEqual([]);
    await bridge.startCall("555666777", "view_only");
    harness.pushRemoteAccept("view_only");
    await bridge.endSession();
    render(<App bridge={bridge} initialLocale="en-US" />);
    await user.click(await screen.findByRole("button", { name: /Recent 1/ }));
    await user.click(screen.getByRole("button", { name: "Save to devices" }));
    await user.type(screen.getByLabelText("Alias"), "Lab");
    await user.click(screen.getByRole("button", { name: "Save Device" }));
    expect(await screen.findByText("Lab")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Recent 1/ }));
    await user.click(screen.getByRole("button", { name: "Remove from recent" }));
    await user.click(screen.getByRole("button", { name: "Confirm removal" }));
    expect(await screen.findByText("No successful connections yet")).toBeInTheDocument();
    expect((await bridge.getSnapshot()).saved_devices[0].alias).toBe("Lab");
  });

  it("keeps network drafts across unrelated actions and supports discard and appearance changes", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    render(<App bridge={bridge} initialLocale="en-US" />);
    await user.click(await screen.findByRole("button", { name: "Server & Settings" }));
    const url = screen.getByLabelText("Signaling Server URL / Domain");
    const initial = (await bridge.getSnapshot()).signal_url;
    await user.clear(url);
    await user.type(url, "draft.example.com");
    await user.click(screen.getByLabelText("Minimize to tray on close"));
    expect(url).toHaveValue("draft.example.com");
    await user.click(screen.getByRole("button", { name: "Discard changes" }));
    expect(url).toHaveValue(initial);
    await user.click(screen.getByRole("button", { name: "Dark" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
    await user.click(screen.getByRole("button", { name: "System" }));
  });

  it("keeps opt-in system addresses separate and reuses them after a lock", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    const launch = vi.spyOn(harness.bridge, "connectSystemLogin").mockResolvedValue(undefined);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    const input = await screen.findByLabelText("Remote Device ID");
    await user.type(input, "456789123");
    await user.click(screen.getByText("System remote login (RDP)"));
    await user.type(screen.getByLabelText("Hostname or IP address"), "office.example");
    await user.clear(screen.getByLabelText("Port"));
    await user.type(screen.getByLabelText("Port"), "3390");
    await user.click(screen.getByLabelText(/Remember this address/));
    await user.click(screen.getByRole("button", { name: "Open Remote Desktop" }));
    expect(launch.mock.calls).toEqual([["office.example", 3390]]);
    await user.clear(input);
    await user.type(input, "987654321");
    await user.click(screen.getByText("System remote login (RDP)"));
    expect(screen.getByLabelText("Hostname or IP address")).toHaveValue("");
    await user.clear(input);
    await user.type(input, "456789123{Enter}");
    act(() => harness.pushRemoteReject("desktop_unavailable"));
    expect(await screen.findByText(/Remote desktop locked/)).toBeInTheDocument();
    await user.click(screen.getByText("System remote login (RDP)"));
    expect(screen.getByLabelText("Hostname or IP address")).toHaveValue("office.example");
    expect(screen.getByLabelText("Port")).toHaveValue("3390");
    expect(launch).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Forget address" }));
    expect(screen.getByLabelText("Hostname or IP address")).toHaveValue("");
    expect(screen.getByLabelText("Port")).toHaveValue("3389");
  });

  it("retries once without replaying a password or upgrading view-only", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    const calls = vi.spyOn(harness.bridge, "startCall");
    vi.spyOn(harness.bridge, "checkDesktop").mockResolvedValue("ready");
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await user.selectOptions(await screen.findByLabelText("Connection mode"), "view_only");
    await user.type(screen.getByLabelText("Access Password (optional)"), "abc123");
    await user.type(screen.getByLabelText("Remote Device ID"), "555666777{Enter}");
    act(() => harness.pushRemoteReject("desktop_not_ready"));
    await user.click(await screen.findByText("Wait for desktop"));
    expect(calls).toHaveBeenCalledTimes(2);
    expect(calls).toHaveBeenLastCalledWith("555666777", "view_only", "");
    act(() => harness.pushRemoteReject("desktop_unavailable"));
    expect(await screen.findByText("Wait for desktop")).toBeInTheDocument();
    expect(calls).toHaveBeenCalledTimes(2);
  });

  it("ignores a late ready reply after cancelling a wait", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    const calls = vi.spyOn(harness.bridge, "startCall");
    let complete!: () => void;
    vi.spyOn(harness.bridge, "checkDesktop").mockImplementation(() =>
      new Promise(resolve => { complete = () => resolve("ready"); }));
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await user.type(await screen.findByLabelText("Remote Device ID"), "555666777{Enter}");
    act(() => harness.pushRemoteReject("device_offline"));
    await user.click(await screen.findByText("Wait for desktop"));
    await user.click(await screen.findByText("Cancel wait"));
    await act(async () => complete());
    expect(calls).toHaveBeenCalledTimes(1);
  });

  it("distinguishes a pre-login device from an invalid password", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await user.type(await screen.findByLabelText("Remote Device ID"), "555666777{Enter}");
    act(() => harness.pushRemoteReject("desktop_not_ready"));
    expect(await screen.findByText(/Device online. Sign in to the OS/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Re-enter password" })).toBeNull();
    expect(screen.getByText("System remote login (RDP)")).toBeInTheDocument();
  });

  it("offers password correction only for an outbound rejection and keeps the requested scope", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await user.selectOptions(await screen.findByLabelText("Connection mode"), "view_only");
    await user.type(screen.getByLabelText("Remote Device ID"), "555666777{Enter}");
    act(() => harness.pushRemoteReject("password_required"));
    await user.click(await screen.findByRole("button", { name: "Re-enter password" }));
    expect(screen.getByLabelText("Access Password (optional)")).toHaveFocus();
    expect(screen.getByLabelText("Connection mode")).toHaveValue("view_only");
    expect(screen.getByLabelText("Remote Device ID")).toHaveValue("555666777");
  });

  it("filters, renames and pins saved devices without changing the target", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    await bridge.saveDevice("555666777", "Office");
    await bridge.saveDevice("111222333", "Home");
    render(<App bridge={bridge} initialLocale="en-US" />);
    const search = await screen.findByRole("searchbox");
    await user.type(search, "555 666");
    expect(screen.queryByText("Home")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Pin" }));
    await user.clear(search);
    expect(screen.getAllByRole("button", { name: /^Select / })[0]).toHaveAccessibleName("Select 555666777");
    await user.click(screen.getByRole("button", { name: "Unpin" }));
    await user.type(search, "office");
    await user.click(screen.getByRole("button", { name: "Edit alias" }));
    const alias = screen.getByLabelText("Alias");
    await user.clear(alias);
    await user.type(alias, "Studio{Enter}");
    expect(await screen.findByText("Studio")).toBeInTheDocument();
    expect(screen.getByLabelText("Remote Device ID")).toHaveValue("");
  });

  it("auto-normalizes bare domains and shows P2P UDP / IPv6 path badges", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);

    expect(await screen.findByText(/Device ID: 482910374/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Server & Settings" }));
    const urlInput = screen.getByLabelText("Signaling Server URL / Domain");
    await user.clear(urlInput);
    await user.type(urlInput, "desk.example.com");
    await user.click(screen.getByRole("button", { name: "Save & Reconnect" }));
    expect(urlInput).toHaveValue("wss://desk.example.com/ws/v1");

    await user.click(screen.getByRole("button", { name: "My Devices" }));
    await user.type(screen.getByLabelText("Remote Device ID"), "918273645");
    await user.click(screen.getByRole("button", { name: "Request Control" }));
    act(() => {
      harness.pushRemoteAccept("control", "direct", "p2p-udp://203.0.113.10:51234");
    });
    expect(await screen.findByText("Path: P2P Hole Punch (UDP)")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Control center" }));

    await user.click(screen.getByRole("button", { name: "End Session" }));
    await user.click(screen.getByRole("button", { name: "Return to Idle" }));
    await user.click(screen.getByRole("button", { name: "My Devices" }));
    await user.click(screen.getByRole("button", { name: "Request Control" }));
    act(() => {
      harness.pushRemoteAccept("control", "direct", "[2001:db8::1]:45123");
    });
    expect(await screen.findByText("Path: IPv6 P2P Direct")).toBeInTheDocument();
  });

  it("enforces controller-only Android UI, soft keyboard redaction, and pure zh-CN/en-US switching", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(false);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);

    expect(await screen.findByText(/Device ID: 719283645/)).toBeInTheDocument();
    expect(screen.getByText("Host: Controller-Only")).toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: "Minimize to tray on close" }),
    ).not.toBeInTheDocument();

    const nav = within(screen.getByRole("navigation", { name: "Mobile pagination navigation" }));
    await user.click(nav.getByRole("button", { name: "Remote assistance" }));
    expect(screen.getByRole("button", { name: "Start control" })).toBeDisabled();
    await user.type(screen.getByLabelText("Remote Device ID"), "482910374");
    await user.click(screen.getByRole("button", { name: "Start control" }));
    act(() => {
      harness.pushRemoteAccept("control", "relay");
    });
    expect(await screen.findByRole("dialog")).toHaveClass("mobile-viewer");
    await user.click(screen.getAllByRole("button", { name: "Keyboard" })[0]);
    const kbInput = screen.getByLabelText("Remote text input");
    await user.type(kbInput, "TopSecret42");
    await user.click(screen.getByRole("button", { name: "Send Text" }));

    await user.click(screen.getByRole("button", { name: "Minimize Window" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByText("Session is still active")).toBeInTheDocument();
    await user.click(screen.getByText("Session is still active"));
    await user.click(screen.getByRole("button", { name: "Keyboard" }));
    expect(await screen.findByLabelText("Remote text input")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Minimize Window" }));
    await user.click(nav.getByRole("button", { name: "Me" }));
    await user.click(screen.getByRole("button", { name: "Activity Log" }));
    expect(await screen.findByText(/Sent soft keyboard batch/)).toBeInTheDocument();
    expect(screen.queryByText(/TopSecret42/)).not.toBeInTheDocument();

    await user.click(nav.getByRole("button", { name: "Me" }));
    await user.click(screen.getByRole("button", { name: "简体中文" }));
    await user.click(screen.getByRole("button", { name: "运行日志" }));
    expect(
      await screen.findByRole("heading", { name: "运行与安全审计日志", level: 1 }),
    ).toBeInTheDocument();
    expect(screen.queryByText("Runtime & Security Audit Log")).not.toBeInTheDocument();
  });

  it("opens a saved Android device in view-only mode without assuming it is online", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(false);
    await harness.bridge.saveDevice("482910374", "Office");
    const start = vi.spyOn(harness.bridge, "startCall");
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await user.click(await screen.findByText("Office"));
    expect(screen.queryByText("Online")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "View only" }));
    expect(screen.getByLabelText("Remote Device ID")).toHaveValue("482910374");
    await user.click(screen.getByRole("button", { name: "Start viewing" }));
    expect(start).toHaveBeenCalledWith("482910374", "view_only", "");
  });

  it("opens the Android viewer without desktop APIs and confirms disconnection", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(false);
    harness.bridge.isNativeDesktopWindow = true;
    const open = vi.spyOn(harness.bridge, "openRemoteWindow");
    const close = vi.spyOn(harness.bridge, "closeRemoteWindow");
    const end = vi.spyOn(harness.bridge, "endSession");
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    const nav = within(await screen.findByRole("navigation", { name: "Mobile pagination navigation" }));
    await user.click(nav.getByRole("button", { name: "Remote assistance" }));
    await user.type(await screen.findByLabelText("Remote Device ID"), "482910374");
    const button = (name: string) => screen.getByRole("button", { name });
    await user.click(button("Start control"));
    act(() => harness.pushRemoteAccept("view_only"));
    expect(await screen.findByRole("dialog")).toHaveClass("mobile-viewer");
    for (const key of screen.getAllByRole("button", { name: "Keyboard" })) expect(key).toBeDisabled();
    await user.click(button("Minimize Window"));
    expect(harness.sentInputs).toContainEqual({ kind: "release_all" });
    await user.click(screen.getByText("Session is still active"));
    await user.click(button("Enter desktop"));
    expect(await screen.findByRole("dialog")).toHaveClass("mobile-viewer");
    expect(open).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
    await user.click(screen.getAllByRole("button", { name: "Control center" })[0]);
    await user.click(button("End Session"));
    expect(screen.getByText("End this remote session?")).toBeInTheDocument();
    await user.click(button("Cancel"));
    expect(end).not.toHaveBeenCalled();
    await user.click(button("End Session"));
    await user.click(button("End Session"));
    expect(end).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("exposes desktop tray residency controls when running on desktop", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="zh-CN" />);

    expect(await screen.findByText(/本机识别码：482910374/)).toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: "关闭窗口时驻留托盘" }),
    ).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "服务器与设置" }));
    const checkbox = await screen.findByRole("checkbox", { name: "关闭窗口时驻留托盘" });
    expect(checkbox).toBeChecked();
    await user.click(checkbox);
    expect(checkbox).not.toBeChecked();

    await user.click(screen.getByRole("button", { name: "隐藏到托盘" }));
    await user.click(screen.getByRole("button", { name: "运行日志" }));
    expect(await screen.findByText(/窗口已隐藏至系统托盘/)).toBeInTheDocument();
  });

  it("decodes video frame buffers from ArrayBuffer, Uint8Array, and number[]", () => {
    const buf = new ArrayBuffer(20);
    const view = new DataView(buf);
    view.setUint32(0, 1920, true);
    view.setUint32(4, 1080, true);
    view.setUint32(8, 12345, true);
    view.setUint32(12, 0, true);
    const bytes = new Uint8Array(buf);
    bytes.set([0xff, 0xd8, 0xff, 0xd9], 16);

    for (const input of [buf, new Uint8Array(bytes), Array.from(bytes)]) {
      const decoded = decodeVideoFrameBuffer(input);
      expect(decoded).not.toBeNull();
      expect(decoded?.srcWidth).toBe(1920);
      expect(decoded?.srcHeight).toBe(1080);
      expect(decoded?.ptsMs).toBe(12345);
      expect(Array.from(decoded?.encodedBytes ?? [])).toEqual([0xff, 0xd8, 0xff, 0xd9]);
    }
    expect(decodeVideoFrameBuffer(new Uint8Array(10))).toBeNull();
  });

  it("reads negotiated video timestamps from a subarray and rejects truncated frames", () => {
    const bytes = new Uint8Array(51).subarray(3);
    const view = new DataView(bytes.buffer, bytes.byteOffset);
    bytes.set([78, 68, 83, 49, 1, 45, 52, 1]);
    view.setUint32(8, 1920, true);
    view.setUint32(12, 1080, true);
    view.setBigUint64(16, 1700000000000n, true);
    view.setUint32(24, 2300, true);
    view.setUint32(28, 5100, true);
    view.setBigUint64(32, 1700000000015n, true);
    expect(decodeVideoFrameBuffer(bytes)).toMatchObject({
      srcWidth: 1920, srcHeight: 1080, ptsMs: 1700000000000,
      stream: { codec: "H.264", targetFps: 45, tier: 1, captureMs: 2.3, encodeMs: 5.1, receivedMs: 1700000000015 },
    });
    expect(decodeVideoFrameBuffer(bytes.subarray(0, 40))).toBeNull();
  });

  it("locks incoming call buttons while accept promise is pending and supports mobile pagination tabs", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(false);
    let resolveAccept!: (snap: Awaited<ReturnType<typeof harness.bridge.getSnapshot>>) => void;
    const acceptSpy = vi.fn(
      () =>
        new Promise<Awaited<ReturnType<typeof harness.bridge.getSnapshot>>>((resolve) => {
          resolveAccept = resolve;
        }),
    );
    harness.bridge.acceptCall = acceptSpy;

    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await screen.findByText(/Device ID: 719283645/);

    const mobileNav = screen.getByRole("navigation", { name: "Mobile pagination navigation" });
    await user.click(within(mobileNav).getByRole("button", { name: "Me" }));
    expect(
      await screen.findByRole("heading", { name: "Server & Device Settings", level: 1 }),
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Activity Log" }));
    expect(
      await screen.findByRole("heading", { name: "Runtime & Security Audit Log", level: 1 }),
    ).toBeInTheDocument();

    act(() => {
      harness.pushIncomingCall("482910374", "control");
    });

    const allowBtn = await screen.findByRole("button", { name: "Allow Control" });
    await user.click(allowBtn);
    await user.click(allowBtn);
    expect(acceptSpy).toHaveBeenCalledTimes(1);
    expect(allowBtn).toBeDisabled();
    expect(screen.getByRole("button", { name: "Reject" })).toBeDisabled();
    expect(screen.getByText(/Waiting for system screen sharing authorization/)).toBeInTheDocument();

    const snap = await harness.bridge.getSnapshot();
    await act(async () => {
      resolveAccept(snap);
    });
  });

  it("opens native login while offline and never forwards the NovaDesk password", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    harness.pushOnlineState(false);
    const connect = vi.spyOn(harness.bridge, "connectSystemLogin").mockResolvedValue(undefined);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await user.type(await screen.findByLabelText("Access Password (optional)"), "private");
    await user.click(screen.getByText("System remote login (RDP)"));
    const host = screen.getByLabelText("Hostname or IP address");
    const open = screen.getByRole("button", { name: "Open Remote Desktop" });
    await user.type(host, "123456789");
    await user.click(open);
    expect(connect).not.toHaveBeenCalled();
    await user.clear(host);
    await user.type(host, "lab.example");
    await user.click(open);
    expect(connect.mock.calls).toEqual([["lab.example", 3389]]);
    expect(await screen.findByText(/Client launch requested/)).toBeInTheDocument();
  });

  it("refreshes the system service status independently of unattended access", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    vi.spyOn(bridge, "systemLoginStatus").mockResolvedValueOnce("disabled").mockResolvedValue("running");
    const settings = vi.spyOn(bridge, "systemLoginSettings").mockResolvedValue(undefined);
    render(<App bridge={bridge} initialLocale="en-US" />);
    await user.click(await screen.findByRole("button", { name: "Server & Settings" }));
    expect(await screen.findByText("Local service disabled")).toBeInTheDocument();
    await user.click(screen.getByText("Open system settings"));
    expect(settings).toHaveBeenCalledOnce();
    await user.click(screen.getByText("Refresh status"));
    expect(await screen.findByText("Local service running")).toBeInTheDocument();
    expect((await bridge.getSnapshot()).host_auth.unattended.enabled).toBe(false);
  });

  it("keeps startup independent and saves or revokes unattended access", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    const initial = await bridge.getSnapshot();
    initial.host_auth.known_peers = { "123456789": "ab".repeat(32) };
    vi.spyOn(bridge, "getSnapshot").mockResolvedValueOnce(initial);
    render(<App bridge={bridge} initialLocale="en-US" />);
    await user.click(await screen.findByRole("button", { name: "Server & Settings" }));
    const toggle = screen.getByLabelText("Unattended access");
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    expect(screen.getByLabelText(/Allow unattended control/)).not.toBeChecked();
    await user.click(screen.getByRole("checkbox", { name: /ABAB-ABAB/ }));
    const save = screen.getByRole("button", { name: "Save Security Policy" });
    await user.click(save);
    expect((await bridge.getSnapshot()).host_auth.unattended).toEqual({
      enabled: true, allow_control: false, trusted: initial.host_auth.known_peers,
    });
    await user.click(screen.getByRole("checkbox", { name: /ABAB-ABAB/ }));
    await user.click(toggle);
    await user.click(save);
    expect((await bridge.getSnapshot()).host_auth.unattended.trusted).toEqual({});
    await user.click(screen.getByLabelText("Start NovaDesk at sign-in"));
    expect(await bridge.loginStartup()).toBe(true);
    expect((await bridge.getSnapshot()).host_auth.unattended.enabled).toBe(false);
  });

  it("shows unattended readiness warnings and toggles start minimized", async () => {
    const user = userEvent.setup();
    const { bridge } = createTestBridge(true);
    vi.spyOn(bridge, "presenceServiceStatus").mockResolvedValue("not_installed");
    vi.spyOn(bridge, "waylandPortalStatus").mockResolvedValue({
      is_wayland: true,
      control_token_saved: false,
      view_token_saved: true,
    });
    const preauth = vi.spyOn(bridge, "preauthorizeWayland").mockResolvedValue({
      is_wayland: true,
      control_token_saved: true,
      view_token_saved: true,
    });
    render(<App bridge={bridge} initialLocale="en-US" />);
    await user.click(await screen.findByRole("button", { name: "Server & Settings" }));
    const minToggle = await screen.findByLabelText("Start minimized to system tray");
    expect(minToggle).not.toBeChecked();
    await user.click(minToggle);
    expect((await bridge.getSnapshot()).start_minimized).toBe(true);

    await user.click(screen.getByLabelText("Unattended access"));
    expect(await screen.findByText(/no permanent password or trusted device/i)).toBeInTheDocument();
    expect(screen.getByText("Not installed")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Authorize control" }));
    expect(preauth).toHaveBeenCalledWith("control");
  });

  it("allows trusting a connected controller from the host session view", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    const pin = "ab".repeat(32);
    const orig = harness.bridge.getSnapshot.bind(harness.bridge);
    const origAccept = harness.bridge.acceptCall.bind(harness.bridge);
    const origSub = harness.bridge.subscribe.bind(harness.bridge);
    const withPeer = <T extends { host_auth: { known_peers: Record<string, string> } }>(s: T): T => ({
      ...s,
      host_auth: { ...s.host_auth, known_peers: { "555666777": pin } },
    });
    vi.spyOn(harness.bridge, "getSnapshot").mockImplementation(async () => withPeer(await orig()));
    vi.spyOn(harness.bridge, "acceptCall").mockImplementation(async (sid, sc) => withPeer(await origAccept(sid, sc)));
    vi.spyOn(harness.bridge, "subscribe").mockImplementation((cb) => origSub((s) => cb(withPeer(s))));
    const trustSpy = vi.spyOn(harness.bridge, "trustPeer").mockResolvedValue(withPeer(await orig()));
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await screen.findByRole("button", { name: "Server & Settings" });
    act(() => harness.pushIncomingCall("555666777", "control"));
    await user.click(await screen.findByRole("button", { name: "Allow Control" }));
    const trustBtn = await screen.findByRole("button", { name: "Trust this device" });
    await user.click(trustBtn);
    expect(trustSpy).toHaveBeenCalledWith("555666777", true);
  });

  it("triggers immediate signal reconnect when browser comes back online while offline", async () => {
    const harness = createTestBridge(true);
    const reconnectSpy = vi.spyOn(harness.bridge, "reconnectSignal");
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    await screen.findByRole("button", { name: "Server & Settings" });

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(reconnectSpy).not.toHaveBeenCalled();

    act(() => harness.pushOnlineState(false));
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(reconnectSpy).toHaveBeenCalledTimes(1);
  });

  it("supports one-time/permanent password connections, OTP controls, and rejection messages", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);

    expect(await screen.findByText(/Device ID: 482910374/)).toBeInTheDocument();

    // Host OTP starts masked, reveals on Show click, rotates on Refresh
    expect(screen.getByText("••••••")).toBeInTheDocument();
    const revealOtpBtn = screen.getByRole("button", { name: "Show One-Time Password" });
    await user.click(revealOtpBtn);
    expect(revealOtpBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText("A3K9M2")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByText("K7P4R9")).toBeInTheDocument();

    // Outbound connection with optional access password & visibility toggle
    await user.type(screen.getByLabelText("Remote Device ID"), "918273645");
    const pwInput = screen.getByLabelText("Access Password (optional)");
    expect(pwInput).toHaveAttribute("type", "password");
    await user.type(pwInput, "K7P4R9");
    const togglePeerPwBtn = screen.getByRole("button", {
      name: "Show Access Password (optional)",
    });
    await user.click(togglePeerPwBtn);
    expect(togglePeerPwBtn).toHaveAttribute("aria-pressed", "true");
    expect(pwInput).toHaveAttribute("type", "text");

    await user.click(screen.getByRole("button", { name: "Request Control" }));
    expect(harness.sentCallPasswords).toEqual(["K7P4R9"]);

    // Rejection reason displays localized explanation
    act(() => {
      harness.pushRemoteReject("invalid_password");
    });
    expect(
      await screen.findByText("Rejected by peer: invalid access password."),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Return to Idle" }));
    await user.click(screen.getByRole("button", { name: "My Devices" }));
    expect(screen.getByLabelText("Access Password (optional)")).toHaveValue("");

    // Configure permanent password and require_password policy in Settings
    await user.click(screen.getByRole("button", { name: "Server & Settings" }));
    await user.click(
      screen.getByRole("checkbox", {
        name: "Require password for incoming connections (block promptless calls)",
      }),
    );
    await user.type(
      screen.getByLabelText("Set or Update Permanent Password"),
      "LongTermPass#2026",
    );
    await user.click(screen.getByRole("button", { name: "Save Security Policy" }));
    expect(await screen.findByText("Permanent Password: Set")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "My Devices" }));
    expect(screen.getByText("Policy: Password Required")).toBeInTheDocument();
  });

  it("supports directional tab transitions and dismissing error banners", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    const viewTransitionMock = vi.fn((cb: () => void) => {
      cb();
      return { finished: Promise.resolve() };
    });
    const docWithVt = document as unknown as {
      startViewTransition?: (cb: () => void) => { finished: Promise<void> };
    };
    const originalVt = docWithVt.startViewTransition;
    docWithVt.startViewTransition = viewTransitionMock;

    try {
      const { container } = render(<App bridge={harness.bridge} initialLocale="en-US" />);
      expect(await screen.findByText(/Device ID: 482910374/)).toBeInTheDocument();

      // Forward tab transition: devices -> logs
      await user.click(screen.getByRole("button", { name: "Activity Log" }));
      const panelForward = container.querySelector(".uu-tab-panel");
      expect(panelForward).toHaveAttribute("data-tab", "logs");
      expect(panelForward).toHaveAttribute("data-dir", "forward");
      expect(viewTransitionMock).toHaveBeenCalledTimes(1);

      // Backward tab transition: logs -> devices
      await user.click(screen.getByRole("button", { name: "My Devices" }));
      const panelBackward = container.querySelector(".uu-tab-panel");
      expect(panelBackward).toHaveAttribute("data-tab", "devices");
      expect(panelBackward).toHaveAttribute("data-dir", "backward");
      expect(viewTransitionMock).toHaveBeenCalledTimes(2);

      // Trigger an error and dismiss the error banner
      await user.click(screen.getByRole("button", { name: "Request Control" }));
      const alert = await screen.findByRole("alert");
      expect(alert).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Dismiss error" }));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      docWithVt.startViewTransition = originalVt;
    }
  });

  it("localizes activity logs into zh-CN and preserves English logs in en-US", async () => {
    expect(
      formatLogEntry("Device 598370436 ready (0AB2-41D7-2230-B984)", "zh-CN"),
    ).toBe("设备 598370436 已就绪（指纹 0AB2-41D7-2230-B984）");
    expect(
      formatLogEntry("Connected & registered at wss://relay.luoqingciya.cn:18081/ws/v1", "zh-CN"),
    ).toBe("已连接并注册到信令服务器：wss://relay.luoqingciya.cn:18081/ws/v1");
    expect(
      formatLogEntry("Rejected 221882261: access password required", "zh-CN"),
    ).toBe("已拒绝 221882261：需要提供访问密码");
    expect(
      formatLogEntry("Host capture failed to start: Portal SelectSources failed", "zh-CN"),
    ).toBe("本机画面采集启动失败：Portal SelectSources failed");
    expect(formatLogEntry("Updated host access password policy", "zh-CN")).toBe(
      "已更新本机访问密码策略",
    );
    expect(formatLogEntry("Updated host access password policy", "en-US")).toBe(
      "Updated host access password policy",
    );

    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="en-US" />);
    expect(await screen.findByText(/Device ID: 482910374/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Activity Log" }));
    expect(await screen.findByText("Client initialized")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "简体中文" }));
    expect(await screen.findByText("客户端已初始化")).toBeInTheDocument();
  });

  it("opens desktop popup viewer on active control, minimizes to UU card, and supports ?view=remote", async () => {
    const user = userEvent.setup();
    const harness = createTestBridge(true);
    render(<App bridge={harness.bridge} initialLocale="zh-CN" />);

    expect(await screen.findByText(/本机识别码：482910374/)).toBeInTheDocument();
    await user.type(screen.getByLabelText("输入对端设备识别码"), "918273645");
    await user.click(screen.getByRole("button", { name: "请求远程控制" }));

    act(() => {
      harness.pushRemoteAccept("control", "direct");
    });

    // Popup viewer auto-opens for desktop controller
    const minimizeBtn = await screen.findByRole("button", { name: "收起远控窗口" });
    expect(screen.getByText("已建立远程连接")).toBeInTheDocument();

    // Minimize popup -> main UU card remains visible with "显示远控窗口"
    await user.click(minimizeBtn);
    expect(screen.queryByRole("button", { name: "收起远控窗口" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "显示远控窗口" }));
    expect(await screen.findByRole("button", { name: "收起远控窗口" })).toBeInTheDocument();
  });

  it("uses native title bar controls and keeps the stream attached while scaling", async () => {
    window.history.pushState({}, "", "/?view=remote");
    const user = userEvent.setup();
    const commands: string[] = [];
    let maximized = false;
    mockWindows("remote-viewer");
    mockIPC(cmd => {
      commands.push(cmd);
      if (cmd === "plugin:window|toggle_maximize") maximized = !maximized;
      if (cmd === "plugin:window|is_maximized") return maximized;
      return false;
    });
    try {
      const harness = createTestBridge(true);
      const { bridge } = harness;
      bridge.isNativeDesktopWindow = true;
      const attach = vi.spyOn(bridge, "attachVideoChannel");
      const close = vi.spyOn(bridge, "closeRemoteWindow");
      await bridge.saveDevice("918273645", "Studio");
      await bridge.startCall("918273645", "control");
      harness.pushRemoteAccept("control");
      render(<App bridge={bridge} initialLocale="en-US" />);
      expect(await screen.findByText("Studio")).toBeInTheDocument();
      expect(screen.getByText("Display 1 (Primary)")).toBeInTheDocument();
      await user.click(screen.getByTitle("Maximize"));
      await user.click(await screen.findByTitle("Restore"));
      expect(maximized).toBe(false);
      await user.click(screen.getByTitle("Minimize Window"));
      expect(commands).toContain("plugin:window|minimize");
      await user.click(screen.getByRole("button", { name: "Control center" }));
      await user.click(screen.getByRole("button", { name: "100% Actual" }));
      expect(attach).toHaveBeenCalledTimes(1);
      await user.click(screen.getByRole("button", { name: "Fullscreen" }));
      expect(commands).toContain("plugin:window|set_fullscreen");
      await user.keyboard("{Escape}");
      expect(commands.filter(c => c === "plugin:window|set_fullscreen")).toHaveLength(2);
      await user.click(screen.getByTitle("Close window (keep session active)"));
      expect(close).toHaveBeenCalledTimes(1);
      expect((await bridge.getSnapshot()).session.kind).toBe("active");
    } finally {
      clearMocks();
      window.history.pushState({}, "", "/");
    }
  });

  it("renders dedicated full-bleed viewer when launched with ?view=remote", async () => {
    window.history.pushState({}, "", "/?view=remote");
    try {
      const harness = createTestBridge(true);
      await harness.bridge.startCall("918273645", "control");
      harness.pushRemoteAccept("control", "direct");
      render(<App bridge={harness.bridge} initialLocale="en-US" />);
      expect(await screen.findByText("Path: Direct (LAN)")).toBeInTheDocument();
      expect(
        screen.getByLabelText("Click the viewport to send live mouse & keyboard input"),
      ).toBeInTheDocument();
    } finally {
      window.history.pushState({}, "", "/");
    }
  });

  it("skips host-only probes in ?view=remote and keeps ResizeObserver stable across telemetry ticks", async () => {
    window.history.pushState({}, "", "/?view=remote");
    let observerCount = 0;
    let disconnectCount = 0;
    class TrackingResizeObserver {
      constructor() {
        observerCount += 1;
      }
      observe() {}
      unobserve() {}
      disconnect() {
        disconnectCount += 1;
      }
    }
    vi.stubGlobal("ResizeObserver", TrackingResizeObserver);
    try {
      const harness = createTestBridge(true);
      const loginSpy = vi.spyOn(harness.bridge, "loginStartup");
      const presenceSpy = vi.spyOn(harness.bridge, "presenceServiceStatus");
      const portalSpy = vi.spyOn(harness.bridge, "waylandPortalStatus");
      const sysLoginSpy = vi.spyOn(harness.bridge, "systemLoginStatus");
      let pushSnap!: (s: Awaited<ReturnType<typeof harness.bridge.getSnapshot>>) => void;
      const origSub = harness.bridge.subscribe.bind(harness.bridge);
      vi.spyOn(harness.bridge, "subscribe").mockImplementation((cb) => {
        pushSnap = cb;
        return origSub(cb);
      });

      await harness.bridge.startCall("918273645", "control");
      harness.pushRemoteAccept("control", "direct");
      const snap = await harness.bridge.getSnapshot();
      snap.displays = [
        { id: 1, x: 0, y: 0, width: 3840, height: 1080, primary: true, scale_factor: 1 },
        { id: 2, x: 0, y: 0, width: 1920, height: 1080, primary: true, scale_factor: 1 },
        { id: 3, x: 1920, y: 0, width: 1920, height: 1080, primary: false, scale_factor: 1 },
      ];
      vi.spyOn(harness.bridge, "getSnapshot").mockResolvedValueOnce(structuredClone(snap));

      render(<App bridge={harness.bridge} initialLocale="en-US" />);
      expect(await screen.findByText("Path: Direct (LAN)")).toBeInTheDocument();

      // Host-only settings probes must never fire in the dedicated remote viewer window.
      expect(loginSpy).not.toHaveBeenCalled();
      expect(presenceSpy).not.toHaveBeenCalled();
      expect(portalSpy).not.toHaveBeenCalled();
      expect(sysLoginSpy).not.toHaveBeenCalled();

      expect(observerCount).toBe(1);
      expect(disconnectCount).toBe(0);

      // Push cloned multi-monitor snapshots with changing RTT; ResizeObserver must stay attached.
      act(() => {
        const tick1 = structuredClone(snap);
        tick1.connection.rtt_ms = 11;
        pushSnap(tick1);
        const tick2 = structuredClone(snap);
        tick2.connection.rtt_ms = 17;
        pushSnap(tick2);
      });
      expect(observerCount).toBe(1);
      expect(disconnectCount).toBe(0);
    } finally {
      vi.unstubAllGlobals();
      window.history.pushState({}, "", "/");
    }
  });
});
