import { useEffect, useState } from "react";
import { formatPaise, formatRateBp } from "@revisit/core";
import { api, errorMessage, type Dashboard, type Membership, type ReportKind, type ReportTable, type Role } from "../api";
import { t } from "../i18n";
import { useReauth } from "../components/Reauth";
import { todayIso } from "./Bills";

const KINDS: ReportKind[] = [
  "salesByDay", "salesByItem", "salesByStaff", "salesByUser", "paymentModes", "discounts",
  "gstByRate", "hsnSummary", "newCustomers", "stockMovements",
];

function monthStart(iso: string) {
  return iso.slice(0, 8) + "01";
}

export function ReportTableView({ table }: { table: ReportTable }) {
  const fmt = (v: string | number | null, kind: string) =>
    v === null ? "" : kind === "money" ? formatPaise(Number(v)) : kind === "rate" ? formatRateBp(Number(v))
      : typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v) ? v.split("-").reverse().join("/") : String(v);
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left text-sm [&_td]:px-2 [&_th]:px-2">
        <thead className="text-slate-500">
          <tr>{table.columns.map((c, i) => <th key={i} className={c.kind === "text" ? "" : "text-right"}>{c.label}</th>)}</tr>
        </thead>
        <tbody>
          {table.rows.map((r, i) => (
            <tr key={i} className="border-t border-slate-200 dark:border-slate-700">
              {r.map((v, j) => <td key={j} className={table.columns[j]!.kind === "text" ? "py-1" : "py-1 text-right"}>{fmt(v, table.columns[j]!.kind)}</td>)}
            </tr>
          ))}
          {table.rows.length === 0 && <tr><td colSpan={table.columns.length} className="py-6 text-center text-slate-500">{t("rep.empty")}</td></tr>}
          {table.rows.length > 0 && table.totals.some((x) => x !== null) && (
            <tr className="border-t-2 border-slate-300 font-semibold dark:border-slate-600">
              {table.totals.map((v, j) => <td key={j} className={j === 0 ? "py-1" : "py-1 text-right"}>{j === 0 && v === null ? t("rep.total") : fmt(v, table.columns[j]!.kind)}</td>)}
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}

export function Reports({ role, hasMemberships }: { role: Role; hasMemberships: boolean }) {
  const [d, setD] = useState<Dashboard | null>(null);
  const [expiring, setExpiring] = useState<Membership[]>([]);
  const [kind, setKind] = useState<ReportKind>("salesByDay");
  const [from, setFrom] = useState(monthStart(todayIso()));
  const [to, setTo] = useState(todayIso());
  const [table, setTable] = useState<ReportTable | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const { guard, dialog } = useReauth();

  useEffect(() => {
    api.dashboard().then(setD, (e) => setError(errorMessage(e)));
    if (hasMemberships) api.membershipsExpiring().then(setExpiring, () => {});
  }, [hasMemberships]);
  useEffect(() => {
    setTable(null);
    api.report(kind, from, to).then(setTable, (e) => setError(errorMessage(e)));
  }, [kind, from, to]);

  const exp = async (k: ReportKind, format: "csv" | "xlsx") => {
    setError(null);
    setNote(null);
    try {
      await guard(async () => {
        if (await api.reportExport(k, from, to, format)) setNote(t("rep.saved"));
      });
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const tile = (label: string, value: string, hint?: string, warn = false) => (
    <div className={`card ${warn ? "ring-2 ring-amber-400" : ""}`}>
      <div className="text-sm text-slate-500">{label}</div>
      <div className="text-2xl font-semibold">{value}</div>
      {hint && <div className="text-xs text-slate-500">{hint}</div>}
    </div>
  );
  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold">{t("rep.title")}</h1>
      {error && <p className="err" role="alert">{error}</p>}
      {note && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{note}</p>}
      {d && (
        <>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            {tile(t("rep.todaySales"), formatPaise(d.salesPaise), t("rep.bills", { n: d.bills }))}
            {tile(t("rep.customersToday"), t("rep.newReturning", { n: d.newCustomers, r: d.returningCustomers }))}
            {tile(t("rep.noDetails"), `${Math.round(d.walkinBp / 100)}%`, t("rep.noDetailsHint"), d.walkinBp > 3000)}
            {tile(t("rep.recovered"), formatPaise(d.recoveredMonthPaise), t("rep.recoveredAll", { amount: formatPaise(d.recoveredAllTimePaise) }))}
            {tile(t("rep.regulars"), String(d.regulars), t("rep.atRisk", { n: d.atRisk }))}
            {tile(t("rep.winbackRate"), d.winbacks30d ? `${Math.round((d.cameBack30d * 100) / d.winbacks30d)}%` : "—", t("rep.winbackRateHint", { sent: d.winbacks30d, back: d.cameBack30d }))}
            {tile(t("rep.waiting"), String(d.messagesWaiting))}
            {d.lowStock > 0 && tile(t("rep.lowStock"), String(d.lowStock), undefined, true)}
            {d.membershipsExpiring7d > 0 && tile(t("rep.expiring"), String(d.membershipsExpiring7d))}
            {d.appointmentsToday > 0 && tile(t("rep.appointments"), String(d.appointmentsToday))}
          </div>
        </>
      )}

      {hasMemberships && expiring.length > 0 && (
        <section className="card space-y-2">
          <h2 className="text-lg font-semibold">{t("rep.expiringTitle")}</h2>
          <ul className="text-sm">
            {expiring.map((m) => (
              <li key={m.id} className="py-1">{m.customerName} · {m.name} · {t("rep.endsOn", { date: m.endOn.split("-").reverse().join("/") })}</li>
            ))}
          </ul>
        </section>
      )}

      <section className="card space-y-3">
        <div className="flex flex-wrap items-end gap-3">
          <label className="block text-sm">{t("rep.report")}
            <select className="input" value={kind} onChange={(e) => setKind(e.target.value as ReportKind)}>
              {KINDS.map((k) => <option key={k} value={k}>{t(`rep.kind.${k}`)}</option>)}
            </select>
          </label>
          <label className="block text-sm">{t("rep.from")}<input className="input" type="date" value={from} max={to} onChange={(e) => e.target.value && setFrom(e.target.value)} /></label>
          <label className="block text-sm">{t("rep.to")}<input className="input" type="date" value={to} min={from} max={todayIso()} onChange={(e) => e.target.value && setTo(e.target.value)} /></label>
          <button className="btn-ghost" onClick={() => exp(kind, "xlsx")}>{t("rep.excel")}</button>
          <button className="btn-ghost" onClick={() => exp(kind, "csv")}>{t("rep.csv")}</button>
          <button className="btn-ghost" onClick={() => window.print()}>{t("bill.print")}</button>
        </div>
        {table && (
          <div className="print-area">
            <h2 className="font-semibold">{table.title} · {table.from.split("-").reverse().join("/")} – {table.to.split("-").reverse().join("/")}</h2>
            <ReportTableView table={table} />
          </div>
        )}
      </section>

      {role === "owner" && (
        <section className="card space-y-2">
          <h2 className="text-lg font-semibold">{t("rep.customerList")}</h2>
          <p className="text-sm text-slate-500">{t("rep.customerListHint")}</p>
          <div className="flex gap-2">
            <button className="btn-ghost" onClick={() => exp("customerList", "xlsx")}>{t("rep.excel")}</button>
            <button className="btn-ghost" onClick={() => exp("customerList", "csv")}>{t("rep.csv")}</button>
          </div>
        </section>
      )}
      {dialog}
    </div>
  );
}

/** Staff: just their own bills today. */
export function MyDay() {
  const [table, setTable] = useState<ReportTable | null>(null);
  useEffect(() => {
    api.myDay().then(setTable, () => {});
  }, []);
  if (!table) return null;
  return (
    <section className="card space-y-2">
      <h2 className="font-semibold">{table.title}</h2>
      <ReportTableView table={table} />
    </section>
  );
}
