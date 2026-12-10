import { useState } from "react";
import { api, errorMessage, type OwnerSetupChallenge } from "../api";
import { t } from "../i18n";

/** Wizard step 5 ("Secure it"): owner PIN + Recovery Key confirmation.
 * Phase 2 places this after steps 1–4; nothing is saved until Finish. */
export function OwnerSetup({ onDone, onBack }: { onDone: () => void; onBack: () => void }) {
  const [name, setName] = useState("");
  const [pin, setPin] = useState("");
  const [pin2, setPin2] = useState("");
  const [challenge, setChallenge] = useState<OwnerSetupChallenge | null>(null);
  const [written, setWritten] = useState(false);
  const [group, setGroup] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function begin(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    if (pin !== pin2) return setError(t("setup.pinMismatch"));
    setBusy(true);
    try {
      setChallenge(await api.beginOwnerSetup(name, pin));
      setPin("");
      setPin2("");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function finish(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await api.completeOwnerSetup(group);
      setChallenge(null);
      onDone();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function back() {
    await api.cancelOwnerSetup();
    setChallenge(null);
    setWritten(false);
    setGroup("");
  }

  return (
    <div className="mx-auto max-w-xl">
      <h1 className="mb-4 text-2xl font-semibold">{t("setup.title")}</h1>
      {error && <p className="err mb-4" role="alert">{error}</p>}

      {!challenge ? (
        <form className="card space-y-4" onSubmit={begin}>
          <p>{t("setup.intro")}</p>
          <label className="block">
            {t("setup.name")}
            <input className="input mt-1" value={name} maxLength={60} onChange={(e) => setName(e.target.value)} required autoFocus />
          </label>
          <label className="block">
            {t("setup.pin")}
            <input className="input mt-1" type="password" value={pin} maxLength={128} onChange={(e) => setPin(e.target.value)} required autoComplete="new-password" />
            <span className="text-sm text-slate-500">{t("setup.pinHint")}</span>
          </label>
          <label className="block">
            {t("setup.pinConfirm")}
            <input className="input mt-1" type="password" value={pin2} maxLength={128} onChange={(e) => setPin2(e.target.value)} required autoComplete="new-password" />
          </label>
          <div className="flex gap-2">
            <button type="button" className="btn-ghost" onClick={onBack}>{t("setup.back")}</button>
            <button className="btn-primary flex-1" disabled={busy}>{busy ? t("common.working") : t("setup.next")}</button>
          </div>
        </form>
      ) : (
        <form className="card space-y-4" onSubmit={finish}>
          {!written && (<div className="print-area">
            <h2 className="text-lg font-semibold">{t("setup.rkTitle")}</h2>
            <p className="my-3 select-all rounded-lg bg-slate-100 p-4 text-center font-mono text-2xl tracking-wider dark:bg-slate-900" data-testid="recovery-key">
              {challenge.recovery_key}
            </p>
            <p className="text-sm">{t("setup.rkExplain")}</p>
          </div>)}
          {!written && (
            <div className="flex gap-2">
              <button type="button" className="btn-ghost" onClick={() => window.print()}>{t("setup.rkPrint")}</button>
            </div>
          )}
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={written} onChange={(e) => setWritten(e.target.checked)} />
            {t("setup.rkWritten")}
          </label>
          {written && (
            <label className="block">
              {t("setup.rkConfirm", { group: challenge.confirm_group })}
              <input className="input mt-1 font-mono uppercase" value={group} maxLength={9} onChange={(e) => setGroup(e.target.value)} required autoFocus autoComplete="off" />
            </label>
          )}
          <div className="flex gap-2">
            <button type="button" className="btn-ghost" onClick={back}>{t("setup.back")}</button>
            <button className="btn-primary flex-1" disabled={!written || busy}>{busy ? t("common.working") : t("setup.finish")}</button>
          </div>
        </form>
      )}
    </div>
  );
}
