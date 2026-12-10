import { useEffect, useState } from "react";
import { formatPaise, paiseToInput, parseRupees } from "@revisit/core";
import { api, errorMessage, type AuditReport, type BillingSettings, type CloudConfig, type CloudSetup, type LoyaltySettings, type MessagingSettings, type OfferTemplate, type PaymentMode, type RetentionSettings, type Role, type UserSummary } from "../api";
import { t } from "../i18n";
import { useReauth } from "../components/Reauth";
import { TaxSection } from "./TaxSection";
import { BackupSection } from "./BackupSection";
import { CompareFlow } from "../components/Restore";
import type { TaxOverview } from "../api";

export function Settings({ idleSecs, onChanged }: { idleSecs: number; onChanged: () => void }) {
  const { guard, dialog } = useReauth();
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>("staff");
  const [pin, setPin] = useState("");
  const [idleMin, setIdleMin] = useState(Math.round(idleSecs / 60));
  const [note, setNote] = useState<string | null>(null);
  const [audit, setAudit] = useState<AuditReport | null>(null);
  const [bills, setBills] = useState<{ ok: boolean; checked: number; brokenAt: string | null } | null>(null);
  const [comparing, setComparing] = useState(false);

  const run = (fn: () => Promise<void>) => {
    setError(null);
    setNote(null);
    guard(fn).catch((e) => setError(errorMessage(e)));
  };
  const [billing, setBilling] = useState<BillingSettings | null>(null);
  const [loyalty, setLoyalty] = useState<LoyaltySettings | null>(null);
  const [retention, setRetention] = useState<RetentionSettings | null>(null);
  const [messaging, setMessaging] = useState<MessagingSettings | null>(null);
  const [cloud, setCloud] = useState<CloudConfig | null>(null);
  const [tax, setTax] = useState<TaxOverview | null>(null);
  const load = () =>
    run(async () => {
      setUsers(await api.listUsers());
      setBilling(await api.billingSettingsGet());
      setLoyalty(await api.loyaltySettingsGet());
      setRetention(await api.retentionSettingsGet());
      const m = await api.messagingSettingsGet();
      setMessaging(m.settings);
      setCloud(m.cloud);
      setTax(await api.taxOverview());
    });
  useEffect(load, []); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="space-y-6">
      {dialog}
      {error && <p className="err" role="alert">{error}</p>}
      {note && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{note}</p>}

      <section className="card space-y-4">
        <h2 className="text-xl font-semibold">{t("users.title")}</h2>
        <table className="w-full text-left">
          <tbody>
            {users.map((u) => (
              <tr key={u.id} className="border-t border-slate-200 dark:border-slate-700">
                <td className="py-2">{u.name} {!u.active && <span className="text-sm text-slate-500">({t("users.inactive")})</span>}</td>
                <td>{t(`role.${u.role}`)}</td>
                <td className="text-right">
                  {u.role !== "owner" && (
                    <button className="btn-ghost" onClick={() => run(async () => { await api.setUserActive(u.id, !u.active); setUsers(await api.listUsers()); })}>
                      {u.active ? t("users.deactivate") : t("users.activate")}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <form
          className="grid grid-cols-1 gap-3 sm:grid-cols-4"
          onSubmit={(e) => {
            e.preventDefault();
            run(async () => {
              await api.createUser(name, role, pin);
              setName("");
              setPin("");
              setUsers(await api.listUsers());
            });
          }}
        >
          <input className="input" placeholder={t("users.name")} value={name} maxLength={60} onChange={(e) => setName(e.target.value)} required />
          <select className="input" value={role} onChange={(e) => setRole(e.target.value as Role)} aria-label={t("users.role")}>
            <option value="staff">{t("role.staff")}</option>
            <option value="manager">{t("role.manager")}</option>
          </select>
          <input className="input" type="password" placeholder={role === "staff" ? t("users.pinStaff") : t("users.pinManager")} value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} required autoComplete="new-password" />
          <button className="btn-primary">{t("users.add")}</button>
        </form>
      </section>

      <BackupSection run={run} note={(m) => setNote(m)} onRestored={() => { setNote(t("restore.done")); onChanged(); }} />
      {billing && (
        <BillingSection
          value={billing}
          onSave={(b) => run(async () => { setBilling(await api.billingSettingsUpdate(b)); setNote(t("settings.billingSaved")); })}
        />
      )}
      {loyalty && (
        <LoyaltySection
          value={loyalty}
          onSave={(l) => run(async () => { setLoyalty(await api.loyaltySettingsUpdate(l)); setNote(t("settings.loyaltySaved")); })}
        />
      )}
      {tax && <TaxSection overview={tax} run={run} onChanged={(o) => { setTax(o); setNote(t("tax.saved")); onChanged(); }} />}
      {retention && (
        <RetentionSection
          value={retention}
          onSave={(r) => run(async () => { setRetention(await api.retentionSettingsUpdate(r)); setNote(t("settings.retentionSaved")); })}
        />
      )}
      {messaging && (
        <WhatsAppSection
          value={messaging}
          cloud={cloud}
          onSave={(m) => run(async () => { setMessaging(await api.messagingSettingsUpdate(m)); setNote(t("settings.waSaved")); })}
          onConnect={(c) => run(async () => { setCloud(await api.cloudConnect(c)); setNote(t("settings.cloudConnected")); })}
          onDisconnect={() => run(async () => { await api.cloudDisconnect(); setCloud(null); const m = await api.messagingSettingsGet(); setMessaging(m.settings); })}
        />
      )}

      <section className="card space-y-4">
        <h2 className="text-xl font-semibold">{t("security.title")}</h2>
        <form
          className="flex items-end gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            run(async () => { await api.setIdleTimeout(idleMin * 60); setNote(t("security.saved")); onChanged(); });
          }}
        >
          <label className="block">
            {t("security.idle")}
            <input className="input mt-1 w-32" type="number" min={1} max={60} value={idleMin} onChange={(e) => setIdleMin(Number(e.target.value))} />
          </label>
          <button className="btn-primary">{t("security.save")}</button>
        </form>
        <div className="flex flex-wrap gap-2">
          <button className="btn-ghost" onClick={() => run(async () => setAudit(await api.verifyAuditLog()))}>{t("security.verify")}</button>
          <button className="btn-ghost" onClick={() => run(async () => setBills(await api.verifyInvoices()))}>{t("security.verifyBills")}</button>
          {!comparing && <button className="btn-ghost" onClick={() => setComparing(true)}>{t("compare.title")}</button>}
        </div>
        {comparing && <CompareFlow onClose={() => setComparing(false)} />}
        {bills && (
          <p className={bills.ok ? "text-emerald-700" : "err"}>
            {bills.ok ? t("security.billsOk", { count: bills.checked }) : t("security.billsBad", { number: bills.brokenAt ?? "?" })}
          </p>
        )}
        {audit && (
          <p className={audit.ok ? "text-emerald-700" : "err"}>
            {audit.ok
              ? t("security.verifyOk", { count: audit.entries_checked })
              : t("security.verifyBad", { at: audit.broken_at ?? "?", reason: audit.reason ?? "" })}
          </p>
        )}
      </section>
    </div>
  );
}

const pct = (bp: number) => String(bp / 100);
const bpOf = (v: string) => {
  const m = /^(\d{1,3})(?:\.(\d{1,2}))?$/.exec(v.trim());
  return m ? Number(m[1]) * 100 + Number(((m[2] ?? "") + "00").slice(0, 2)) : null;
};

function BillingSection({ value, onSave }: { value: BillingSettings; onSave: (b: BillingSettings) => void }) {
  const [b, setB] = useState(value);
  const [staffCap, setStaffCap] = useState(pct(value.staffDiscountCapBp ?? 1000));
  const [mgrCap, setMgrCap] = useState(pct(value.managerDiscountCapBp ?? 5000));
  const [err, setErr] = useState<string | null>(null);
  const toggleMode = (m: PaymentMode) =>
    setB((x) => ({ ...x, paymentModes: x.paymentModes.includes(m) ? x.paymentModes.filter((y) => y !== m) : [...x.paymentModes, m] }));
  return (
    <form
      className="card space-y-3"
      onSubmit={(e) => {
        e.preventDefault();
        const s = bpOf(staffCap);
        const m = bpOf(mgrCap);
        if (s === null || m === null || s > 10000 || m > 10000) return setErr(t("settings.capInvalid"));
        setErr(null);
        onSave({ ...b, staffDiscountCapBp: s, managerDiscountCapBp: m });
      }}
    >
      <h2 className="text-xl font-semibold">{t("settings.billingTitle")}</h2>
      <fieldset className="flex flex-wrap gap-3">
        <legend className="mb-1">{t("settings.payModes")}</legend>
        {(["cash", "upi", "card", "other"] as const).map((m) => (
          <label key={m} className="flex items-center gap-2"><input type="checkbox" checked={b.paymentModes.includes(m)} onChange={() => toggleMode(m)} />{t(`pay.${m}`)}</label>
        ))}
      </fieldset>
      <label className="block">{t("settings.upiId")}<input className="input" value={b.upiId ?? ""} maxLength={60} onChange={(e) => setB({ ...b, upiId: e.target.value || null })} placeholder="yourshop@okaxis" /></label>
      <label className="flex items-center gap-2"><input type="checkbox" checked={b.pricesIncludeTax ?? true} onChange={(e) => setB({ ...b, pricesIncludeTax: e.target.checked })} />{t("settings.inclTax")}</label>
      <label className="flex items-center gap-2"><input type="checkbox" checked={b.roundToRupee} onChange={(e) => setB({ ...b, roundToRupee: e.target.checked })} />{t("settings.round")}</label>
      <label className="flex items-center gap-2"><input type="checkbox" checked={b.allowOfferStacking ?? false} onChange={(e) => setB({ ...b, allowOfferStacking: e.target.checked })} />{t("settings.allowStacking")}</label>
      <label className="flex items-center gap-2"><input type="checkbox" checked={b.allowWalkin ?? true} onChange={(e) => setB({ ...b, allowWalkin: e.target.checked })} />{t("settings.walkin")}</label>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="block">{t("settings.staffCap")}<input className="input" inputMode="decimal" value={staffCap} onChange={(e) => setStaffCap(e.target.value)} /></label>
        <label className="block">{t("settings.mgrCap")}<input className="input" inputMode="decimal" value={mgrCap} onChange={(e) => setMgrCap(e.target.value)} /></label>
      </div>
      <label className="block">{t("settings.paper")}
        <select className="input" value={b.paperWidthMm} onChange={(e) => setB({ ...b, paperWidthMm: Number(e.target.value) })}>
          <option value={80}>80 mm</option><option value={58}>58 mm</option>
        </select>
      </label>
      <label className="block">{t("settings.footer")}<input className="input" maxLength={120} value={b.footer} onChange={(e) => setB({ ...b, footer: e.target.value })} /></label>
      {err && <p className="err">{err}</p>}
      <button className="btn-primary">{t("security.save")}</button>
    </form>
  );
}

function LoyaltySection({ value, onSave }: { value: LoyaltySettings; onSave: (l: LoyaltySettings) => void }) {
  const [l, setL] = useState(value);
  const [minVisit, setMinVisit] = useState(paiseToInput(value.minVisitPaise));
  const [err, setErr] = useState<string | null>(null);
  const setM = (i: number, patch: { visit?: number; pct?: string; max?: string }) =>
    setL((x) => ({
      ...x,
      milestones: x.milestones.map((m, j) => {
        if (j !== i) return m;
        const r = { ...m.reward };
        if (patch.pct !== undefined) r.valueBp = bpOf(patch.pct) ?? 0;
        if (patch.max !== undefined) r.maxPaise = parseRupees(patch.max) ?? 0;
        return { visit: patch.visit ?? m.visit, reward: r };
      }),
    }));
  return (
    <form
      className="card space-y-3"
      onSubmit={(e) => {
        e.preventDefault();
        const mv = parseRupees(minVisit);
        if (mv === null) return setErr(t("settings.amountInvalid"));
        setErr(null);
        onSave({ ...l, minVisitPaise: mv });
      }}
    >
      <h2 className="text-xl font-semibold">{t("settings.loyaltyTitle")}</h2>
      <label className="flex items-center gap-2"><input type="checkbox" checked={l.suggestionsEnabled} onChange={(e) => setL({ ...l, suggestionsEnabled: e.target.checked })} />{t("settings.loyaltyOn")}</label>
      <table className="w-full text-left">
        <thead className="text-sm text-slate-500"><tr><th>{t("settings.onVisit")}</th><th>{t("settings.percentOff")}</th><th>{t("settings.maxOff")}</th><th /></tr></thead>
        <tbody>
          {l.milestones.map((m, i) => (
            <tr key={i}>
              <td><input className="input w-24" type="number" min={2} max={10000} value={m.visit} onChange={(e) => setM(i, { visit: Number(e.target.value) })} aria-label={t("settings.onVisit")} /></td>
              <td>{m.reward.kind === "percent"
                ? <input className="input w-24" inputMode="decimal" defaultValue={pct(m.reward.valueBp ?? 0)} onChange={(e) => setM(i, { pct: e.target.value })} aria-label={t("settings.percentOff")} />
                : formatPaise(m.reward.valuePaise ?? m.reward.maxPaise)}</td>
              <td><input className="input w-28" inputMode="decimal" defaultValue={paiseToInput(m.reward.maxPaise)} onChange={(e) => setM(i, { max: e.target.value })} aria-label={t("settings.maxOff")} /></td>
              <td><button type="button" className="text-red-700 underline" onClick={() => setL({ ...l, milestones: l.milestones.filter((_, j) => j !== i) })}>{t("bill.remove")}</button></td>
            </tr>
          ))}
        </tbody>
      </table>
      <button type="button" className="btn-ghost" onClick={() => setL({ ...l, milestones: [...l.milestones, { visit: (l.milestones.at(-1)?.visit ?? 0) + 5, reward: { kind: "percent", valueBp: 500, maxPaise: 10000 } }] })}>{t("settings.addMilestone")}</button>
      <label className="block">{t("settings.minVisit")}<input className="input w-40" inputMode="decimal" value={minVisit} onChange={(e) => setMinVisit(e.target.value)} /></label>
      <label className="flex items-center gap-2"><input type="checkbox" checked={l.showSpendToStaff} onChange={(e) => setL({ ...l, showSpendToStaff: e.target.checked })} />{t("settings.showSpend")}</label>
      {err && <p className="err">{err}</p>}
      <button className="btn-primary">{t("security.save")}</button>
    </form>
  );
}

const toTime = (min: number) => `${String(Math.floor(min / 60)).padStart(2, "0")}:${String(min % 60).padStart(2, "0")}`;
const fromTime = (v: string) => {
  const m = /^(\d{2}):(\d{2})$/.exec(v);
  return m ? Number(m[1]) * 60 + Number(m[2]) : 0;
};

function OfferEditor({ value, onChange, allowNone }: { value: OfferTemplate | null; onChange: (o: OfferTemplate | null) => void; allowNone: boolean }) {
  if (!value) {
    return allowNone ? (
      <button type="button" className="text-accent underline" onClick={() => onChange({ label: "10% off your next visit", reward: { kind: "percent", valueBp: 1000, maxPaise: 10000 }, validityDays: 14 })}>
        {t("settings.addOffer")}
      </button>
    ) : null;
  }
  const r = value.reward;
  return (
    <div className="grid gap-2 rounded-lg border border-slate-200 p-2 sm:grid-cols-2 dark:border-slate-700">
      <label className="block text-sm sm:col-span-2">{t("settings.offerText")}<input className="input" maxLength={80} value={value.label} onChange={(e) => onChange({ ...value, label: e.target.value })} /></label>
      <label className="block text-sm">{t("settings.offerKind")}
        <select className="input" value={r.kind} onChange={(e) => onChange({ ...value, reward: { ...r, kind: e.target.value as "percent" | "flat" | "freeItem" } })}>
          <option value="percent">{t("settings.kindPercent")}</option>
          <option value="flat">{t("settings.kindFlat")}</option>
          <option value="freeItem">{t("settings.kindFree")}</option>
        </select>
      </label>
      {r.kind === "percent" && <label className="block text-sm">{t("settings.percentOff")}<input className="input" inputMode="decimal" defaultValue={String((r.valueBp ?? 0) / 100)} onChange={(e) => onChange({ ...value, reward: { ...r, valueBp: Math.round(Number(e.target.value) * 100) || 0 } })} /></label>}
      {r.kind === "flat" && <label className="block text-sm">{t("settings.flatOff")}<input className="input" inputMode="decimal" defaultValue={paiseToInput(r.valuePaise ?? 0)} onChange={(e) => onChange({ ...value, reward: { ...r, valuePaise: parseRupees(e.target.value) ?? 0 } })} /></label>}
      <label className="block text-sm">{t("settings.maxOff")}<input className="input" inputMode="decimal" defaultValue={paiseToInput(r.maxPaise)} onChange={(e) => onChange({ ...value, reward: { ...r, maxPaise: parseRupees(e.target.value) ?? 0 } })} /></label>
      <label className="block text-sm">{t("settings.validDays")}<input className="input" type="number" min={1} max={90} value={value.validityDays} onChange={(e) => onChange({ ...value, validityDays: Number(e.target.value) })} /></label>
      {allowNone && <button type="button" className="text-sm text-red-700 underline sm:col-span-2" onClick={() => onChange(null)}>{t("settings.removeOffer")}</button>}
    </div>
  );
}

function RetentionSection({ value, onSave }: { value: RetentionSettings; onSave: (r: RetentionSettings) => void }) {
  const [r, setR] = useState(value);
  const n = (k: keyof RetentionSettings, label: string, min: number, max: number) => (
    <label className="block text-sm">{label}
      <input className="input" type="number" min={min} max={max} value={(r[k] as number | null) ?? ""} onChange={(e) => setR({ ...r, [k]: e.target.value === "" ? null : Number(e.target.value) })} />
    </label>
  );
  return (
    <form className="card space-y-3" onSubmit={(e) => { e.preventDefault(); onSave(r); }}>
      <h2 className="text-xl font-semibold">{t("settings.retentionTitle")}</h2>
      <p className="text-sm text-slate-500">{t("settings.retentionIntro")}</p>
      <div className="grid gap-3 sm:grid-cols-2">
        {n("regularMinVisits", t("settings.regularVisits"), 2, 50)}
        {n("regularWindowDays", t("settings.regularWindow"), 7, 730)}
        {r.overdueDays !== null && n("overdueDays", t("settings.overdueDays"), 3, 365)}
        {n("minGapFloorDays", t("settings.minGap"), 1, 90)}
        {n("dailyCap", t("settings.dailyCap"), 1, 250)}
        {n("nudgeGapDays", t("settings.nudgeGap"), 7, 180)}
      </div>
      {r.overdueDays !== null && (
        <>
          <label className="flex items-center gap-2"><input type="checkbox" checked={r.winbackEnabled} onChange={(e) => setR({ ...r, winbackEnabled: e.target.checked })} />{t("settings.winbackOn")}</label>
          <label className="block text-sm">{t("settings.winbackMsg")}<textarea className="input" rows={3} maxLength={600} value={r.winbackTemplate} onChange={(e) => setR({ ...r, winbackTemplate: e.target.value })} /></label>
          <OfferEditor value={r.winbackOffer} onChange={(o) => setR({ ...r, winbackOffer: o })} allowNone />
        </>
      )}
      {(["birthday", "anniversary"] as const).map((k) => (
        <div key={k} className="space-y-2">
          <label className="flex items-center gap-2"><input type="checkbox" checked={r[k].enabled} onChange={(e) => setR({ ...r, [k]: { ...r[k], enabled: e.target.checked } })} />{t(`settings.${k}On`)}</label>
          {r[k].enabled && (
            <>
              <textarea className="input" rows={2} maxLength={600} aria-label={t(`settings.${k}On`)} value={r[k].template} onChange={(e) => setR({ ...r, [k]: { ...r[k], template: e.target.value } })} />
              <OfferEditor value={r[k].offer} onChange={(o) => setR({ ...r, [k]: { ...r[k], offer: o } })} allowNone={r.overdueDays !== null} />
            </>
          )}
        </div>
      ))}
      <p className="text-xs text-slate-500">{t("settings.placeholders")}</p>
      <label className="flex items-center gap-2"><input type="checkbox" checked={r.reportToOwner} onChange={(e) => setR({ ...r, reportToOwner: e.target.checked })} />{t("settings.reportToOwner")}</label>
      <button className="btn-primary">{t("security.save")}</button>
    </form>
  );
}

function WhatsAppSection({ value, cloud, onSave, onConnect, onDisconnect }: {
  value: MessagingSettings; cloud: CloudConfig | null;
  onSave: (m: MessagingSettings) => void; onConnect: (c: CloudSetup) => void; onDisconnect: () => void;
}) {
  const [m, setM] = useState(value);
  const [c, setC] = useState<CloudSetup>({
    phoneNumberId: cloud?.phoneNumberId ?? "", wabaId: cloud?.wabaId ?? "", language: cloud?.language ?? "en",
    templateWinback: cloud?.templateWinback ?? "", templateBirthday: cloud?.templateBirthday ?? "",
    templateAnniversary: cloud?.templateAnniversary ?? "", templateReport: cloud?.templateReport ?? "",
    templateReminder: cloud?.templateReminder ?? "", token: "",
  });
  const [showCloud, setShowCloud] = useState(false);
  const f = (k: keyof CloudSetup, label: string, type = "text") => (
    <label className="block text-sm">{label}
      <input className="input" type={type} autoComplete="off" value={c[k]} onChange={(e) => setC({ ...c, [k]: e.target.value })} />
    </label>
  );
  return (
    <section className="card space-y-3">
      <h2 className="text-xl font-semibold">{t("settings.waTitle")}</h2>
      <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); onSave(m); }}>
        <fieldset className="space-y-1">
          <legend className="mb-1">{t("settings.waMode")}</legend>
          <label className="flex items-start gap-2"><input type="radio" className="mt-1" checked={m.mode === "assisted"} onChange={() => setM({ ...m, mode: "assisted" })} /><span>{t("settings.waAssisted")}</span></label>
          <label className="flex items-start gap-2"><input type="radio" className="mt-1" checked={m.mode === "automatic"} disabled={!cloud || !!cloud.pausedReason} onChange={() => setM({ ...m, mode: "automatic" })} /><span>{t("settings.waAutomatic")}</span></label>
        </fieldset>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="block text-sm">{t("settings.quietFrom")}<input className="input" type="time" value={toTime(m.quietStartMin)} onChange={(e) => setM({ ...m, quietStartMin: fromTime(e.target.value) })} /></label>
          <label className="block text-sm">{t("settings.quietTo")}<input className="input" type="time" value={toTime(m.quietEndMin)} onChange={(e) => setM({ ...m, quietEndMin: fromTime(e.target.value) })} /></label>
        </div>
        <label className="block text-sm">{t("settings.ownerWa")}<input className="input" inputMode="tel" value={m.ownerWhatsapp ?? ""} onChange={(e) => setM({ ...m, ownerWhatsapp: e.target.value || null })} /></label>
        <button className="btn-primary">{t("security.save")}</button>
      </form>

      <div className="border-t border-slate-200 pt-3 dark:border-slate-700">
        {cloud && !showCloud ? (
          <div className="space-y-1 text-sm">
            <p>{t("settings.cloudOn", { id: cloud.phoneNumberId, hint: cloud.tokenHint })}</p>
            {cloud.pausedReason && <p className="err">{cloud.pausedReason}</p>}
            <div className="flex gap-3">
              <button className="underline" onClick={() => setShowCloud(true)}>{t("settings.cloudChange")}</button>
              <button className="text-red-700 underline" onClick={onDisconnect}>{t("settings.cloudOff")}</button>
            </div>
          </div>
        ) : showCloud || !cloud ? (
          <details open={showCloud}>
            <summary className="cursor-pointer font-semibold">{t("settings.cloudTitle")}</summary>
            <p className="my-2 text-sm text-slate-500">{t("settings.cloudIntro")}</p>
            <form className="grid gap-2 sm:grid-cols-2" onSubmit={(e) => { e.preventDefault(); onConnect(c); setC({ ...c, token: "" }); setShowCloud(false); }}>
              {f("phoneNumberId", t("settings.cloudPhoneId"))}
              {f("wabaId", t("settings.cloudWaba"))}
              {f("templateWinback", t("settings.cloudTplWinback"))}
              {f("templateBirthday", t("settings.cloudTplBirthday"))}
              {f("templateAnniversary", t("settings.cloudTplAnniversary"))}
              {f("templateReport", t("settings.cloudTplReport"))}
              {f("templateReminder", t("settings.cloudTplReminder"))}
              {f("language", t("settings.cloudLang"))}
              {f("token", cloud ? t("settings.cloudTokenKeep", { hint: cloud.tokenHint }) : t("settings.cloudToken"), "password")}
              <p className="text-xs text-slate-500 sm:col-span-2">{t("settings.cloudCost")}</p>
              <button className="btn-primary sm:col-span-2">{t("settings.cloudConnect")}</button>
            </form>
          </details>
        ) : null}
      </div>
    </section>
  );
}
