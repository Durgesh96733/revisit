import { useCallback, useEffect, useState } from "react";
import { api, errorMessage, isApiError, type AuditReport, type Role, type UserSummary } from "../api";
import { t } from "../i18n";

/** Runs `action`; if the backend says a fresh PIN is needed, asks for it and retries once. */
function useReauth() {
  const [pending, setPending] = useState<null | (() => Promise<void>)>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);

  const guard = useCallback(async (action: () => Promise<void>) => {
    try {
      await action();
    } catch (e) {
      if (isApiError(e) && e.code === "reauth_required") setPending(() => action);
      else throw e;
    }
  }, []);

  const dialog = pending && (
    <div className="fixed inset-0 z-10 grid place-items-center bg-black/40" role="dialog" aria-modal="true">
      <form
        className="card w-96 space-y-3"
        onSubmit={async (e) => {
          e.preventDefault();
          try {
            await api.reauth(pin);
            setPin("");
            const a = pending;
            setPending(null);
            setError(null);
            await a();
          } catch (err) {
            setPin("");
            setError(errorMessage(err));
          }
        }}
      >
        <h2 className="text-lg font-semibold">{t("reauth.title")}</h2>
        <p>{t("reauth.intro")}</p>
        <input className="input" type="password" value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} autoFocus />
        {error && <p className="err" role="alert">{error}</p>}
        <div className="flex gap-2">
          <button type="button" className="btn-ghost" onClick={() => { setPending(null); setPin(""); setError(null); }}>{t("common.cancel")}</button>
          <button className="btn-primary flex-1">{t("reauth.ok")}</button>
        </div>
      </form>
    </div>
  );
  return { guard, dialog };
}

export function Settings({ idleSecs, onChanged }: { idleSecs: number; onChanged: () => void }) {
  const { guard, dialog } = useReauth();
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>("staff");
  const [pin, setPin] = useState("");
  const [idleMin, setIdleMin] = useState(Math.round(idleSecs / 60));
  const [note, setNote] = useState<string | null>(null);
  const [audit, setAudit] = useState<AuditReport | null>(null);

  const run = (fn: () => Promise<void>) => {
    setError(null);
    setNote(null);
    guard(fn).catch((e) => setError(errorMessage(e)));
  };
  const load = () => run(async () => setUsers(await api.listUsers()));
  useEffect(load, []); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="space-y-6">
      {dialog}
      {error && <p className="err" role="alert">{error}</p>}
      {note && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{note}</p>}

      <section className="card space-y-4">
        <h2 className="text-xl font-semibold">{t("users.title")}</h2>
        <table className="w-full text-left">
          <tbody>
            {users.map((u) => (
              <tr key={u.id} className="border-t border-slate-200 dark:border-slate-700">
                <td className="py-2">{u.name} {!u.active && <span className="text-sm text-slate-500">({t("users.inactive")})</span>}</td>
                <td>{t(`role.${u.role}`)}</td>
                <td className="text-right">
                  {u.role !== "owner" && (
                    <button className="btn-ghost" onClick={() => run(async () => { await api.setUserActive(u.id, !u.active); setUsers(await api.listUsers()); })}>
                      {u.active ? t("users.deactivate") : t("users.activate")}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <form
          className="grid grid-cols-1 gap-3 sm:grid-cols-4"
          onSubmit={(e) => {
            e.preventDefault();
            run(async () => {
              await api.createUser(name, role, pin);
              setName("");
              setPin("");
              setUsers(await api.listUsers());
            });
          }}
        >
          <input className="input" placeholder={t("users.name")} value={name} maxLength={60} onChange={(e) => setName(e.target.value)} required />
          <select className="input" value={role} onChange={(e) => setRole(e.target.value as Role)} aria-label={t("users.role")}>
            <option value="staff">{t("role.staff")}</option>
            <option value="manager">{t("role.manager")}</option>
          </select>
          <input className="input" type="password" placeholder={role === "staff" ? t("users.pinStaff") : t("users.pinManager")} value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} required autoComplete="new-password" />
          <button className="btn-primary">{t("users.add")}</button>
        </form>
      </section>

      <section className="card space-y-4">
        <h2 className="text-xl font-semibold">{t("security.title")}</h2>
        <form
          className="flex items-end gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            run(async () => { await api.setIdleTimeout(idleMin * 60); setNote(t("security.saved")); onChanged(); });
          }}
        >
          <label className="block">
            {t("security.idle")}
            <input className="input mt-1 w-32" type="number" min={1} max={60} value={idleMin} onChange={(e) => setIdleMin(Number(e.target.value))} />
          </label>
          <button className="btn-primary">{t("security.save")}</button>
        </form>
        <button className="btn-ghost" onClick={() => run(async () => setAudit(await api.verifyAuditLog()))}>{t("security.verify")}</button>
        {audit && (
          <p className={audit.ok ? "text-emerald-700" : "err"}>
            {audit.ok
              ? t("security.verifyOk", { count: audit.entries_checked })
              : t("security.verifyBad", { at: audit.broken_at ?? "?", reason: audit.reason ?? "" })}
          </p>
        )}
      </section>
    </div>
  );
}
