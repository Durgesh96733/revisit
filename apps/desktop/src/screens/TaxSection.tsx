import { useEffect, useState } from "react";
import { api, fieldErrors, type GstStatus, type TaxChangeInput, type TaxOverview, type TaxSettings } from "../api";
import { t } from "../i18n";

const d = (iso: string) => iso.split("-").reverse().join("/");

/** Settings → Tax (owner, fresh PIN). Changing GST status or GSTIN is a
 * scheduled change from a date, with a new bill-number prefix; old bills
 * keep theirs. */
export function TaxSection({ overview, run, onChanged }: {
  overview: TaxOverview;
  run: (fn: () => Promise<void>) => void;
  onChanged: (o: TaxOverview) => void;
}) {
  const cur = overview.current;
  const [open, setOpen] = useState(false);
  const blank = (): TaxChangeInput => ({
    status: cur.status === "regular" ? "unregistered" : "regular",
    gstin: cur.gstin,
    legalName: cur.legalName,
    tradeName: cur.tradeName,
    address: cur.address,
    effectiveFrom: overview.today,
    series: "",
  });
  const [form, setForm] = useState<TaxChangeInput>(blank);
  const [errs, setErrs] = useState<Record<string, string>>({});
  const [ts, setTs] = useState<TaxSettings>(overview.settings);
  useEffect(() => setTs(overview.settings), [overview.settings]);
  const registered = form.status !== "unregistered";
  const statusLabel = (s: GstStatus) => t(`tax.status.${s}`);

  const submit = () =>
    run(async () => {
      setErrs({});
      try {
        await api.taxChange({ ...form, gstin: registered ? form.gstin : null, legalName: registered ? form.legalName : null });
        setOpen(false);
        onChanged(await api.taxOverview());
      } catch (e) {
        const f = fieldErrors(e);
        if (Object.keys(f).length > 0) setErrs(f);
        else throw e;
      }
    });

  const err = (k: string) => errs[k] && <span className="text-sm text-red-700">{errs[k]}</span>;
  return (
    <section className="card space-y-4">
      <h2 className="text-xl font-semibold">{t("tax.title")}</h2>
      <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-800">
        <div className="font-medium">{statusLabel(cur.status)}{cur.gstin && ` · GSTIN ${cur.gstin}`}</div>
        <div className="text-sm text-slate-500">
          {t("tax.since", { date: cur.effectiveFrom === "2000-01-01" ? t("tax.fromSetup") : d(cur.effectiveFrom), series: cur.series })}
        </div>
      </div>
      {overview.pending && (
        <div className="flex flex-wrap items-center gap-3 rounded-lg bg-amber-50 p-3 text-amber-900">
          <span className="flex-1">
            {t("tax.pending", { status: statusLabel(overview.pending.status), date: d(overview.pending.effectiveFrom), series: overview.pending.series })}
          </span>
          <button className="btn-ghost" onClick={() => run(async () => { await api.taxWithdraw(overview.pending!.id); onChanged(await api.taxOverview()); })}>
            {t("tax.withdraw")}
          </button>
        </div>
      )}
      {!overview.pending && !open && (
        <button className="btn-ghost" onClick={() => { setForm(blank()); setErrs({}); setOpen(true); }}>{t("tax.change")}</button>
      )}
      {open && (
        <form className="space-y-3 rounded-lg border border-slate-200 p-3 dark:border-slate-700" onSubmit={(e) => { e.preventDefault(); submit(); }}>
          <p className="text-sm text-slate-600 dark:text-slate-300">{t("tax.changeHint")}</p>
          <fieldset className="flex flex-wrap gap-4">
            {(["unregistered", "regular", "composition"] as const).map((s) => (
              <label key={s} className="flex items-center gap-2">
                <input type="radio" name="taxstatus" checked={form.status === s} onChange={() => setForm({ ...form, status: s })} />
                {statusLabel(s)}
              </label>
            ))}
          </fieldset>
          {err("status")}
          {registered && (
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="block">{t("tax.gstin")}
                <input className="input font-mono uppercase" maxLength={15} value={form.gstin ?? ""} onChange={(e) => setForm({ ...form, gstin: e.target.value.toUpperCase() })} />
                {err("gstin")}
              </label>
              <label className="block">{t("tax.legalName")}
                <input className="input" maxLength={100} value={form.legalName ?? ""} onChange={(e) => setForm({ ...form, legalName: e.target.value })} />
                {err("legalName")}
              </label>
            </div>
          )}
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="block">{t("tax.tradeName")}
              <input className="input" maxLength={100} value={form.tradeName} onChange={(e) => setForm({ ...form, tradeName: e.target.value })} />
              {err("tradeName")}
            </label>
            <label className="block">{t("tax.address")}
              <input className="input" maxLength={300} value={form.address} onChange={(e) => setForm({ ...form, address: e.target.value })} />
              {err("address")}
            </label>
            <label className="block">{t("tax.effectiveFrom")}
              <input className="input" type="date" min={overview.today} value={form.effectiveFrom} onChange={(e) => setForm({ ...form, effectiveFrom: e.target.value })} />
              {err("effectiveFrom")}
            </label>
            <label className="block">{t("tax.series")}
              <input className="input uppercase" maxLength={5} placeholder={registered ? "GST" : "BOS"} value={form.series} onChange={(e) => setForm({ ...form, series: e.target.value.toUpperCase() })} />
              <span className="text-xs text-slate-500">{t("tax.seriesHint", { used: overview.usedSeries.join(", ") })}</span>
              {err("series")}
            </label>
          </div>
          <div className="flex gap-2">
            <button className="btn-primary">{t("tax.schedule")}</button>
            <button type="button" className="btn-ghost" onClick={() => setOpen(false)}>{t("approve.cancel")}</button>
          </div>
        </form>
      )}

      {cur.status === "regular" && (
        <div className="space-y-2">
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={ts.largeTaxpayer} onChange={(e) => setTs({ ...ts, largeTaxpayer: e.target.checked })} />
            {t("tax.large", { label: overview.largeTurnoverLabel })}
          </label>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={ts.showReverseCharge} onChange={(e) => setTs({ ...ts, showReverseCharge: e.target.checked })} />
            {t("tax.reverseCharge")}
          </label>
          <label className="block">{t("tax.signatory")}
            <input className="input" maxLength={60} value={ts.signatory} onChange={(e) => setTs({ ...ts, signatory: e.target.value })} />
          </label>
          <button className="btn-primary" onClick={() => run(async () => { const s = await api.taxSettingsUpdate(ts); onChanged({ ...overview, settings: s }); })}>
            {t("security.save")}
          </button>
          <p className="rounded bg-slate-50 px-3 py-2 text-sm text-slate-600 dark:bg-slate-800 dark:text-slate-300">
            {t("tax.einvoice", { label: overview.einvoiceTurnoverLabel })}
          </p>
        </div>
      )}
    </section>
  );
}
