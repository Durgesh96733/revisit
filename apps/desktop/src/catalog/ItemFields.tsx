import type { Profile } from "@revisit/core";
import { formatRateBp } from "@revisit/core";
import { useEffect, useState } from "react";
import { api, type GstMeta, type HsnSuggestion, type ItemType } from "../api";
import { t } from "../i18n";
import type { ItemDraft } from "./itemDraft";

export interface ItemFieldsProps {
  draft: ItemDraft;
  onChange: (d: ItemDraft) => void;
  errors: Record<string, string>;
  profile: Profile;
  gst: GstMeta;
  gstRegistered: boolean;
  canMarkFree: boolean;
  /** Compact: only name / price / category / GST (wizard rows). */
  compact?: boolean;
  /** Services a package can cover (salon). */
  services?: { id: number; name: string }[];
}

export function rateOptions(gst: GstMeta, current: number) {
  const opts = [...gst.config.current_rates_bp];
  if (gst.config.legacy_rates_bp.includes(current) && !opts.includes(current)) opts.push(current);
  return opts;
}

export function Err({ msg }: { msg?: string | undefined }) {
  return msg ? <span className="mt-1 block text-sm text-red-700 dark:text-red-300">{msg}</span> : null;
}

/** Editable fields for one item. Shows only what fits this business. */
export function ItemFields({ draft: d, onChange, errors, profile, gst, gstRegistered, canMarkFree, compact, services }: ItemFieldsProps) {
  const set = <K extends keyof ItemDraft>(k: K, v: ItemDraft[K]) => onChange({ ...d, [k]: v });
  const has = (m: string) => profile.modules.includes(m);
  const packages = has("servicePackages");
  const types: ItemType[] = ["product", "service", ...(has("memberships") || packages ? (["membership"] as const) : [])];
  const legacy = gst.config.legacy_rates_bp.includes(d.gstRateBp);

  const main = (
    <>
      <label className="block">
        <span className="text-sm">{t("item.name")}</span>
        <input className="input mt-1" value={d.name} maxLength={80} onChange={(e) => set("name", e.target.value)} />
        <Err msg={errors.name} />
      </label>
      <label className="block">
        <span className="text-sm">{t("item.price")}</span>
        <input
          className="input mt-1"
          inputMode="decimal"
          value={d.isFree ? "0" : d.price}
          disabled={d.isFree}
          maxLength={14}
          onChange={(e) => set("price", e.target.value)}
          placeholder="0.00"
        />
        <Err msg={errors.price} />
      </label>
      <label className="block">
        <span className="text-sm">{t("item.category")}</span>
        <input className="input mt-1" value={d.category} maxLength={40} onChange={(e) => set("category", e.target.value)} />
        <Err msg={errors.category} />
      </label>
      <label className="block">
        <span className="text-sm">{t("item.gst")}</span>
        <select className="input mt-1" value={d.gstRateBp} onChange={(e) => set("gstRateBp", Number(e.target.value))}>
          {rateOptions(gst, d.gstRateBp).map((r) => (
            <option key={r} value={r}>{formatRateBp(r)}</option>
          ))}
        </select>
        {legacy && <span className="mt-1 block text-sm text-amber-700">{t("item.gstLegacy")}</span>}
        <Err msg={errors.gstRate} />
      </label>
    </>
  );

  if (compact) return main;

  return (
    <>
      <label className="block">
        <span className="text-sm">{t("item.type")}</span>
        <select className="input mt-1" value={d.type} onChange={(e) => set("type", e.target.value as ItemType)}>
          {types.map((ty) => (
            <option key={ty} value={ty}>{ty === "membership" && packages ? t("item.type.package") : t(`item.type.${ty}`)}</option>
          ))}
        </select>
      </label>
      {main}
      {gstRegistered && (
        <label className="block">
          <span className="text-sm">{t("item.hsnSac")}</span>
          <input className="input mt-1" inputMode="numeric" list="hsn-suggestions" value={d.hsnSac} maxLength={8} onChange={(e) => set("hsnSac", e.target.value.replace(/\D/g, ""))} />
          <HsnList value={d.hsnSac} />
          <Err msg={errors.hsnSac} />
        </label>
      )}
      {d.type === "service" && (
        <label className="block">
          <span className="text-sm">{t("item.duration")}</span>
          <input className="input mt-1" inputMode="numeric" value={d.durationMin} maxLength={4} onChange={(e) => set("durationMin", e.target.value)} />
          <Err msg={errors.durationMin} />
        </label>
      )}
      {d.type === "membership" && (
        <>
          <label className="block">
            <span className="text-sm">{t("item.validity")}</span>
            <input className="input mt-1" inputMode="numeric" value={d.validityDays} maxLength={4} onChange={(e) => set("validityDays", e.target.value)} />
            <Err msg={errors.validityDays} />
          </label>
          <label className="block">
            <span className="text-sm">{t("item.sessions")}</span>
            <input className="input mt-1" inputMode="numeric" value={d.sessions} maxLength={4} onChange={(e) => set("sessions", e.target.value)} />
            <Err msg={errors.sessions} />
          </label>
          {packages && services && (
            <label className="block">
              <span className="text-sm">{t("item.covers")}</span>
              <select className="input mt-1" value={d.coversItemId ?? ""} onChange={(e) => set("coversItemId", e.target.value ? Number(e.target.value) : null)}>
                <option value="">{t("item.coversNone")}</option>
                {services.map((sv) => <option key={sv.id} value={sv.id}>{sv.name}</option>)}
              </select>
            </label>
          )}
        </>
      )}
      {d.type === "product" && has("variants") && (
        <label className="block">
          <span className="text-sm">{t("item.variants")}</span>
          <input className="input mt-1" value={d.variants} maxLength={400} placeholder="S, M, L, XL" onChange={(e) => set("variants", e.target.value)} />
          <Err msg={errors.variants} />
        </label>
      )}
      {d.type === "product" && has("stock") && (
        <label className="block">
          <span className="text-sm">{t("item.stock")}</span>
          <input className="input mt-1" inputMode="numeric" value={d.stock} maxLength={7} onChange={(e) => set("stock", e.target.value)} />
          <Err msg={errors.stock} />
        </label>
      )}
      {d.type === "product" && has("stock") && (
        <label className="block">
          <span className="text-sm">{t("item.lowStockAt")}</span>
          <input className="input mt-1" inputMode="numeric" value={d.lowStockAt} maxLength={6} onChange={(e) => set("lowStockAt", e.target.value)} />
          <Err msg={errors.lowStockAt} />
        </label>
      )}
      {canMarkFree && (
        <label className="flex items-center gap-2 self-end pb-3">
          <input type="checkbox" checked={d.isFree} onChange={(e) => onChange({ ...d, isFree: e.target.checked, price: e.target.checked ? "0" : d.price })} />
          {t("item.free")}
          <Err msg={errors.isFree} />
        </label>
      )}
    </>
  );
}

let hsnCache: Promise<HsnSuggestion[]> | null = null;

/** Common HSN/SAC codes for this business type, offered as suggestions. */
function HsnList({ value }: { value: string }) {
  const [list, setList] = useState<HsnSuggestion[]>([]);
  useEffect(() => {
    hsnCache ??= api.hsnSuggestions().catch(() => []);
    void hsnCache.then(setList);
  }, []);
  const match = list.find((h) => h.code === value.trim());
  return (
    <>
      <datalist id="hsn-suggestions">
        {list.map((h) => <option key={h.code} value={h.code}>{h.desc}</option>)}
      </datalist>
      {match && <span className="text-xs text-slate-500">{match.desc}</span>}
    </>
  );
}
