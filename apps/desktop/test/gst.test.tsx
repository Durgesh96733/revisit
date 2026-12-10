import { render, screen, cleanup, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const HOSTILE = "<b>Acme</b><img src=x onerror=alert(1)>";
const calls: { cmd: string; args: unknown }[] = [];
let issues: { level: string; kind: string; message: string }[] = [];

const tot = { taxablePaise: 50000, igstPaise: 9000, cgstPaise: 0, sgstPaise: 0 };
const bill = {
  id: 9, number: "GST/26-27/0004", docType: "tax_invoice", status: "final", createdAt: 0, date: "2026-12-10", time: "11:00",
  customerName: null, customerPhone: null, userName: "Durga", extras: { tableToken: null, followUpOn: null, alterationDue: null },
  lines: [{ name: "Haircut", variant: null, hsnSac: "999721", unitPricePaise: 25000, qty: 2, grossPaise: 50000, discountPaise: 0,
    taxablePaise: 50000, gstRateBp: 1800, cgstPaise: 0, sgstPaise: 0, igstPaise: 9000, staffName: null }],
  payments: [{ mode: "upi", amountPaise: 59000 }], subtotalPaise: 50000, discountPaise: 0, loyaltyPaise: 0, taxablePaise: 50000,
  cgstPaise: 0, sgstPaise: 0, igstPaise: 9000, roundoffPaise: 0, totalPaise: 59000, pricesIncludeTax: false,
  cancelsNumber: null, cancelledByNumber: null, cancelReason: null, offerLabel: null, offerPaise: 0,
  cancelsDate: null, interState: true,
  gst: { posCode: "29", posName: "Karnataka", posReason: null, buyerGstin: "29AABCA1234B1Z5", buyerName: HOSTILE, buyerAddress: "Plot 4" },
};

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "receipt":
        return {
          business: { name: "Glow Salon", address: "12 MG Road, Pune", phone: "9822012345", invoicePrefix: "GST", gstStatus: "regular",
            gstin: "27AAPFG1234K1Z1", legalName: "Glow Beauty Services LLP", stateCode: "27", fyStartMonth: 4 },
          stateName: "Maharashtra", logo: null, footer: "", paperWidthMm: 80, bill,
          amountInWords: "Rupees Five Hundred Ninety Only",
          taxByRate: [{ gstRateBp: 1800, taxablePaise: 50000, cgstPaise: 0, sgstPaise: 0, igstPaise: 9000 }],
          showReverseCharge: true, signatory: "Durga Patil",
        };
      case "gst_summary":
        return {
          from: (args as { from: string }).from, to: (args as { to: string }).to, status: "regular", gstin: "27AAPFG1234K1Z1",
          sections: [{ section: "b2b", count: 1, tot }], gstr3b: { outwardTaxable: tot, nilExemptPaise: 0, interstateUnregistered: [] },
          registerNet: tot, compositionTurnoverPaise: null, issues, filed: false, canFile: true, filings: [],
        };
      case "gst_export": return true;
      default:
        throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { ReceiptView } from "../src/components/Receipt";
import { Gst, periodOf } from "../src/screens/Gst";

afterEach(() => { cleanup(); calls.length = 0; issues = []; });

describe("GST", () => {
  it("prints every mandatory tax invoice field, with text from the DB as text", async () => {
    render(<ReceiptView id={9} />);
    await screen.findByText("TAX INVOICE");
    const text = document.body.textContent ?? "";
    for (const want of [
      "Glow Salon", "Glow Beauty Services LLP", "12 MG Road, Pune", "GSTIN: 27AAPFG1234K1Z1", "State: Maharashtra (27)",
      "GST/26-27/0004", "10/12/2026", "Bill to:", "GSTIN: 29AABCA1234B1Z5", "Plot 4", "Place of supply: Karnataka (29)",
      "HSN/SAC 999721", "Taxable ₹500 @ 18%", "IGST", "Total tax", "Rupees Five Hundred Ninety Only",
      "Whether tax is payable on reverse charge: No", "For Glow Beauty Services LLP", "Durga Patil", "Authorised signatory",
    ]) {
      expect(text, want).toContain(want);
    }
    expect(text).toContain(HOSTILE);
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("b")).toBeNull();
  });

  it("works out months and GST quarters", () => {
    expect(periodOf("month", "2024-02")).toEqual(["2024-02-01", "2024-02-29"]);
    expect(periodOf("quarter", "2026-05")).toEqual(["2026-04-01", "2026-06-30"]);
    expect(periodOf("quarter", "2027-03")).toEqual(["2027-01-01", "2027-03-31"]);
  });

  it("managers see the summary but only the owner can save files", async () => {
    render(<Gst role="manager" />);
    await screen.findByText("Only the owner can save GST files.");
    expect(screen.queryByText("GSTR-1 file for the portal (JSON)")).toBeNull();
    expect(screen.queryByText("Mark as filed")).toBeNull();
  });

  it("blocks exports while there are errors, then exports the chosen period", async () => {
    issues = [{ level: "error", kind: "hsn", message: "Bill GST/1 — Haircut: no HSN/SAC code." }];
    render(<Gst role="owner" />);
    const btn = await screen.findByText("GSTR-1 file for the portal (JSON)");
    expect((btn as HTMLButtonElement).disabled).toBe(true);
    expect(document.body.textContent).toContain("no HSN/SAC code");
    cleanup();

    issues = [];
    render(<Gst role="owner" />);
    fireEvent.click(await screen.findByText("GSTR-1 file for the portal (JSON)"));
    await waitFor(() => expect(calls.some((c) => c.cmd === "gst_export")).toBe(true));
    const call = calls.find((c) => c.cmd === "gst_export")!.args as { kind: string; from: string; to: string; password: null };
    expect(call.kind).toBe("gstr1Json");
    expect(call.from.endsWith("-01")).toBe(true);
    expect(call.password).toBeNull();
    await screen.findByText("File saved.");
  });
});
