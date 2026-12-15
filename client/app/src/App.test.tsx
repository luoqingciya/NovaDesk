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
});
