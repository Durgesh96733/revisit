/**
 * Business profile: per-business labels, defaults and catalog templates.
 * One JSON file per business in /profiles, selected at build time.
 * Money is always integer paise; tax rates are basis points (500 = 5%).
 */

export const BUSINESS_TYPES = ["cafe", "salon", "gym", "boutique", "clinic"] as const;
export type BusinessType = (typeof BUSINESS_TYPES)[number];

export type ItemType = "product" | "service" | "membership";

export interface CatalogTemplate {
  name: string;
  type: ItemType;
  pricePaise: number;
  category: string;
  gstRateBp: number;
  durationMin?: number;
  validityDays?: number;
  sessions?: number;
  variants?: string[];
  stock?: number;
  gstExempt?: boolean;
}

export interface Terminology {
  customer: string;
  customers: string;
  item: string;
  items: string;
  catalogHeadline: string;
}

export interface RetentionDefaults {
  regularWindowDays: number;
  regularMinVisits: number;
  overdueDays: number | null;
  minGapFloorDays: number;
  useFollowUpDate: boolean;
}

export interface Reward {
  kind: "percent" | "flat" | "freeItem";
  valueBp?: number;
  valuePaise?: number;
  maxPaise: number;
}

export interface Profile {
  schemaVersion: 1;
  id: BusinessType;
  displayName: string;
  productName: string;
  accentColor: string;
  terminology: Terminology;
  modules: string[];
  retention: RetentionDefaults;
  winbackOffer: {
    text: string;
    kind: Reward["kind"];
    valueBp: number;
    maxPaise: number;
    validityDays: number;
  } | null;
  loyalty: {
    enabled: boolean;
    milestones: { visit: number; reward: Reward }[];
    everyN: number | null;
  };
  defaultGstRateBp: number;
  catalogTemplates: CatalogTemplate[];
  messagingRestrictions?: { noHealthDetails: boolean };
}

/** GST rates allowed in India (basis points). */
export const GST_RATES_BP = [0, 25, 300, 500, 1200, 1800, 4000] as const;

const isInt = (n: unknown, min = 0, max = Number.MAX_SAFE_INTEGER): n is number =>
  typeof n === "number" && Number.isSafeInteger(n) && n >= min && n <= max;
const isText = (s: unknown, max = 80): s is string =>
  typeof s === "string" && s.trim().length > 0 && s.length <= max && !/[\u0000-\u001f<>]/.test(s);

/** Validate a profile object. Returns a list of problems (empty = valid). */
export function validateProfile(p: unknown): string[] {
  const errs: string[] = [];
  const o = p as Partial<Profile> | null;
  if (!o || typeof o !== "object") return ["profile is not an object"];
  if (o.schemaVersion !== 1) errs.push("schemaVersion must be 1");
  if (!BUSINESS_TYPES.includes(o.id as BusinessType)) errs.push("id must be a business type");
  if (!isText(o.displayName)) errs.push("displayName");
  if (!isText(o.productName)) errs.push("productName");
  if (typeof o.accentColor !== "string" || !/^#[0-9A-Fa-f]{6}$/.test(o.accentColor)) errs.push("accentColor");
  const t = o.terminology;
  for (const k of ["customer", "customers", "item", "items", "catalogHeadline"] as const) {
    if (!t || !isText(t[k])) errs.push(`terminology.${k}`);
  }
  if (!Array.isArray(o.modules) || !o.modules.every((m) => isText(m, 40))) errs.push("modules");
  const r = o.retention;
  if (!r || !isInt(r.regularWindowDays, 1, 3650) || !isInt(r.regularMinVisits, 1, 100) || !isInt(r.minGapFloorDays, 0, 365)) {
    errs.push("retention");
  } else if (r.useFollowUpDate ? r.overdueDays !== null : !isInt(r.overdueDays, 1, 3650)) {
    errs.push("retention.overdueDays (null only when useFollowUpDate)");
  }
  if (!isInt(o.defaultGstRateBp) || !GST_RATES_BP.includes(o.defaultGstRateBp as never)) errs.push("defaultGstRateBp");
  if (!Array.isArray(o.catalogTemplates) || o.catalogTemplates.length === 0) {
    errs.push("catalogTemplates must be a non-empty list");
  } else {
    const names = new Set<string>();
    o.catalogTemplates.forEach((c, i) => {
      const at = `catalogTemplates[${i}]`;
      if (!isText(c.name)) errs.push(`${at}.name`);
      if (names.has(c.name?.toLowerCase())) errs.push(`${at}.name duplicate`);
      names.add(c.name?.toLowerCase());
      if (!["product", "service", "membership"].includes(c.type)) errs.push(`${at}.type`);
      if (!isInt(c.pricePaise, 0, 100_000_000)) errs.push(`${at}.pricePaise must be integer paise`);
      if (!isText(c.category, 40)) errs.push(`${at}.category`);
      if (!GST_RATES_BP.includes(c.gstRateBp as never)) errs.push(`${at}.gstRateBp`);
      if (c.type === "membership" && !isInt(c.validityDays, 1, 3660)) errs.push(`${at}.validityDays required for memberships`);
    });
  }
  const l = o.loyalty;
  if (!l || typeof l.enabled !== "boolean" || !Array.isArray(l.milestones)) errs.push("loyalty");
  else
    l.milestones.forEach((m, i) => {
      if (!isInt(m.visit, 2, 10_000) || !isInt(m.reward?.maxPaise, 0)) errs.push(`loyalty.milestones[${i}]`);
    });
  if (o.id === "clinic") {
    if (o.messagingRestrictions?.noHealthDetails !== true) errs.push("clinic must set messagingRestrictions.noHealthDetails");
    if (o.winbackOffer !== null) errs.push("clinic must not have a win-back offer (uses follow-up dates)");
  }
  return errs;
}
