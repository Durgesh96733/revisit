import { useState } from "react";
import { formatPaise } from "@revisit/core";
import { api, errorMessage, type ImportPreview } from "../api";
import { t } from "../i18n";

/**
 * Bulk add: paste rows from a spreadsheet, or pick a CSV file (opened by the
 * backend in a Windows dialog). Every row is checked first; bad rows are
 * listed with reasons and are never added.
 */
export function ImportPanel({
  parseText,
  pickFile,
  onAccept,
  onClose,
}: {
  parseText: (text: string) => Promise<ImportPreview>;
  pickFile: () => Promise<ImportPreview | null>;
  onAccept: (p: ImportPreview) => Promise<void> | void;
  onClose: () => void;
}) {
  const [text, setText] = useState("");
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const run = async (fn: () => Promise<ImportPreview | null>) => {
    setBusy(true);
    setError(null);
    try {
      const p = await fn();
      if (p) setPreview(p);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="card space-y-4">
      <div className="flex items-center justify-between">
        <h3 className="text-lg font-semibold">{t("import.title")}</h3>
        <button type="button" className="btn-ghost" onClick={onClose}>{t("common.close")}</button>
      </div>
      {!preview ? (
        <>
          <p className="text-sm text-slate-600 dark:text-slate-300">{t("import.help")}</p>
          <textarea
            className="input h-36 font-mono text-sm"
            value={text}
            maxLength={1_000_000}
            placeholder={t("import.placeholder")}
            onChange={(e) => setText(e.target.value)}
            aria-label={t("import.pasteLabel")}
          />
          {error && <p className="err" role="alert">{error}</p>}
          <div className="flex flex-wrap gap-2">
            <button type="button" className="btn-primary" disabled={busy || !text.trim()} onClick={() => run(() => parseText(text))}>
              {t("import.check")}
            </button>
            <button type="button" className="btn-ghost" disabled={busy} onClick={() => run(pickFile)}>{t("import.pickCsv")}</button>
            <button
              type="button"
              className="btn-ghost"
              onClick={() => api.saveCsvTemplate().catch((e) => setError(errorMessage(e)))}
            >
              {t("import.template")}
            </button>
          </div>
        </>
      ) : (
        <>
          <p>{t("import.summary", { ok: preview.valid.length, bad: preview.errors.length })}</p>
          {preview.errors.length > 0 && (
            <div className="max-h-48 overflow-auto rounded-lg bg-red-50 p-3 text-sm text-red-900 dark:bg-red-950 dark:text-red-100" role="alert">
              <p className="mb-2 font-medium">{t("import.badRows")}</p>
              <ul className="space-y-1">
                {preview.errors.map((e) => (
                  <li key={e.row}>
                    {t("import.row", { row: e.row })}: {e.messages.join(" ")}
                  </li>
                ))}
              </ul>
            </div>
          )}
          {preview.valid.length > 0 && (
            <ul className="max-h-48 overflow-auto text-sm">
              {preview.valid.map((v) => (
                <li key={v.name} className="flex justify-between border-b border-slate-200 py-1 dark:border-slate-700">
                  <span className="truncate">{v.name}</span>
                  <span>{formatPaise(v.pricePaise)}</span>
                </li>
              ))}
            </ul>
          )}
          {error && <p className="err" role="alert">{error}</p>}
          <div className="flex gap-2">
            <button type="button" className="btn-ghost" onClick={() => setPreview(null)}>{t("setup.back")}</button>
            <button
              type="button"
              className="btn-primary flex-1"
              disabled={busy || preview.valid.length === 0}
              onClick={async () => {
                setBusy(true);
                try {
                  await onAccept(preview);
                } catch (e) {
                  setError(errorMessage(e));
                } finally {
                  setBusy(false);
                }
              }}
            >
              {t("import.add", { count: preview.valid.length })}
            </button>
          </div>
        </>
      )}
    </div>
  );
}
