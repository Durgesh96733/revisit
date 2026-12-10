import { useCallback, useEffect, useState } from "react";
import { formatPaise } from "@revisit/core";
import { api, errorMessage, type GstExportKind, type GstSummary, type GstTot, type Role } from "../api";
import { t } from "../i18n";
import { useReauth } from "../components/Reauth";
import { todayIso } from "./Bills";

const pad = (n: number) => String(n).padStart(2, "0");
const lastDay = (y: number, m: number) => new Date(Date.UTC(y, m, 0)).getUTCDate();
const d = (iso: string) => iso.split("-").reverse().join("/");

/** First and last day of a month ("2026-11") or GST quarter (Apr–Jun…). */
export function periodOf(kind: "month" | "quarter", month: string): [string, string] {
  const [y, m] = month.split("-").map(Number) as [number, number];
  if (kind === "month") return [`${y}-${pad(m)}-01`, `${y}-${pad(m)}-${pad(lastDay(y, m))}`];
  const qStart = m - ((m - 1) % 3);
  const end = qStart + 2;
  return [`${y}-${pad(qStart)}-01`, `${y}-${pad(end)}-${pad(lastDay(y, end))}`];
}

function previousMonth(): string {
  const [y, m] = todayIso().split("-").map(Number) as [number, number];
  return m === 1 ? `${y - 1}-12` : `${y}-${pad(m - 1)}`;
}

const SECTIONS = ["b2b", "b2cl", "b2cs", "cdnr", "cdnur", "nil"] as const;

/** GST returns help: what to file for a month or quarter, checks first,
 * then files for the portal and the accountant. Nothing is filed online. */
