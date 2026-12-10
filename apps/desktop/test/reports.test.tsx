import { render, screen, cleanup, fireEvent } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const HOSTILE = "=HYPERLINK(\"x\")<b>bold</b>";
const calls: { cmd: string; args: unknown }[] = [];
let reauthed = false;

const table = {
  title: "Sales by item", from: "2026-12-01", to: "2026-12-10",
  columns: [{ label: "Item", kind: "text" }, { label: "Qty", kind: "int" }, { label: "Amount", kind: "money" }],
  rows: [[HOSTILE, 2, 25000]], totals: [null, 2, 25000],
};

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "dashboard":
        return { date: "2026-12-10", salesPaise: 125000, bills: 4, newCustomers: 1, returningCustomers: 2, walkinBp: 2500, regulars: 7, atRisk: 3,
          winbacks30d: 4, cameBack30d: 1, recoveredMonthPaise: 50000, recoveredAllTimePaise: 90000, lowStock: 0, membershipsExpiring7d: 0, appointmentsToday: 0, messagesWaiting: 2 };
      case "report": return table;
      case "report_export":
        if ((args as { kind: string }).kind === "customerList" && !reauthed) throw { code: "reauth_required", message: "Enter your PIN again." };
        return true;
      case "reauth": reauthed = true; return null;
      default: throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { Reports } from "../src/screens/Reports";

afterEach(() => { cleanup(); calls.length = 0; reauthed = false; });

describe("reports", () => {
  it("shows the dashboard in plain words and money", async () => {
    render(<Reports role="manager" hasMemberships={false} />);
    expect(await screen.findByText("₹1,250")).toBeTruthy();
    expect(screen.getByText("1 of 4 came back")).toBeTruthy();
    // Text from the database is shown as text, never as markup.
    await screen.findByText(HOSTILE);
    expect(document.querySelector("b")).toBeNull();
  });

  it("only the owner sees the customer-list export", async () => {
    render(<Reports role="manager" hasMemberships={false} />);
    await screen.findByText(HOSTILE);
    expect(screen.queryByText("Customer list", { selector: "h2" })).toBeNull();
  });

  it("customer-list export asks for the PIN, then saves", async () => {
    render(<Reports role="owner" hasMemberships={false} />);
    const section = (await screen.findByText("Customer list", { selector: "h2" })).parentElement!;
    fireEvent.click(section.querySelector("button")!);
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(dialog.querySelector("input")!, { target: { value: "583920" } });
    fireEvent.click(screen.getByRole("button", { name: "Confirm" }));
    await screen.findByText("File saved.");
    const exports = calls.filter((c) => c.cmd === "report_export");
    expect(exports).toHaveLength(2);
    expect(exports[1]!.args).toMatchObject({ kind: "customerList", format: "xlsx" });
  });
});
