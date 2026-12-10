import { useCallback, useState } from "react";
import { api, errorMessage, isApiError } from "../api";
import { t } from "../i18n";

/** Runs `action`; if the backend says a fresh PIN is needed, asks for it and retries once. */
export function useReauth() {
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