export function Gst({ role }: { role: Role }) {
  const [kind, setKind] = useState<"month" | "quarter">("month");
  const [month, setMonth] = useState(previousMonth);
  const [s, setS] = useState<GstSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [confirmFile, setConfirmFile] = useState(false);
  const { guard, dialog } = useReauth();
  const [from, to] = periodOf(kind, month);
  const owner = role === "owner";

  const load = useCallback(() => {
    setS(null);
    setError(null);
    api.gstSummary(from, to).then(setS, (e) => setError(errorMessage(e)));
  }, [from, to]);
  useEffect(load, [load]);

  const run = (fn: () => Promise<void>) => {
    setError(null);
    setNote(null);
    guard(fn).catch((e) => setError(errorMessage(e)));
  };
  const exp = (k: GstExportKind) =>
    run(async () => {
      if (await api.gstExport(k, from, to, k === "pack" && password ? password : null)) setNote(t("gst.saved"));
      load();
    });
  const errors = s?.issues.filter((i) => i.level === "error") ?? [];
  const warnings = s?.issues.filter((i) => i.level === "warning") ?? [];
  const money = (v: number) => formatPaise(v);
  const totCells = (x: GstTot) => (
    <>
      <td className="text-right">{money(x.taxablePaise)}</td>
      <td className="text-right">{money(x.igstPaise)}</td>
      <td className="text-right">{money(x.cgstPaise)}</td>
      <td className="text-right">{money(x.sgstPaise)}</td>
    </>
  );

  return (
    <div className="space-y-4">
      {dialog}
      <h1 className="text-xl font-semibold">{t("gst.title")}</h1>
      <p className="text-sm text-slate-600 dark:text-slate-300">{t("gst.intro")}</p>
      <div className="card flex flex-wrap items-end gap-3">
        <label className="block text-sm">{t("gst.periodType")}
          <select className="input" value={kind} onChange={(e) => setKind(e.target.value as "month" | "quarter")}>
            <option value="month">{t("gst.month")}</option>
            <option value="quarter">{t("gst.quarter")}</option>
          </select>
        </label>
        <label className="block text-sm">{kind === "month" ? t("gst.month") : t("gst.quarterOf")}
          <input className="input" type="month" value={month} max={todayIso().slice(0, 7)} onChange={(e) => e.target.value && setMonth(e.target.value)} />
        </label>
        <span className="pb-2 text-sm text-slate-500">{d(from)} – {d(to)}</span>
        {s?.filed && <span className="rounded bg-emerald-100 px-2 py-1 text-sm text-emerald-800">{t("gst.filed")}</span>}
      </div>
      {error && <p className="err" role="alert">{error}</p>}
      {note && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{note}</p>}

      {s && (
        <>
          {errors.length > 0 && (
            <section className="card space-y-1 border-l-4 border-red-500">
              <h2 className="font-semibold text-red-800">{t("gst.fixFirst")}</h2>
              <ul className="list-disc pl-5 text-sm">{errors.map((i, n) => <li key={n}>{i.message}</li>)}</ul>
            </section>
          )}
          {warnings.length > 0 && (
            <section className="card space-y-1 border-l-4 border-amber-400">
              <ul className="list-disc pl-5 text-sm">{warnings.map((i, n) => <li key={n}>{i.message}</li>)}</ul>
            </section>
          )}

          {s.sections.length > 0 && (
            <section className="card space-y-2 overflow-x-auto">
              <h2 className="font-semibold">{t("gst.gstr1")}{s.gstin && ` · ${s.gstin}`}</h2>
              <table className="w-full text-left text-sm [&_td]:px-2 [&_th]:px-2">
                <thead className="text-slate-500">
                  <tr><th>{t("gst.section")}</th><th className="text-right">{t("gst.docs")}</th><th className="text-right">{t("receipt.taxable")}</th><th className="text-right">IGST</th><th className="text-right">CGST</th><th className="text-right">SGST</th></tr>
                </thead>
                <tbody>
                  {SECTIONS.map((k) => s.sections.find((x) => x.section === k)).filter((x) => x !== undefined).map((x) => (
                    <tr key={x.section} className="border-t border-slate-200 dark:border-slate-700">
                      <td className="py-1">{t(`gst.sec.${x.section as (typeof SECTIONS)[number]}`)}</td>
                      <td className="text-right">{x.section === "nil" ? "" : x.count}</td>
                      {totCells(x.tot)}
                    </tr>
                  ))}
                  <tr className="border-t-2 border-slate-300 font-semibold dark:border-slate-600">
                    <td className="py-1">{t("gst.registerNet")}</td><td />
                    {totCells(s.registerNet)}
                  </tr>
                </tbody>
              </table>
              <p className="text-xs text-slate-500">{t("gst.netHint")}</p>
            </section>
          )}

          {s.gstr3b && s.sections.length > 0 && (
            <section className="card space-y-1 text-sm">
              <h2 className="font-semibold">{t("gst.gstr3b")}</h2>
              <p>{t("gst.3b31a", { taxable: money(s.gstr3b.outwardTaxable.taxablePaise), igst: money(s.gstr3b.outwardTaxable.igstPaise), cgst: money(s.gstr3b.outwardTaxable.cgstPaise), sgst: money(s.gstr3b.outwardTaxable.sgstPaise) })}</p>
              <p>{t("gst.3b31c", { amount: money(s.gstr3b.nilExemptPaise) })}</p>
              {s.gstr3b.interstateUnregistered.map((r) => (
                <p key={r.posCode}>{t("gst.3b32", { state: r.posName, taxable: money(r.taxablePaise), igst: money(r.igstPaise) })}</p>
              ))}
            </section>
          )}

          {s.compositionTurnoverPaise !== null && (
            <section className="card text-sm">
              <h2 className="font-semibold">{t("gst.composition")}</h2>
              <p>{t("gst.turnover", { amount: money(s.compositionTurnoverPaise) })}</p>
            </section>
          )}

          {s.sections.length === 0 && s.compositionTurnoverPaise === null && <p className="card text-slate-500">{t("gst.nothing")}</p>}

          {s.sections.length > 0 && (
            <section className="card space-y-3">
              <h2 className="font-semibold">{t("gst.files")}</h2>
              {!owner && <p className="text-sm text-slate-500">{t("gst.ownerOnly")}</p>}
              {owner && (
                <>
                  <div className="flex flex-wrap gap-2">
                    <button className="btn-primary" disabled={errors.length > 0} onClick={() => exp("gstr1Json")}>{t("gst.exportJson")}</button>
                    <button className="btn-ghost" disabled={errors.length > 0} onClick={() => exp("gstr1Xlsx")}>{t("gst.exportXlsx")}</button>
                    <button className="btn-ghost" disabled={errors.length > 0} onClick={() => exp("gstr3b")}>{t("gst.export3b")}</button>
                    <button className="btn-ghost" disabled={errors.length > 0} onClick={() => exp("registers")}>{t("gst.exportRegisters")}</button>
                  </div>
                  <div className="flex flex-wrap items-end gap-2 rounded-lg bg-slate-50 p-3 dark:bg-slate-800">
                    <label className="block text-sm">{t("gst.packPassword")}
                      <input className="input" type="password" autoComplete="new-password" maxLength={64} value={password} onChange={(e) => setPassword(e.target.value)} />
                    </label>
                    <button className="btn-primary" disabled={errors.length > 0} onClick={() => exp("pack")}>{t("gst.exportPack")}</button>
                    <p className="w-full text-xs text-slate-500">{t("gst.packHint")}</p>
                  </div>
                </>
              )}
            </section>
          )}

          {owner && s.canFile && (
            <section className="card space-y-2">
              <h2 className="font-semibold">{t("gst.markFiled")}</h2>
              <p className="text-sm text-slate-600 dark:text-slate-300">{t("gst.markFiledHint")}</p>
              {!confirmFile ? (
                <button className="btn-ghost" onClick={() => setConfirmFile(true)}>{t("gst.markFiledBtn", { from: d(from), to: d(to) })}</button>
              ) : (
                <div className="flex gap-2">
                  <button className="btn-primary" onClick={() => { setConfirmFile(false); run(async () => { await api.gstMarkFiled(from, to); setNote(t("gst.markedFiled")); load(); }); }}>{t("gst.confirmFiled")}</button>
                  <button className="btn-ghost" onClick={() => setConfirmFile(false)}>{t("approve.cancel")}</button>
                </div>
              )}
            </section>
          )}

          {s.filings.length > 0 && (
            <section className="card text-sm">
              <h2 className="font-semibold">{t("gst.filedList")}</h2>
              <ul>{s.filings.map((f) => <li key={f.from}>{d(f.from)} – {d(f.to)}</li>)}</ul>
            </section>
          )}
        </>
      )}
    </div>
  );
}
