import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { createTestBridge, type ShareStatus } from "../api/clientBridge";
import { SessionShare } from "./SessionShare";

const idle: ShareStatus = { phase: "idle", id: "", name: null, size: 0, done: 0, text: null };

it("only reads the clipboard on request and sends reviewed text", async () => {
  const user = userEvent.setup();
  const { bridge } = createTestBridge(true);
  const read = vi.spyOn(navigator.clipboard, "readText").mockResolvedValue("hello");
  let status = idle;
  const calls = vi.spyOn(bridge, "shareAction").mockImplementation(async (_, action) => {
    if (action === "text") status = { ...idle, phase: "offered", id: "7", size: 6 };
    if (action === "cancel") status = { ...idle, phase: "stopped" };
    return status;
  });
  render(<SessionShare sessionId="s" bridge={bridge} zh={false} />);
  await user.click(await screen.findByText("Clipboard & files"));
  expect(read).not.toHaveBeenCalled();
  await user.click(screen.getByText("Paste"));
  const field = screen.getByLabelText("Text to send");
  expect(field).toHaveValue("hello");
  await user.type(field, "!");
  await user.click(screen.getByText("Send text"));
  expect(calls).toHaveBeenCalledWith("s", "text", "", "hello!");
  await user.click(await screen.findByText("Cancel transfer"));
  expect(calls).toHaveBeenCalledWith("s", "cancel", "7", undefined);
  expect(await screen.findByText("Cancelled or declined")).toBeInTheDocument();
});

it("does not write received text until the user chooses copy", async () => {
  const user = userEvent.setup();
  const { bridge } = createTestBridge(true);
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  let status: ShareStatus = { ...idle, phase: "incoming", id: "22", size: 3 };
  vi.spyOn(bridge, "shareAction").mockImplementation(async (_, action) => {
    if (action === "accept") status = { ...status, phase: "received", text: "abc", done: 3 };
    return status;
  });
  render(<SessionShare sessionId="s" bridge={bridge} zh />);
  await user.click(await screen.findByText("接收"));
  expect(await screen.findByLabelText("收到的文本")).toHaveValue("abc");
  expect(write).not.toHaveBeenCalled();
  await user.click(screen.getByText("复制到剪贴板"));
  expect(write).toHaveBeenCalledWith("abc");
});

it("keeps received files available when the destination exists", async () => {
  const user = userEvent.setup();
  const { bridge } = createTestBridge(true);
  const calls = vi.spyOn(bridge, "shareAction").mockImplementation(async (_, action) => {
    if (action === "save") throw "exists";
    return { ...idle, phase: "received", name: "report.pdf", id: "9", size: 32, done: 32 };
  });
  render(<SessionShare sessionId="s" bridge={bridge} zh={false} />);
  await user.click(await screen.findByText("Save as…"));
  expect(calls).toHaveBeenCalledWith("s", "save", "9", undefined);
  expect(await screen.findByRole("alert")).toHaveTextContent("File already exists");
  expect(screen.getByText("report.pdf")).toBeInTheDocument();
});

it("shows the resume offset and requires confirmation", async () => {
  const user = userEvent.setup();
  const { bridge } = createTestBridge(true);
  let status: ShareStatus = { ...idle, phase: "incoming", id: "98", extended: true,
    name: "records.bin", done: 65536, size: 9 * 1048576 };
  const calls = vi.spyOn(bridge, "shareAction").mockImplementation(async (_, action) => {
    if (action === "accept") status = { ...status, phase: "receiving" };
    return status;
  });
  render(<SessionShare sessionId="s" bridge={bridge} zh />);
  expect(await screen.findByText("64.0 KiB / 9.00 MiB")).toBeInTheDocument();
  expect(calls.mock.calls.every(call => call[1] === "status")).toBe(true);
  await user.click(screen.getByText("继续接收"));
  expect(calls).toHaveBeenCalledWith("s", "accept", "98", undefined);
  expect(await screen.findByRole("progressbar")).toHaveAttribute("value", "65536");
});

it("clears queued files independently from transfer history", async () => {
  const user = userEvent.setup();
  const { bridge } = createTestBridge(true);
  let status: ShareStatus = { ...idle, phase: "waiting_save", id: "15", name: "one.txt", size: 2,
    extended: true, queue: ["two.txt"], history: [{name: "one.txt", result: "sent", size: 2, at: 1, outgoing: true}] };
  const calls = vi.spyOn(bridge, "shareAction").mockImplementation(async (_, action) => {
    if (action === "clear_queue") status = { ...status, id: "", queue: [], phase: "sent" };
    if (action === "clear_history") status = { ...status, history: [] };
    return status;
  });
  render(<SessionShare sessionId="s" bridge={bridge} zh={false} />);
  await user.click(await screen.findByText(/Queued · 1/));
  expect(screen.getByText("two.txt")).toBeVisible();
  await user.click(screen.getByText("Clear queued files"));
  expect(calls).toHaveBeenCalledWith("s", "clear_queue", "15", undefined);
  expect(screen.queryByText("two.txt")).toBeNull();
  await user.click(screen.getByText(/Session transfer history/));
  await user.click(screen.getByText("Clear history"));
  expect(screen.queryByText(/Session transfer history/)).toBeNull();
});
