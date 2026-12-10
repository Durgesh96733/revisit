import { useCallback, useEffect, useState } from "react";
import { formatPaise } from "@revisit/core";
import { api, errorMessage, type BillListItem, type PaymentMode, type Role } from "../api";
import { t } from "../i18n";
import { ReceiptView } from "../components/Receipt";

export function todayIso(): string {
  // IST calendar date, matching the backend's business date.
  const ist = new Date(Date.now() + 330 * 60_000);
  return ist.toISOString().slice(0, 10);
}

export function Bills({ role }: { role: Role }) {
  const canManage = role !== "staff";
  const [date, setDate] = useState(todayIso());
  const [list, setList] = useState<BillListItem[]>([]);
  const [open, setOpen] = useState<number | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [reason, setReason] = useState("");
  const [refund, setRefund] = useState<PaymentMode>("cash");
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const load = useCallback(() => {
    api.billsForDay(canManage ? date : null).then(setList, (e) => setError(errorMessage(e)));
  }, [date, canManage]);
  useEffect(load, [load]);

  const current = list.find((b) => b.id === open);
  return (
    <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_24rem]">
      <section className="card space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-xl font-semibold">{t("bills.title")}</h1>
          {canManage && (
            <input type="date" className="input w-auto" aria-label={t("bills.date")} value={date} max={todayIso()} onChange={(e) => e.target.value && setDate(e.target.value)} />
          )}
        </div>
        {message && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{message}</p>}
        {error && <p className="err">{error}</p>}
        <table className="w-full text-left [&_td]:px-2 [&_th]:px-2">
          <thead className="text-sm text-slate-500">
            <tr><th>{t("bills.number")}</th><th>{t("bills.time")}</th><th>{t("bills.customer")}</th><th className="text-right">{t("bills.amount")}</th></tr>
          </thead>
          <tbody>
            {list.map((b) => (
              <tr key={b.id} className={`cursor-pointer border-t border-slate-200 dark:border-slate-700 ${open === b.id ? "bg-slate-100 dark:bg-slate-700" : ""}`} onClick={() => { setOpen(b.id); setCancelling(false); setMessage(null); }}>
                <td className="py-2">
                  <button className="underline" onClick={() => setOpen(b.id)}>{b.number}</button>
                  {b.status === "cancelled" && <span className="ml-2 rounded bg-red-100 px-1.5 text-xs text-red-800">{t("bills.cancelled")}</span>}
                  {b.docType === "credit_note" && <span className="ml-2 rounded bg-amber-100 px-1.5 text-xs text-amber-800">{t("bills.creditNote")}</span>}
                </td>
                <td>{b.time}</td>
                <td>{b.customerName ?? t("bills.walkin")}</td>
                <td className="text-right">{b.docType === "credit_note" ? "−" : ""}{formatPaise(b.totalPaise)}</td>
              </tr>
            ))}
            {list.length === 0 && <tr><td colSpan={4} className="py-6 text-center text-slate-500">{t("bills.none")}</td></tr>}
          </tbody>
        </table>
      </section>
      {current && (
        <section className="space-y-3">
          <div className="flex flex-wrap gap-2">
            <button className="btn-primary" onClick={() => window.print()}>{t("bill.print")}</button>
            {canManage && current.status === "final" && current.docType !== "credit_note" && (
              <button
                className="btn-ghost text-red-700"
                onClick={async () => {
                  // Refund the same way the customer paid, unless changed.
                  const d = await api.billDetail(current.id).catch(() => null);
                  setRefund(d?.payments[0]?.mode ?? "cash");
                  setCancelling(true);
                }}
              >
                {t("bills.cancel")}
              </button>
            )}
          </div>
          {cancelling && (
            <form
              className="card space-y-2"
              onSubmit={async (e) => {
                e.preventDefault();
                try {
                  const cn = await api.billCancel(current.id, reason, refund);
                  setMessage(t("bills.cancelledMsg", { number: current.number, cn: cn.number }));
                  setCancelling(false);
                  setReason("");
                  setOpen(cn.id);
                  load();
                } catch (err) {
                  setError(errorMessage(err));
                }
              }}
            >
              <p>{t("bills.cancelIntro")}</p>
              <input className="input" autoFocus placeholder={t("bills.reason")} aria-label={t("bills.reason")} value={reason} onChange={(e) => setReason(e.target.value)} />
              <label className="block text-sm">
                {t("bills.refundBy")}
                <select className="input" value={refund} onChange={(e) => setRefund(e.target.value as PaymentMode)}>
                  {(["cash", "upi", "card", "other"] as const).map((m) => <option key={m} value={m}>{t(`pay.${m}`)}</option>)}
                </select>
              </label>
              <div className="flex gap-2">
                <button className="btn-primary" disabled={reason.trim().length < 3}>{t("bills.confirmCancel")}</button>
                <button type="button" className="btn-ghost" onClick={() => setCancelling(false)}>{t("bills.keep")}</button>
              </div>
            </form>
          )}
          <ReceiptView key={current.id} id={current.id} />
        </section>
      )}
    </div>
  );
}
