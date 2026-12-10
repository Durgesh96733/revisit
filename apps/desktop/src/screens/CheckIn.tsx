import { useState } from "react";
import { api, errorMessage, type CustomerSummary } from "../api";
import { t } from "../i18n";

/** Gym front desk: check a member in by mobile number (counts as a visit). */
export function CheckIn() {
  const [phone, setPhone] = useState("");
  const [done, setDone] = useState<CustomerSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  return (
    <form
      className="card mx-auto max-w-md space-y-3"
      onSubmit={async (e) => {
        e.preventDefault();
        setError(null);
        try {
          setDone(await api.customerCheckin(phone));
          setPhone("");
        } catch (err) {
          setDone(null);
          setError(errorMessage(err));
        }
      }}
    >
      <h1 className="text-xl font-semibold">{t("checkin.title")}</h1>
      <input className="input text-lg" autoFocus inputMode="tel" maxLength={16} placeholder={t("bill.mobileHint")} aria-label={t("bill.mobileHint")} value={phone} onChange={(e) => setPhone(e.target.value)} />
      <button className="btn-primary w-full" disabled={phone.replace(/\D/g, "").length < 10}>{t("checkin.go")}</button>
      {done && (
        <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800" role="status">
          {t("checkin.ok", { name: done.name, n: done.pastVisits + (done.visitedToday ? 1 : 0) })}
        </p>
      )}
      {error && <p className="err" role="alert">{error}</p>}
    </form>
  );
}
