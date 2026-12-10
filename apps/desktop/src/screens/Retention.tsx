import { useEffect, useState } from "react";
import { formatPaise } from "@revisit/core";
import { api, errorMessage, type WeeklyReport } from "../api";
import { t } from "../i18n";
import { StatusBadge } from "./Customers";

const fmtDate = (iso: string) => iso.split("-").reverse().join("/");

/** "Customers you're about to lose" — the weekly owner report, live. */
export function Retention({ onOpenCustomer }: { onOpenCustomer: (id: number) => void }) {
  const [r, setR] = useState<WeeklyReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.weeklyReport().then(setR, (e) => setError(errorMessage(e)));
  }, []);
  if (!r) return error ? <p className="err">{error}</p> : null;
  const stat = (label: string, value: string, hint?: string) => (
    <div className="card">
      <div className="text-sm text-slate-500">{label}</div>
      <div className="text-2xl font-semibold">{value}</div>
      {hint && <div className="text-xs text-slate-500">{hint}</div>}
    </div>
  );
  return (
    <div className="space-y-4 print-area">
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="text-xl font-semibold">{t("ret.title")}</h1>
        <button className="btn-ghost" onClick={() => window.print()}>{t("bill.print")}</button>
      </div>
      {error && <p className="err">{error}</p>}
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {stat(t("ret.revenue"), formatPaise(r.revenueRecoveredPaise), t("ret.revenue30", { amount: formatPaise(r.revenueRecovered30dPaise) }))}
        {stat(t("ret.nudges"), String(r.nudgesSent), t("ret.cameBack", { n: r.cameBack }))}
        {stat(t("ret.atRiskCount"), String(r.atRisk.length), t("ret.overdueLapsed", { overdue: r.overdueCount, lapsed: r.lapsedCount }))}
        {stat(t("ret.cloudMonth"), String(r.cloudSentThisMonth), t("ret.cloudCost"))}
      </div>

      <section className="card space-y-2">
        <h2 className="text-lg font-semibold">{t("ret.aboutToLose")}</h2>
        <p className="text-sm text-slate-500">{t("ret.aboutToLoseHint")}</p>
        <table className="w-full text-left [&_td]:px-2 [&_th]:px-2">
          <thead className="text-sm text-slate-500">
            <tr><th>{t("cust.name")}</th><th>{t("cust.last")}</th><th>{t("ret.usually")}</th><th className="text-right">{t("cust.spend")}</th><th /></tr>
          </thead>
          <tbody>
            {r.atRisk.map((a) => (
              <tr key={a.customerId} className="border-t border-slate-200 dark:border-slate-700">
                <td className="py-2">
                  <button className="underline" onClick={() => onOpenCustomer(a.customerId)}>{a.name}</button> <StatusBadge s={a.status} />
                  <div className="text-xs text-slate-500">{a.phone}</div>
                </td>
                <td>{t("ret.daysAgo", { days: a.daysSince })}</td>
                <td>{a.usualGapDays !== null ? t("ret.everyDays", { days: a.usualGapDays }) : "—"}</td>
                <td className="text-right">{formatPaise(a.totalSpendPaise)}</td>
                <td className="text-right">
                  <button className="btn-ghost text-sm" onClick={() => api.openChat(a.customerId).catch((e) => setError(errorMessage(e)))}>
                    {t("ret.whatsapp")}
                  </button>
                </td>
              </tr>
            ))}
            {r.atRisk.length === 0 && <tr><td colSpan={5} className="py-6 text-center text-slate-500">{t("ret.noneAtRisk")}</td></tr>}
          </tbody>
        </table>
      </section>

      <section className="card space-y-2">
        <h2 className="text-lg font-semibold">{t("ret.upcoming")}</h2>
        <ul className="text-sm">
          {r.upcoming.map((u) => (
            <li key={`${u.customerId}-${u.kind}`} className="py-1">
              {fmtDate(u.date)} · <button className="underline" onClick={() => onOpenCustomer(u.customerId)}>{u.name}</button> · {t(`msg.kind.${u.kind}`)}
            </li>
          ))}
          {r.upcoming.length === 0 && <li className="text-slate-500">{t("ret.noUpcoming")}</li>}
        </ul>
      </section>
    </div>
  );
}
