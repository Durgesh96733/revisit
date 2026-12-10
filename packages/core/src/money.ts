/**
 * Money helpers. Amounts are integer paise (₹1 = 100) and tax rates integer
 * basis points (5% = 500). No floating point is ever used for money.
 * Mirrors `parse_rupees` / `parse_percent_bp` in the Rust core, which is the
 * authority: the backend re-validates everything.
 */

const MAX_WHOLE_DIGITS = 9;

/** "120", "120.5", "₹1,20,000.00", "Rs. 99" → paise; null if not a plain amount. */
export function parseRupees(input: string): number | null {
  let s = input.trim().replace(/^₹/, "").trim().replace(/,/g, "");
  s = s.replace(/^Rs\.?/, "").trim();
  const m = /^(\d{1,9})(?:\.(\d{0,2}))?$/.exec(s);
  if (!m || m[1]!.length > MAX_WHOLE_DIGITS) return null;
  const whole = Number(m[1]);
  const frac = m[2] ? Number((m[2] + "00").slice(0, 2)) : 0;
  return whole * 100 + frac;
}

/** 12050 → "120.50"; 12000 → "120". For input fields. */
export function paiseToInput(paise: number): string {
  const r = Math.trunc(paise / 100);
  const p = paise % 100;
  return p === 0 ? String(r) : `${r}.${String(p).padStart(2, "0")}`;
}

/** 1234567 → "₹12,345.67" with Indian digit grouping. */
export function formatPaise(paise: number): string {
  const neg = paise < 0;
  const abs = Math.abs(paise);
  const r = String(Math.trunc(abs / 100));
  const p = String(abs % 100).padStart(2, "0");
  const last3 = r.slice(-3);
  const rest = r.slice(0, -3).replace(/\B(?=(\d{2})+(?!\d))/g, ",");
  const grouped = rest ? `${rest},${last3}` : last3;
  return `${neg ? "-" : ""}₹${grouped}${p === "00" ? "" : "." + p}`;
}

/** 500 → "5%", 25 → "0.25%". */
export function formatRateBp(bp: number): string {
  const w = Math.trunc(bp / 100);
  const f = bp % 100;
  return f === 0 ? `${w}%` : `${w}.${String(f).padStart(2, "0").replace(/0$/, "")}%`;
}
