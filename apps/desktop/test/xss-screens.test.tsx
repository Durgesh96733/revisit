// Phase 7 (SECURITY.md 9.4 #25): every screen that shows stored text renders
// it as text. Each fixture puts the same hostile value in every text field a
// customer, staff member or owner can type.
import { render, screen, cleanup, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const P = `<img src=x onerror="window.__xss=1"><script>window.__xss=1</script><svg onload=alert(1)><a href="javascript:alert(1)">x</a><iframe src=//evil>`;
const DUP = { id: 2, name: P, phone: "+919876543211", visits: 1 };

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    switch (cmd) {
      case "customers_list":
        return [{ id: 1, name: P, phone: "+919876543210", status: "active", regular: true, visits: 3, lastVisit: "2026-12-01", totalSpendPaise: 1000, consent: true, optedOut: false, birthdayThisWeek: true }];
      case "consent_text": return P;
      case "customer_duplicates": return [{ a: { ...DUP, id: 1 }, b: DUP }];
      case "customer_profile":
        return {
          id: 1, name: P, phone: "+919876543210", dobDay: 1, dobMonth: 1, dobYear: null, anniversaryDay: null, anniversaryMonth: null,
          notes: P, consent: true, optedOut: false, totalSpendPaise: 1000,
          metrics: { visitCount: 3, lastVisit: "2026-12-01", daysSince: 10, medianGapDays: 7, expectedNext: "2026-12-08", overdueAfterDays: 14, regular: true, status: "active" },
          timeline: [{ date: "2026-12-01", source: "invoice", billNumber: P, totalPaise: 1000 }],
          offers: [{ code: P, kind: "winback", label: P, validFrom: "2026-12-01", validTo: "2026-12-31", state: "open" }],
          messages: [{ kind: "winback", status: "sent", dueOn: "2026-12-01", sentAt: 1 }],
          consentHistory: [{ consent: true, source: "counter", textVersion: P, by: P, at: 1 }],
        };
      case "memberships_for": return [];
      case "bills_for_day":
        return [{ id: 1, number: P, docType: "tax_invoice", createdAt: 1, time: "10:00", customerName: P, totalPaise: 1000, status: "final", userName: P }];
      case "stock_list": return [{ itemId: 1, name: P, variant: P, stock: 2, lowStockAt: 3, low: true }];
      case "appointments_for_day":
        return [{ id: 1, customerId: 1, customerName: P, customerPhone: "+919876543210", itemName: P, staffName: P, staffId: 1, startsAt: 1, time: "10:00", durationMin: 30, status: "booked" }];
      case "catalog_list": return [];
      case "staff_for_billing": return [[1, P]];
      default: throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { Customers } from "../src/screens/Customers";
import { Bills } from "../src/screens/Bills";
import { Stock } from "../src/screens/Stock";
import { Appointments } from "../src/screens/Appointments";

afterEach(cleanup);

function assertInert(container: HTMLElement) {
  expect(container.querySelector("img, script, svg, iframe, a[href^='javascript']")).toBeNull();
  expect((window as unknown as { __xss?: number }).__xss).toBeUndefined();
  expect(container.textContent).toContain("<img src=x");
}

describe("XSS on every screen with stored text", () => {
  it("customers list and profile", async () => {
    const { container } = render(<Customers role="owner" title="Customers" />);
    await waitFor(() => expect(container.textContent).toContain("<img src=x"));
    assertInert(container);
    fireEvent.click(screen.getAllByText(P)[0]!);
    await waitFor(() => expect(container.textContent).toContain("2026-12-31".split("-").reverse().join("/")));
    assertInert(container);
  });

  it("bills, stock and appointments", async () => {
    for (const ui of [<Bills role="owner" />, <Stock role="owner" />, <Appointments />]) {
      const { container, unmount } = render(ui);
      await waitFor(() => expect(container.textContent).toContain("<img src=x"));
      assertInert(container);
      unmount();
    }
  });
});
