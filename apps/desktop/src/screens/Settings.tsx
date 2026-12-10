import { useCallback, useEffect, useState } from "react";
import { formatPaise, paiseToInput, parseRupees } from "@revisit/core";
import { api, errorMessage, isApiError, type AuditReport, type BillingSettings, type LoyaltySettings, type PaymentMode, type Role, type UserSummary } from "../api";
import { t } from "../i18n";

/** Runs `action`; if the backend says a fresh PIN is needed, asks for it and retries once. */
function useReauth() {
  const [pending, setPending] = useState<null | (() => Promise<void>)>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);

  const guard = useCallback(async (action: () => Promise<void>) => {
    try {
      await action();
    } catch (e) {
      if (isApiError(e) && e.code === "reauth_required") setPending(() => action);
      else throw e;
    }
  }, []);

  const dialog = pending && (
    <div className="fixed inset-0 z-10 grid place-items-center bg-black/40" role="dialog" aria-modal="true">
      <form
        className="card w-96 space-y-3"
        onSubmit={async (e) => {
          e.preventDefault();
          try {
            await api.reauth(pin);
            setPin("");
            const a = pending;
            setPending(null);
            setError(null);
            await a();
          } catch (err) {
            setPin("");
            setError(errorMessage(err));
          }
        }}
      >
        <h2 className="text-lg font-semibold">{t("reauth.title")}</h2>
        <p>{t("reauth.intro")}</p>
        <input className="input" type="password" value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} autoFocus />
        {error && <p className="err" role="alert">{error}</p>}
        <div className="flex gap-2">
          <button type="button" className="btn-ghost" onClick={() => { setPending(null); setPin(""); setError(null); }}>{t("common.cancel")}</button>
          <button className="btn-primary flex-1">{t("reauth.ok")}</button>
        </div>
      </form>
    </div>
  );
  return { guard, dialog };
}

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

  const run = (fn: () => Promise<void>) => {
    setError(null);
    setNote(null);
    guard(fn).catch((e) => setError(errorMessage(e)));
  };
  const [billing, setBilling] = useState<BillingSettings | null>(null);
  const [loyalty, setLoyalty] = useState<LoyaltySettings | null>(null);
  const load = () =>
    run(async () => {
      setUsers(await api.listUsers());
      setBilling(await api.billingSettingsGet());
      setLoyalty(await api.loyaltySettingsGet());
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
        </div>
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
