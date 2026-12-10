import { paiseToInput, parseRupees, type CatalogTemplate } from "@revisit/core";
import type { ItemInput, ItemType } from "../api";
import { t } from "../i18n";

/** Editable form state for one item (strings as typed). */
export interface ItemDraft {
  key: string;
  selected: boolean;
  type: ItemType;
  name: string;
  category: string;
  price: string;
  isFree: boolean;
  gstRateBp: number;
  hsnSac: string;
  durationMin: string;
  validityDays: string;
  sessions: string;
  variants: string;
  stock: string;
  coversItemId: number | null;
  lowStockAt: string;
}

let seq = 0;
const newKey = () => `d${++seq}`;
const s = (n: number | null | undefined) => (n == null ? "" : String(n));

export function blankDraft(type: ItemType, gstRateBp: number): ItemDraft {
  return {
    key: newKey(), selected: true, type, name: "", category: "", price: "", isFree: false, gstRateBp,
    hsnSac: "", durationMin: "", validityDays: type === "membership" ? "30" : "", sessions: "", variants: "", stock: "", coversItemId: null, lowStockAt: "",
  };
}

export function draftFromInput(i: ItemInput, selected = true): ItemDraft {
  return {
    key: newKey(), selected, type: i.type, name: i.name, category: i.category, price: paiseToInput(i.pricePaise),
    isFree: i.isFree, gstRateBp: i.gstRateBp, hsnSac: i.hsnSac ?? "", durationMin: s(i.durationMin),
    validityDays: s(i.validityDays), sessions: s(i.sessions), variants: i.variants.join(", "), stock: s(i.stock),
    coversItemId: i.coversItemId ?? null, lowStockAt: s(i.lowStockAt),
  };
}

export function draftFromTemplate(tp: CatalogTemplate): ItemDraft {
  return draftFromInput({
    type: tp.type, name: tp.name, category: tp.category, pricePaise: tp.pricePaise, isFree: false,
    gstRateBp: tp.gstRateBp, hsnSac: null, durationMin: tp.durationMin ?? null, validityDays: tp.validityDays ?? null,
    sessions: tp.sessions ?? null, variants: tp.variants ?? [], stock: tp.stock ?? null,
  });
}

/** Convert a draft to an API item. Basic checks only; the backend validates fully. */
export function draftToInput(d: ItemDraft): { input: ItemInput | null; errors: Record<string, string> } {
  const errors: Record<string, string> = {};
  const int = (v: string, field: string): number | null => {
    const x = v.trim();
    if (!x) return null;
    if (!/^\d{1,7}$/.test(x)) {
      errors[field] = t("item.err.wholeNumber");
      return null;
    }
    return Number(x);
  };
  const price = d.isFree ? 0 : parseRupees(d.price);
  if (price === null) errors.price = t("item.err.price");
  const input: ItemInput = {
    type: d.type,
    name: d.name,
    category: d.category,
    pricePaise: price ?? 0,
    isFree: d.isFree,
    gstRateBp: d.gstRateBp,
    hsnSac: d.hsnSac.trim() || null,
    durationMin: d.type === "service" ? int(d.durationMin, "durationMin") : null,
    validityDays: d.type === "membership" ? int(d.validityDays, "validityDays") : null,
    sessions: d.type === "membership" ? int(d.sessions, "sessions") : null,
    variants: d.variants.split(",").map((v) => v.trim()).filter(Boolean),
    stock: d.type === "product" ? int(d.stock, "stock") : null,
    coversItemId: d.type === "membership" ? d.coversItemId : null,
    lowStockAt: d.type === "product" ? int(d.lowStockAt, "lowStockAt") : null,
  };
  return { input: Object.keys(errors).length ? null : input, errors };
}
