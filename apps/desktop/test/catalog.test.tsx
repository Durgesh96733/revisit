import { render, screen, waitFor, cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "@revisit/core";
import { blankDraft, draftFromInput, draftToInput } from "../src/catalog/itemDraft";

const HOSTILE = "<img src=x onerror=alert(1)>";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    switch (cmd) {
      case "catalog_list":
        return [{ id: 1, type: "product", name: HOSTILE, category: "<b>cat</b>", pricePaise: 12050, isFree: false, gstRateBp: 500,
          hsnSac: null, durationMin: null, validityDays: null, sessions: null, variants: ["<svg onload=alert(1)>"], stock: null, active: true }];
      case "gst_meta":
        return { config: { version: "x", checked_on: "x", current_rates_bp: [0, 500, 1800], legacy_rates_bp: [1200] }, states: [] };
      case "business_details":
        return null;
      default:
        throw new Error(`unexpected ${cmd}`);
    }
  }),
}));

import { Catalog } from "../src/screens/Catalog";

const profile = {
  id: "cafe", terminology: { item: "Product", items: "Products", customer: "Customer", customers: "Customers", catalogHeadline: "x" },
  modules: [], defaultGstRateBp: 500, catalogTemplates: [{ type: "product" }],
} as unknown as Profile;

afterEach(cleanup);

describe("item drafts", () => {
  it("converts rupees to paise and drops fields that don't apply", () => {
    const d = { ...blankDraft("product", 500), name: "Tea", price: "40.5", durationMin: "30", validityDays: "9" };
    const { input, errors } = draftToInput(d);
    expect(errors).toEqual({});
    expect(input).toMatchObject({ pricePaise: 4050, durationMin: null, validityDays: null });
  });

  it("flags bad numbers instead of guessing", () => {
    const { input, errors } = draftToInput({ ...blankDraft("membership", 1800), name: "Plan", price: "12abc", validityDays: "1.5" });
    expect(input).toBeNull();
    expect(Object.keys(errors).sort()).toEqual(["price", "validityDays"]);
  });

  it("round-trips an item", () => {
    const item = { type: "service" as const, name: "Cut", category: "Hair", pricePaise: 25000, isFree: false, gstRateBp: 1800,
      hsnSac: null, durationMin: 30, validityDays: null, sessions: null, variants: [], stock: null, coversItemId: null, lowStockAt: null };
    expect(draftToInput(draftFromInput(item)).input).toEqual(item);
  });
});

describe("catalog XSS", () => {
  it("renders hostile item text as plain text", async () => {
    const { container } = render(<Catalog profile={profile} role="staff" intent={{ kind: "none" }} />);
    await waitFor(() => expect(screen.getByText(HOSTILE)).toBeTruthy());
    expect(container.querySelector("img, svg, b, script")).toBeNull();
    expect(screen.getByText("₹120.50")).toBeTruthy();
    // Staff see no edit controls.
    expect(screen.queryByText("Edit")).toBeNull();
  });
});
