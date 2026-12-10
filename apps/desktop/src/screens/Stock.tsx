import { useCallback, useEffect, useState } from "react";
import { api, errorMessage, type Role, type StockRow } from "../api";
import { t } from "../i18n";

/** Boutique stock: counts, low-stock flags, and corrections with a reason. */
export function Stock({ role }: { role: Role }) {
  const [rows, setRows] = useState<StockRow[]>([]);
  const [edit, setEdit] = useState<{ row: StockRow; count: string; note: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(() => {
    api.stockList().then(setRows, (e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);
  const canAdjust = role !== "staff";
  return (
    <section className="card space-y-3">
      <h1 className="text-xl font-semibold">{t("stock.title")}</h1>
      {error && <p className="err" role="alert">{error}</p>}
      <table className="w-full text-left [&_td]:px-2 [&_th]:px-2">
        <thead className="text-sm text-slate-500"><tr><th>{t("cust.name")}</th><th>{t("stock.variant")}</th><th className="text-right">{t("stock.count")}</th><th /></tr></thead>
        <tbody>
          {rows.map((r) => (
            <tr key={`${r.itemId}-${r.variant ?? ""}`} className="border-t border-slate-200 dark:border-slate-700">
              <td className="py-2">{r.name}</td>
              <td>{r.variant ?? ""}</td>
              <td className={`text-right ${r.low ? "font-semibold text-amber-700" : ""}`}>{r.stock}{r.low && ` · ${t("stock.low")}`}</td>
              <td className="text-right">{canAdjust && <button className="text-sm underline" onClick={() => setEdit({ row: r, count: String(r.stock), note: "" })}>{t("stock.adjust")}</button>}</td>
            </tr>
          ))}
          {rows.length === 0 && <tr><td colSpan={4} className="py-6 text-center text-slate-500">{t("stock.none")}</td></tr>}
        </tbody>
      </table>
      {edit && (
        <form
          className="space-y-2 rounded-lg border border-slate-200 p-3 dark:border-slate-700"
          onSubmit={async (e) => {
            e.preventDefault();
            try {
              await api.stockAdjust(edit.row.itemId, edit.row.variant, Number(edit.count), edit.note);
              setEdit(null);
              setError(null);
              load();
            } catch (err) {
              setError(errorMessage(err));
            }
          }}
        >
          <p className="font-semibold">{edit.row.name}{edit.row.variant ? ` (${edit.row.variant})` : ""}</p>
          <label className="block text-sm">{t("stock.counted")}<input className="input" inputMode="numeric" value={edit.count} onChange={(e) => setEdit({ ...edit, count: e.target.value })} /></label>
          <label className="block text-sm">{t("stock.reason")}<input className="input" maxLength={120} value={edit.note} onChange={(e) => setEdit({ ...edit, note: e.target.value })} /></label>
          <div className="flex gap-2">
            <button className="btn-primary" disabled={!/^\d+$/.test(edit.count)}>{t("security.save")}</button>
            <button type="button" className="btn-ghost" onClick={() => setEdit(null)}>{t("approve.cancel")}</button>
          </div>
        </form>
      )}
    </section>
  );
}
