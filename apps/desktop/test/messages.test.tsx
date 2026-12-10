import { render, screen, waitFor, cleanup, fireEvent } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const HOSTILE = "<img src=x onerror=alert(1)>";
const calls: { cmd: string; args: unknown }[] = [];
let status = "queued";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "messages_queue":
        return {
          items: [{ id: 3, customerId: 9, name: HOSTILE, phone: "+919876543210", kind: "winback", body: `Hi ${HOSTILE}\n\nReply STOP to stop offers.`, status, mode: null, error: null, dueOn: "2026-12-10" }],
          mode: "assisted", quietNow: false, quietMessage: null, sentToday: 0, dailyCap: 50, cloudPaused: null,
          plan: { winbacks: 1, birthdays: 0, anniversaries: 0, capped: false },
        };
      case "message_open": status = "opened"; return null;
      case "message_mark": status = "sent"; return null;
      default: throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { Messages } from "../src/screens/Messages";

afterEach(() => { cleanup(); calls.length = 0; status = "queued"; });

describe("messages queue (assisted send)", () => {
  it("opens WhatsApp through the backend, then asks whether it was sent", async () => {
    render(<Messages canSendAll />);
    fireEvent.click(await screen.findByRole("button", { name: "Send on WhatsApp" }));
    await screen.findByRole("dialog");
    expect(calls.find((c) => c.cmd === "message_open")!.args).toEqual({ id: 3 });
    fireEvent.click(screen.getByRole("button", { name: "Yes, sent" }));
    await waitFor(() => expect(calls.find((c) => c.cmd === "message_mark")?.args).toEqual({ id: 3, sent: true }));
  });

  it("shows customer text as plain text", async () => {
    render(<Messages canSendAll />);
    await screen.findByRole("button", { name: "Send on WhatsApp" });
    expect(document.querySelector("img[src=x]")).toBeNull();
    expect(screen.getAllByText(new RegExp(HOSTILE.replace(/[()]/g, "\\$&"))).length).toBeGreaterThan(0);
  });
});
