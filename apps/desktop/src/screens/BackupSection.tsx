import { useEffect, useState } from "react";
import { api, type BackupStatus, type UpdateInfo } from "../api";
import { t } from "../i18n";
import { RestoreFlow } from "../components/Restore";

const when = (unix: number) => {
  const d = new Date(unix * 1000);
  return d.toLocaleString("en-IN", { day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit" });
};

/** Settings → Backups & updates (owner, PIN). */
export function BackupSection({ run, onRestored, note }: {
  run: (fn: () => Promise<void>) => void;
  onRestored: () => void;
  note: (msg: string) => void;
}) {
  const [s, setS] = useState<BackupStatus | null>(null);
  const [years, setYears] = useState(8);
  const [restoring, setRestoring] = useState(false);
  const [upd, setUpd] = useState<UpdateInfo | null>(null);
  const [installing, setInstalling] = useState(false);
  useEffect(() => {
    api.backupStatus().then((b) => { setS(b); setYears(b.retentionYears); }, () => {});
  }, []);
  if (!s) return null;

  return (
    <section className="card space-y-4">
      <h2 className="text-xl font-semibold">{t("backup.title")}</h2>
      <p className="text-sm text-slate-600 dark:text-slate-300">{t("backup.intro")}</p>
      <div className="rounded-lg bg-slate-50 p-3 text-sm dark:bg-slate-800">
        <div>{s.folder ? t("backup.folder", { folder: s.folder }) : t("backup.noFolder")}</div>
        <div className={s.overdue ? "text-amber-800" : ""}>
          {s.lastOkAt ? t("backup.last", { when: when(s.lastOkAt) }) : t("backup.never")}
        </div>
        {s.lastError && <div className="text-red-700">{s.lastError}</div>}
      </div>
      <div className="flex flex-wrap gap-2">
        <button className="btn-ghost" onClick={() => run(async () => { const r = await api.backupChooseFolder(); if (r) setS(r); })}>
          {s.folder ? t("backup.changeFolder") : t("backup.chooseFolder")}
        </button>
        <button className="btn-primary" disabled={!s.folder} onClick={() => run(async () => { const name = await api.backupNow(); setS(await api.backupStatus()); note(t("backup.saved", { name })); })}>
          {t("backup.now")}
        </button>
        <button className="btn-ghost" onClick={() => setRestoring(true)}>{t("restore.fromBackup")}</button>
      </div>
      <p className="text-xs text-slate-500">{t("backup.keyHint")}</p>
      {restoring && (
        <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-700">
          <RestoreFlow replacing onCancel={() => setRestoring(false)} onDone={() => { setRestoring(false); onRestored(); }} />
        </div>
      )}
      <label className="flex flex-wrap items-center gap-2 text-sm">
        {t("backup.retention")}
        <input className="input w-20" type="number" min={6} max={20} value={years} onChange={(e) => setYears(Number(e.target.value))} />
        <button className="btn-ghost" onClick={() => run(async () => { setS(await api.backupSetRetention(years)); note(t("backup.retentionSaved")); })}>{t("security.save")}</button>
      </label>
      <p className="text-xs text-slate-500">{t("backup.retentionHint")}</p>

      <h3 className="pt-2 font-semibold">{t("update.title")}</h3>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <button className="btn-ghost" onClick={() => run(async () => setUpd(await api.updateCheck()))}>{t("update.check")}</button>
        {upd && !upd.enabled && <span>{t("update.notSetUp", { version: upd.current })}</span>}
        {upd?.enabled && !upd.available && <span>{t("update.latest", { version: upd.current })}</span>}
      </div>
      {upd?.available && (
        <div className="space-y-2 rounded-lg bg-sky-50 p-3 text-sm text-sky-900">
          <div className="font-medium">{t("update.available", { version: upd.available, current: upd.current })}</div>
          <p>{t("update.installHint")}</p>
          <button
            className="btn-primary"
            disabled={installing}
            onClick={() => { setInstalling(true); run(async () => { try { await api.updateInstall(); } finally { setInstalling(false); } }); }}
          >
            {installing ? t("update.installing") : t("update.install")}
          </button>
        </div>
      )}
    </section>
  );
}
