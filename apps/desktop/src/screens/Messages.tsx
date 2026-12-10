import { useCallback, useEffect, useState } from "react";
import { api, errorMessage, type QueueItem, type QueueView } from "../api";
import { t } from "../i18n";

const KIND = {
  winback: "msg.kindWinback",
  birthday: "msg.kindBirthday",
  anniversary: "msg.kindAnniversary",
  report: "msg.kindReport",
  renewal: "msg.kindRenewal",
  appointment: "msg.kindAppointment",
  followup: "msg.kindFollowup",
  alteration: "msg.kindAlteration",
} as const;

/** Today's WhatsApp messages. Assisted mode: one Send button per message,
 * which opens WhatsApp with the text ready; then "Did you send it?". */
export function Messages({ canSendAll }: { canSendAll: boolean }) {
  const [q, setQ] = useState<QueueView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [asking, setAsking] = useState<QueueItem | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    api.messagesQueue().then(setQ, (e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  async function send(m: QueueItem) {
    setError(null);
    try {
      await api.messageOpen(m.id);
      setAsking(m);
    } catch (e) {
      setError(errorMessage(e));
      load();
    }
  }

  async function confirm(sent: boolean) {
    if (!asking) return;
    try {
      await api.messageMark(asking.id, sent);
    } catch (e) {
      setError(errorMessage(e));
    }
    setAsking(null);
    load();
  }

  async function sendAll() {
    setBusy(true);
    setError(null);
    try {
      const r = await api.messagesSendDue();
      setNote(t("msg.cloudResult", { sent: r.sent, failed: r.failed, later: r.retryLater }) + (r.stopped ? " " + r.stopped : ""));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      load();
    }
  }

  if (!q) return error ? <p className="err">{error}</p> : null;
  const open = q.items.filter((i) => i.status === "queued" || i.status === "opened");
  const done = q.items.filter((i) => !(i.status === "queued" || i.status === "opened"));
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <h1 className="text-xl font-semibold">{t("msg.title")}</h1>
        <span className="text-sm text-slate-500">{t("msg.sentOfCap", { sent: q.sentToday, cap: q.dailyCap })}</span>
        {q.mode === "automatic" && canSendAll && (
          <button className="btn-primary" disabled={busy || open.length === 0 || q.quietNow} onClick={sendAll}>
            {busy ? t("msg.sending") : t("msg.sendAll", { n: open.length })}
          </button>
        )}
      </div>
      {q.quietMessage && <p className="rounded-lg bg-slate-100 px-3 py-2 dark:bg-slate-700">{q.quietMessage}</p>}
      {q.cloudPaused && <p className="err" role="alert">{q.cloudPaused}</p>}
      {q.plan.capped && <p className="text-sm text-amber-700">{t("msg.capped", { cap: q.dailyCap })}</p>}
      {note && <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{note}</p>}
      {error && <p className="err" role="alert">{error}</p>}

      {open.length === 0 && <p className="card text-slate-500">{t("msg.none")}</p>}
      <ul className="space-y-2">
        {open.map((m) => (
          <li key={m.id} className="card flex flex-wrap items-start gap-3">
            <div className="min-w-0 flex-1">
              <div className="font-semibold">
                {m.name} <span className="font-normal text-slate-500">· {m.phone}</span>
              </div>
              <div className="text-sm text-slate-500">{t(KIND[m.kind])}</div>
              <p className="mt-1 whitespace-pre-line text-sm">{m.body}</p>
              {m.error && <p className="text-sm text-amber-700">{m.error}</p>}
            </div>
            {q.mode === "assisted" ? (
              <div className="flex flex-col gap-2">
                <button className="btn-primary" disabled={q.quietNow} onClick={() => send(m)}>
                  {m.status === "opened" ? t("msg.sendAgain") : t("msg.send")}
                </button>
                {m.status === "opened" && (
                  <button className="btn-ghost" onClick={() => setAsking(m)}>{t("msg.markSent")}</button>
                )}
                <button className="text-sm text-slate-500 underline" onClick={() => api.messageMark(m.id, false).then(load, (e) => setError(errorMessage(e)))}>
                  {t("msg.skip")}
                </button>
              </div>
            ) : (
              <span className="text-sm text-slate-500">{t("msg.waiting")}</span>
            )}
          </li>
        ))}
      </ul>

      {done.length > 0 && (
        <details className="card">
          <summary className="cursor-pointer font-semibold">{t("msg.doneToday", { n: done.length })}</summary>
          <ul className="mt-2 divide-y divide-slate-200 text-sm dark:divide-slate-700">
            {done.map((m) => (
              <li key={m.id} className="flex justify-between gap-2 py-1">
                <span>{m.name} · {t(KIND[m.kind])}</span>
                <span className={m.status === "failed" ? "text-red-700" : "text-slate-500"}>
                  {t(`msg.status.${m.status}`)}{m.error && m.status === "failed" ? ` — ${m.error}` : ""}
                </span>
              </li>
            ))}
          </ul>
        </details>
      )}

      {asking && (
        <div className="fixed inset-0 z-10 grid place-items-center bg-black/40" role="dialog" aria-modal="true">
          <div className="card w-96 space-y-3">
            <h2 className="text-lg font-semibold">{t("msg.didYouSend", { name: asking.name })}</h2>
            <p className="text-sm text-slate-500">{t("msg.didYouSendHint")}</p>
            <div className="flex gap-2">
              <button className="btn-primary flex-1" autoFocus onClick={() => confirm(true)}>{t("msg.yesSent")}</button>
              <button className="btn-ghost" onClick={() => confirm(false)}>{t("msg.notSent")}</button>
            </div>
            <button className="text-sm underline" onClick={() => setAsking(null)}>{t("msg.later")}</button>
          </div>
        </div>
      )}
    </div>
  );
}
