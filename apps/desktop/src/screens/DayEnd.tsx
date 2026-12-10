import { useCallback, useEffect, useState } from "react";
import { formatPaise, parseRupees } from "@revisit/core";
import { api, errorMessage, type DayReport } from "../api";
import { t } from "../i18n";
import { todayIso } from "./Bills";

export function DayEnd() {
  const [date, setDate] = useState(todayIso());
  const [r, setR] = useState<DayReport | null>(null);
  const [opening, setOpening] = useState("0");
  const [counted, setCounted] = useState("");
  const [note, setNote] = useState("");
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    setError(null);
    api.dayReport(date).then(setR, (e) => setError(errorMessage(e)));
  }, [date]);
  useEffect(load, [load]);

  const op = parseRupees(opening);
  const ct = parseRupees(counted);
  const expected = r && op !== null ? op + r.cashInPaise - r.cashRefundsPaise : null;
  const row = (label: string, v: string | number, warn = false) => (
    <div className={`flex justify-between border-b border-slate-100 py-1 dark:border-slate-700 ${warn ? "text-amber-700" : ""}`}><span>{label}</span><span>{v}</span></div>
  );

  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <section className="card space-y-2">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-xl font-semibold">{t("day.title")}</h1>
          <input type="date" className="input w-auto" aria-label={t("bills.date")} value={date} max={todayIso()} onChange={(e) => e.target.value && setDate(e.target.value)} />
          <button className="btn-ghost" onClick={() => window.print()}>{t("bill.print")}</button>
        </div>
        {error && <p className="err">{error}</p>}
        {r && (
          <div className="print-area">
            {!r.invoicesOk && <p className="err" role="alert">{t("day.chainBroken")}</p>}
            {r.numberingGaps.length > 0 && <p className="err" role="alert">{t("day.gaps", { list: r.numberingGaps.map((g) => `${g.series}/${g.fy}: ${g.missing.join(", ")}`).join("; ") })}</p>}
            {row(t("day.bills"), r.bills)}
            {row(t("day.sales"), formatPaise(r.salesPaise))}
            {r.creditNotes > 0 && row(t("day.refunds", { count: r.creditNotes }), "−" + formatPaise(r.refundsPaise))}
            {row(t("day.net"), formatPaise(r.netSalesPaise))}
            {r.taxPaise !== 0 && row(t("day.tax"), formatPaise(r.taxPaise))}
            {r.byMode.map((m) => row(t(`pay.${m.mode}`), formatPaise(m.amountPaise)))}
            {row(t("day.discounts"), formatPaise(r.discountPaise), r.overrides > 0)}
            {r.overrides > 0 && row(t("day.overrides"), r.overrides, true)}
            {row(t("day.rewards", { count: r.loyaltyRewards }), formatPaise(r.loyaltyPaise))}
            {r.loyaltyByStaff.map((s) => row(t("day.rewardsBy", { name: s.name }), `${s.count} · ${formatPaise(s.amountPaise)}`))}
            {r.billsWithoutCustomer > 0 && row(t("day.walkins"), r.billsWithoutCustomer)}
            {r.staleParked.length > 0 && row(t("day.held"), r.staleParked.map((p) => p.label).join(", "), true)}
          </div>
        )}
      </section>
      <section className="card space-y-3 self-start">
        <h2 className="text-lg font-semibold">{t("day.cashTitle")}</h2>
        {r?.closing ? (
          <div className="space-y-1">
            {row(t("day.opening"), formatPaise(r.closing.openingPaise))}
            {row(t("day.expected"), formatPaise(r.closing.expectedPaise))}
            {row(t("day.counted"), formatPaise(r.closing.countedPaise))}
            {row(t("day.difference"), formatPaise(r.closing.differencePaise), r.closing.differencePaise !== 0)}
            {r.closing.note && <p className="text-sm">{r.closing.note}</p>}
            <p className="text-sm text-slate-500">{t("day.closedBy", { name: r.closing.closedBy })}</p>
          </div>
        ) : (
          <form
            className="space-y-2"
            onSubmit={async (e) => {
              e.preventDefault();
              if (op === null || ct === null) return setError(t("day.amountInvalid"));
              try {
                setR(await api.dayClose(date, op, ct, note));
              } catch (err) {
                setError(errorMessage(err));
              }
            }}
          >
            <label className="block">{t("day.opening")}<input className="input" inputMode="decimal" value={opening} onChange={(e) => setOpening(e.target.value)} /></label>
            {expected !== null && <p>{t("day.expectedIs", { amount: formatPaise(expected) })}</p>}
            <label className="block">{t("day.counted")}<input className="input" inputMode="decimal" value={counted} onChange={(e) => setCounted(e.target.value)} /></label>
            {expected !== null && ct !== null && ct !== expected && (
              <p className="text-amber-700">{ct > expected ? t("day.over", { amount: formatPaise(ct - expected) }) : t("day.shortBy", { amount: formatPaise(expected - ct) })}</p>
            )}
            <label className="block">{t("day.note")}<input className="input" maxLength={300} value={note} onChange={(e) => setNote(e.target.value)} /></label>
            <button className="btn-primary" disabled={ct === null}>{t("day.close")}</button>
            <p className="text-sm text-slate-500">{t("day.closeHint")}</p>
          </form>
        )}
      </section>
    </div>
  );
}
