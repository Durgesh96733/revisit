import { describe, expect, it } from "vitest";
import { formatPaise, formatRateBp, paiseToInput, parseRupees } from "../src";

describe("money", () => {
  it("parses rupees to integer paise (same cases as the Rust core)", () => {
    const ok: [string, number][] = [
      ["120", 12000], ["120.5", 12050], ["120.05", 12005], ["₹1,20,000", 12000000],
      ["Rs. 99.99", 9999], ["0", 0], [" 7 ", 700],
    ];
    for (const [s, p] of ok) expect(parseRupees(s), s).toBe(p);
    for (const s of ["", "-5", "1.234", "1e3", "abc", "12.3.4", "0x10", "9999999999", "١٢٣"]) {
      expect(parseRupees(s), s).toBeNull();
    }
  });

  it("never produces fractional paise", () => {
    for (let i = 0; i < 2000; i++) {
      const r = Math.floor(Math.random() * 1e6);
      const p = Math.floor(Math.random() * 100);
      const v = parseRupees(`${r}.${String(p).padStart(2, "0")}`)!;
      expect(Number.isInteger(v)).toBe(true);
      expect(v).toBe(r * 100 + p);
      expect(parseRupees(paiseToInput(v))).toBe(v);
    }
  });

  it("formats with Indian grouping", () => {
    expect(formatPaise(12345678)).toBe("₹1,23,456.78");
    expect(formatPaise(100000)).toBe("₹1,000");
    expect(formatPaise(5)).toBe("₹0.05");
    expect(formatRateBp(500)).toBe("5%");
    expect(formatRateBp(25)).toBe("0.25%");
    expect(formatRateBp(1800)).toBe("18%");
  });
});
