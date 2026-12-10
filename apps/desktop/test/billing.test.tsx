import { render, screen, waitFor, cleanup, fireEvent } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "@revisit/core";

const HOSTILE = "<img src=x onerror=alert(1)>";
const calls: { cmd: string; args: unknown }[] = [];

const bill = {
  id: 7, number: "INV/26-27/0001", docType: "bill_of_supply", status: "final", createdAt: 0, date: "2026-12-10", time: "10:30",
  customerName: HOSTILE, customerPhone: "+919876543210", userName: HOSTILE, extras: { tableToken: "T-12", followUpOn: null, alterationDue: null },
  lines: [{ name: HOSTILE, variant: null, hsnSac: null, unitPricePaise: 25000, qty: 1, grossPaise: 25000, discountPaise: 0,
    taxablePaise: 25000, gstRateBp: 0, cgstPaise: 0, sgstPaise: 0, igstPaise: 0, staffName: null }],
  payments: [{ mode: "upi", amountPaise: 25000 }], subtotalPaise: 25000, discountPaise: 0, loyaltyPaise: 0, taxablePaise: 25000,
  cgstPaise: 0, sgstPaise: 0, igstPaise: 0, roundoffPaise: 0, totalPaise: 25000, pricesIncludeTax: true,
  cancelsNumber: null, cancelledByNumber: null, cancelReason: null, offerLabel: null, offerPaise: 0,
};

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "catalog_list":
        return [{ id: 1, type: "service", name: "Haircut", category: "Hair", pricePaise: 25000, isFree: false, gstRateBp: 0,
          hsnSac: null, durationMin: 30, validityDays: null, sessions: null, variants: [], stock: null, active: true }];
      case "top_items": return [];
      case "parked_list": return [];
      case "staff_for_billing": return [];
      case "billing_settings_get":
        return { paymentModes: ["cash", "upi"], upiId: "shop@okaxis", footer: "Thanks", roundToRupee: true, paperWidthMm: 80 };
      case "bill_preview":
        return { lines: [], docType: "bill_of_supply", loyaltyOffer: null, loyaltyAppliedPaise: 0, offersAvailable: [], offerAppliedPaise: 0, needsApproval: false, discountCapBp: 1000, memberships: [],
          calc: { lines: [{ grossPaise: 25000, discountPaise: 0, lineDiscountPaise: 0, taxablePaise: 25000, cgstPaise: 0, sgstPaise: 0, igstPaise: 0, totalPaise: 25000 }],
            subtotalPaise: 25000, lineDiscountPaise: 0, billDiscountPaise: 0, discountPaise: 0, taxablePaise: 25000, cgstPaise: 0,
            sgstPaise: 0, igstPaise: 0, taxPaise: 0, roundoffPaise: 0, totalPaise: 25000, discountBp: 0 } };
      case "bill_save": return { id: 7, number: bill.number, totalPaise: 25000 };
      case "receipt":
        return { business: { name: HOSTILE, address: "MG Road", phone: "9822012345", invoicePrefix: "INV", gstStatus: "unregistered",
          gstin: null, legalName: null, stateCode: "27", fyStartMonth: 4 }, logo: null, footer: HOSTILE, paperWidthMm: 58, bill };
      case "upi_qr":
        return { link: "upi://pay?pa=shop@okaxis", size: 2, modules: [true, false, false, true] };
      default:
        throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { Billing } from "../src/screens/Billing";

const profile = {
  id: "salon", terminology: { item: "Service", items: "Services", customer: "Client", customers: "Clients", catalogHeadline: "x" },
  modules: [], defaultGstRateBp: 0, catalogTemplates: [{ type: "service" }],
} as unknown as Profile;

afterEach(() => { cleanup(); calls.length = 0; });

describe("billing screen", () => {
  it("sends only ids and quantities; totals come from the backend", async () => {
    render(<Billing profile={profile} role="staff" userId={2} userName="Asha" />);
    fireEvent.click(await screen.findByText("Haircut"));
    const save = await screen.findByRole("button", { name: /Save bill · ₹250/ });
    // Choosing UPI shows a QR with the amount for the customer to scan.
    fireEvent.click(screen.getByRole("radio", { name: "UPI" }));
    const qr = await screen.findByRole("img", { name: /UPI QR/ });
    expect(qr.querySelectorAll("rect[fill='#000']").length).toBe(2);
    expect(calls.find((c) => c.cmd === "upi_qr")!.args).toEqual({ amountPaise: 25000 });
    fireEvent.click(screen.getByRole("radio", { name: "Cash" }));
    fireEvent.click(save);
    await waitFor(() => expect(calls.some((c) => c.cmd === "bill_save")).toBe(true));
    const input = (calls.find((c) => c.cmd === "bill_save")!.args as { input: Record<string, unknown> }).input;
    expect(input).toEqual({
      draft: { customerId: null, lines: [{ itemId: 1, variant: null, qty: 1, discount: { kind: "none" }, staffId: null, useMembership: null }], applyMilestone: null, offerCode: null, extras: { tableToken: null, followUpOn: null, alterationDue: null }, buyer: null, placeOfSupply: null },
      payments: [{ mode: "cash", amountPaise: 25000, reference: null }],
      expectedTotalPaise: 25000,
      approver: null,
    });
    // The saved bill is shown as a receipt, with every name rendered as text.
    await screen.findByText("INV/26-27/0001");
    expect(document.querySelector("img[src=x]")).toBeNull();
    expect(screen.getAllByText(HOSTILE).length).toBeGreaterThan(2);
    expect(screen.getByText("Token T-12")).toBeTruthy();
    expect(document.querySelector(".receipt")?.getAttribute("data-paper")).toBe("58");

  });

  it("keeps an unfinished bill through an auto-lock, for the same person only", async () => {
    const first = render(<Billing profile={profile} role="staff" userId={5} userName="Asha" />);
    fireEvent.click(await screen.findByText("Haircut"));
    await screen.findByRole("button", { name: /One more/ });
    first.unmount(); // the screen is thrown away when the app locks
    const other = render(<Billing profile={profile} role="staff" userId={6} userName="Ravi" />);
    await screen.findByText("Haircut");
    expect(screen.queryByRole("button", { name: /One more/ })).toBeNull();
    other.unmount();
    render(<Billing profile={profile} role="staff" userId={5} userName="Asha" />);
    expect(await screen.findByRole("button", { name: /One more/ })).toBeTruthy();
  });
});
