import { useState } from "react";
import { api, errorMessage, type BackupSummary, type CompareReport } from "../api";
import { t } from "../i18n";
import { useReauth } from "./Reauth";

/** Restore a backup: choose the file, enter the Recovery Key, check what's
 * inside, then confirm. Used on a new computer, when the data can't be
 * opened, and from Settings (owner + PIN). */
export function RestoreFlow({ onDone, onCancel, replacing }: { onDone: () => void; onCancel: () => void; replacing: boolean }) {
  const [file, setFile] = useState<{ name: string; bytes: number } | null>(null);
  const [key, setKey] = useState("");
  const [summary, setSummary] = useState<BackupSummary | null>(null);
  const [understood, setUnderstood] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { guard, dialog } = useReauth();

  const run = (fn: () => Promise<void>) => {
    setError(null);
    setBusy(true);
    guard(fn)
      .catch((e) => setError(errorMessage(e)))
      .finally(() => setBusy(false));
  };

  return (
    <div className="space-y-3">
      {dialog}
      <h2 className="text-lg font-semibold">{t("restore.title")}</h2>
      {error && <p className="err" role="alert">{error}</p>}
      {!file && (
        <>
          <p className="text-sm text-slate-600 dark:text-slate-300">{t("restore.intro")}</p>
          <div className="flex gap-2">
            <button className="btn-primary" disabled={busy} onClick={() => run(async () => { const f = await api.backupPickFile(); if (f) setFile(f); })}>
              {t("restore.choose")}
            </button>
            <button className="btn-ghost" onClick={onCancel}>{t("approve.cancel")}</button>
          </div>
        </>
      )}
      {file && !summary && (
        <form className="space-y-2" onSubmit={(e) => { e.preventDefault(); run(async () => setSummary(await api.backupInspect(key))); }}>
          <p className="text-sm">{t("restore.file", { name: file.name })}</p>
          <label className="block">{t("restore.key")}
            <input className="input font-mono uppercase" autoComplete="off" spellCheck={false} maxLength={60} value={key} onChange={(e) => setKey(e.target.value)} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" />
          </label>
          <div className="flex gap-2">
            <button className="btn-primary" disabled={busy || key.trim().length < 24}>{busy ? t("restore.opening") : t("restore.open")}</button>
            <button type="button" className="btn-ghost" onClick={onCancel}>{t("approve.cancel")}</button>
          </div>
        </form>
      )}
      {summary && (
        <div className="space-y-2">
          <div className="rounded-lg bg-slate-50 p-3 text-sm dark:bg-slate-800">
            <div className="font-medium">{summary.businessName}</div>
            <div>{t("restore.made", { date: summary.createdDate })}</div>
            <div>{t("restore.counts", { bills: summary.bills, customers: summary.customers })}</div>
            {summary.lastBillDate && <div>{t("restore.lastBill", { date: summary.lastBillDate.split("-").reverse().join("/") })}</div>}
          </div>
          {replacing && <p className="rounded bg-amber-50 px-3 py-2 text-sm text-amber-900">{t("restore.replaceWarning")}</p>}
          {replacing && !summary.sameShop && <p className="err" role="alert">{t("restore.otherShop")}</p>}
          {replacing && summary.billsOnlyHere > 0 && (
            <div className="rounded bg-amber-50 px-3 py-2 text-sm text-amber-900">
              <p>{t("restore.billsOnlyHere", { count: summary.billsOnlyHere })}</p>
              <label className="mt-1 flex items-center gap-2 font-medium">
                <input type="checkbox" checked={understood} onChange={(e) => setUnderstood(e.target.checked)} />
                {t("restore.understand")}
              </label>
            </div>
          )}
          {replacing && summary.sameShop && <p className="text-sm text-slate-600 dark:text-slate-300">{t("restore.kept")}</p>}
          <div className="flex gap-2">
            <button className="btn-primary" disabled={busy || (replacing && summary.billsOnlyHere > 0 && !understood)} onClick={() => run(async () => { await api.backupRestore(key); setKey(""); onDone(); })}>
              {busy ? t("restore.restoring") : t("restore.confirm")}
            </button>
            <button className="btn-ghost" onClick={onCancel}>{t("approve.cancel")}</button>
          </div>
        </div>
      )}
    </div>
  );
}

/** Owner check against an older backup: every saved bill and activity-log
 * entry in the backup must still be here, unchanged. Changes nothing. */
export function CompareFlow({ onClose }: { onClose: () => void }) {
  const [file, setFile] = useState<{ name: string } | null>(null);
  const [key, setKey] = useState("");
  const [report, setReport] = useState<CompareReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { guard, dialog } = useReauth();
  const run = (fn: () => Promise<void>) => {
    setError(null);
    setBusy(true);
    guard(fn)
      .catch((e) => setError(errorMessage(e)))
      .finally(() => setBusy(false));
  };
  return (
    <div className="space-y-3 rounded-lg border border-slate-200 p-3 dark:border-slate-700">
      {dialog}
      <h3 className="font-semibold">{t("compare.title")}</h3>
      <p className="text-sm text-slate-600 dark:text-slate-300">{t("compare.intro")}</p>
      {error && <p className="err" role="alert">{error}</p>}
      {!file && (
        <div className="flex gap-2">
          <button className="btn-primary" disabled={busy} onClick={() => run(async () => { const f = await api.backupPickFile(); if (f) setFile(f); })}>
            {t("restore.choose")}
          </button>
          <button className="btn-ghost" onClick={onClose}>{t("approve.cancel")}</button>
        </div>
      )}
      {file && !report && (
        <form className="space-y-2" onSubmit={(e) => { e.preventDefault(); run(async () => { setReport(await api.backupCompare(key)); setKey(""); }); }}>
          <p className="text-sm">{t("restore.file", { name: file.name })}</p>
          <label className="block">{t("restore.key")}
            <input className="input font-mono uppercase" autoComplete="off" spellCheck={false} maxLength={60} value={key} onChange={(e) => setKey(e.target.value)} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" />
          </label>
          <div className="flex gap-2">
            <button className="btn-primary" disabled={busy || key.trim().length < 24}>{busy ? t("compare.running") : t("compare.run")}</button>
            <button type="button" className="btn-ghost" onClick={onClose}>{t("approve.cancel")}</button>
          </div>
        </form>
      )}
      {report && (
        <div className="space-y-2" role="status">
          {!report.sameShop ? (
            <p className="err">{t("compare.otherShop")}</p>
          ) : report.ok ? (
            <p className="text-emerald-700">{t("compare.ok", { count: report.recordsChecked, date: report.createdDate })}</p>
          ) : (
            <>
              <p className="err">{t("compare.bad", { changed: report.changed, missing: report.missing, date: report.createdDate })}</p>
              <ul className="list-disc pl-5 text-sm">
                {report.problems.map((p, i) => <li key={i}>{p}</li>)}
              </ul>
              {report.changed + report.missing > report.problems.length && <p className="text-sm">{t("compare.more")}</p>}
            </>
          )}
          <button className="btn-ghost" onClick={onClose}>{t("common.close")}</button>
        </div>
      )}
    </div>
  );
}
