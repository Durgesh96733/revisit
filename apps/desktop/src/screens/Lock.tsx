import { useEffect, useState } from "react";
import { api, errorMessage, type LoginResult, type UserSummary } from "../api";
import { t } from "../i18n";

/** Lock screen / quick user switch. Names are rendered as text only. */
export function Lock({
  onSignedIn,
  onForgot,
  lastUserId,
}: {
  onSignedIn: (r: LoginResult) => void;
  onForgot: () => void;
  /** Pre-select whoever used the counter last, so unlocking is PIN + Enter. */
  lastUserId?: number | null;
}) {
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [selected, setSelected] = useState<number | null>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api.loginUsers().then((us) => {
      setUsers(us);
      const pick = us.find((u) => u.id === lastUserId) ?? (us.length === 1 ? us[0] : undefined);
      if (pick) setSelected(pick.id);
    }, (e) => setError(errorMessage(e)));
  }, [lastUserId]);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (selected === null) return;
    setBusy(true);
    setError(null);
    try {
      const r = await api.login(selected, pin);
      setPin("");
      onSignedIn(r);
    } catch (err) {
      setPin("");
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="mx-auto max-w-2xl p-8">
      <h1 className="mb-6 text-2xl font-semibold">{t("lock.title")}</h1>
      <ul className="mb-6 grid grid-cols-2 gap-3 sm:grid-cols-3">
        {users.map((u) => (
          <li key={u.id}>
            <button
              type="button"
              className={`card w-full text-left ${selected === u.id ? "ring-2 ring-accent" : ""}`}
              onClick={() => { setSelected(u.id); setError(null); setPin(""); }}
            >
              <span className="block truncate text-lg font-medium" data-testid="user-name">{u.name}</span>
              <span className="text-sm text-slate-500">{t(`role.${u.role}`)}</span>
            </button>
          </li>
        ))}
      </ul>
      {selected !== null && (
        <form className="card space-y-3" onSubmit={submit}>
          <label className="block">
            {t("lock.pinFor", { name: users.find((u) => u.id === selected)?.name ?? "" })}
            <input key={selected} className="input mt-1 text-xl tracking-widest" type="password" inputMode="numeric" value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} autoFocus autoComplete="current-password" />
          </label>
          {error && <p className="err" role="alert">{error}</p>}
          <button className="btn-primary w-full" disabled={busy || pin.length === 0}>{t("lock.signIn")}</button>
        </form>
      )}
      {selected === null && error && <p className="err" role="alert">{error}</p>}
      <button type="button" className="mt-6 text-sm text-slate-500 underline" onClick={onForgot}>{t("lock.forgot")}</button>
    </div>
  );
}

export function Recover({ onDone }: { onDone: (msg: string) => void }) {
  const [key, setKey] = useState("");
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api.resetOwnerSecret(key, pin);
      setKey("");
      setPin("");
      onDone(t("recover.done"));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="card mx-auto mt-8 max-w-xl space-y-4" onSubmit={submit}>
      <h1 className="text-2xl font-semibold">{t("recover.title")}</h1>
      <p>{t("recover.intro")}</p>
      <label className="block">
        {t("recover.key")}
        <input className="input mt-1 font-mono uppercase" value={key} maxLength={40} onChange={(e) => setKey(e.target.value)} autoComplete="off" required />
      </label>
      <label className="block">
        {t("recover.newPin")}
        <input className="input mt-1" type="password" value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} autoComplete="new-password" required />
      </label>
      {error && <p className="err" role="alert">{error}</p>}
      <div className="flex gap-2">
        <button type="button" className="btn-ghost" onClick={() => onDone("")}>{t("common.cancel")}</button>
        <button className="btn-primary flex-1" disabled={busy}>{t("recover.submit")}</button>
      </div>
    </form>
  );
}
