import { useCallback, useEffect, useState } from "react";
import { formatPaise } from "@revisit/core";
import {
  api,
  errorMessage,
  fieldErrors,
  isApiError,
  type CustomerEdit,
  type CustomerFilter,
  type CustomerProfile,
  type CustomerRow,
  type CustomerStatus,
  type DuplicatePair,
  type Membership,
  type Role,
} from "../api";
import { t } from "../i18n";
import { useReauth } from "../components/Reauth";

const FILTERS: CustomerFilter[] = ["all", "regular", "atRisk", "overdue", "lapsed", "birthdays", "noConsent"];
const STATUS_STYLE: Record<CustomerStatus, string> = {
  new: "bg-sky-100 text-sky-800",
  active: "bg-emerald-100 text-emerald-800",
  atRisk: "bg-amber-100 text-amber-800",
  overdue: "bg-orange-100 text-orange-900",
  lapsed: "bg-slate-200 text-slate-700",
};

export function StatusBadge({ s }: { s: CustomerStatus }) {
  return <span className={`rounded px-1.5 py-0.5 text-xs ${STATUS_STYLE[s]}`}>{t(`status.${s}`)}</span>;
}

const fmtDate = (iso: string | null) => (iso ? iso.split("-").reverse().join("/") : "—");

export function Customers({ role, initial, title }: { role: Role; initial?: number | null; title: string }) {
  const [filter, setFilter] = useState<CustomerFilter>("all");
  const [query, setQuery] = useState("");
  const [rows, setRows] = useState<CustomerRow[]>([]);
  const [open, setOpen] = useState<number | null>(initial ?? null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    api.customersList(filter, query).then(setRows, (e) => setError(errorMessage(e)));
  }, [filter, query]);
  useEffect(() => {
    const h = setTimeout(load, 150);
    return () => clearTimeout(h);
  }, [load]);

  return (
    <div className={`grid gap-4 ${open !== null ? "xl:grid-cols-[minmax(0,1fr)_28rem]" : ""}`}>
      <section className="card space-y-3">
        {role === "owner" && <Duplicates onMerged={load} />}
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-xl font-semibold">{title}</h1>
          <input className="input w-64" placeholder={t("cust.search")} aria-label={t("cust.search")} value={query} onChange={(e) => setQuery(e.target.value)} />
        </div>
        <div className="flex flex-wrap gap-2" role="tablist">
          {FILTERS.map((f) => (
            <button key={f} role="tab" aria-selected={filter === f} className={filter === f ? "btn-primary" : "btn-ghost"} onClick={() => setFilter(f)}>
              {t(`cust.filter.${f}`)}
            </button>
          ))}
        </div>
        {error && <p className="err">{error}</p>}
        <table className="w-full text-left [&_td]:px-2 [&_th]:px-2">
          <thead className="text-sm text-slate-500">
            <tr>
              <th>{t("cust.name")}</th>
              <th>{t("cust.status")}</th>
              <th className="text-right">{t("cust.visits")}</th>
              <th>{t("cust.last")}</th>
              {rows.some((r) => r.totalSpendPaise !== null) && <th className="text-right">{t("cust.spend")}</th>}
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id} className={`cursor-pointer border-t border-slate-200 dark:border-slate-700 ${open === r.id ? "bg-slate-100 dark:bg-slate-700" : ""}`} onClick={() => setOpen(r.id)}>
                <td className="py-2">
                  <button className="text-left underline" onClick={() => setOpen(r.id)}>{r.name}</button>
                  <div className="text-xs text-slate-500">
                    {r.phone}
                    {!r.consent && <span> · {r.optedOut ? t("cust.optedOut") : t("cust.noConsent")}</span>}
                    {r.birthdayThisWeek && <span> · 🎂</span>}
                  </div>
                </td>
                <td><StatusBadge s={r.status} />{r.regular && <span className="ml-1 text-xs text-slate-500">{t("cust.regular")}</span>}</td>
                <td className="text-right">{r.visits}</td>
                <td>{fmtDate(r.lastVisit)}</td>
                {r.totalSpendPaise !== null && <td className="text-right">{formatPaise(r.totalSpendPaise)}</td>}
              </tr>
            ))}
            {rows.length === 0 && <tr><td colSpan={5} className="py-6 text-center text-slate-500">{t("cust.none")}</td></tr>}
          </tbody>
        </table>
      </section>
      {open !== null && <Profile key={open} id={open} role={role} onChanged={load} onClose={() => setOpen(null)} />}
    </div>
  );
}

function Profile({ id, role, onChanged, onClose }: { id: number; role: Role; onChanged: () => void; onClose: () => void }) {
  const [p, setP] = useState<CustomerProfile | null>(null);
  const [edit, setEdit] = useState<CustomerEdit | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [consentText, setConsentText] = useState("");
  const [askConsent, setAskConsent] = useState(false);
  const [erasing, setErasing] = useState(false);
  const { guard, dialog } = useReauth();

  const load = useCallback(() => {
    api.customerProfile(id).then(setP, (e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(load, [load]);
  useEffect(() => { api.consentText().then(setConsentText, () => {}); }, []);

  const run = async (f: () => Promise<void>) => {
    setError(null);
    try {
      await f();
      load();
      onChanged();
    } catch (e) {
      setErrors(fieldErrors(e));
      setError(isApiError(e) && e.fields ? null : errorMessage(e));
    }
  };

  if (!p) return error ? <p className="err">{error}</p> : null;
  const m = p.metrics;
  const num = (v: string) => (v.trim() === "" ? null : Number(v));
  return (
    <section className="card space-y-3 self-start">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-lg font-semibold">{p.name}</h2>
          <div className="text-sm text-slate-500">{p.phone}</div>
        </div>
        <button className="btn-ghost" aria-label={t("cust.close")} onClick={onClose}>✕</button>
      </div>
      <div className="flex flex-wrap gap-2 text-sm">
        <StatusBadge s={m.status} />
        <span>{t("cust.visitsN", { n: m.visitCount })}</span>
        {m.medianGapDays !== null && <span>· {t("cust.usualGap", { days: m.medianGapDays })}</span>}
        {m.expectedNext && <span>· {t("cust.expected", { date: fmtDate(m.expectedNext) })}</span>}
        {p.totalSpendPaise !== null && <span>· {t("cust.spentTotal", { amount: formatPaise(p.totalSpendPaise) })}</span>}
      </div>

      <div className="rounded-lg bg-slate-100 px-3 py-2 text-sm dark:bg-slate-700">
        {p.consent ? (
          <div className="flex items-center justify-between gap-2">
            <span>{t("cust.consentYes")}</span>
            <button className="text-red-700 underline" onClick={() => run(() => api.customerSetConsent(id, false))}>{t("cust.optOut")}</button>
          </div>
        ) : askConsent ? (
          <div className="space-y-2">
            <p>{t("cust.readOut")} “{consentText}”</p>
            <div className="flex gap-2">
              <button className="btn-primary" onClick={() => run(async () => { await api.customerSetConsent(id, true); setAskConsent(false); })}>{t("cust.agreed")}</button>
              <button className="btn-ghost" onClick={() => setAskConsent(false)}>{t("approve.cancel")}</button>
            </div>
          </div>
        ) : (
          <div className="flex items-center justify-between gap-2">
            <span>{p.optedOut ? t("cust.optedOutLong") : t("cust.consentNo")}</span>
            <button className="underline" onClick={() => setAskConsent(true)}>{t("cust.giveConsent")}</button>
          </div>
        )}
      </div>

      {edit ? (
        <form
          className="space-y-2"
          onSubmit={(e) => {
            e.preventDefault();
            run(async () => { await api.customerUpdate(id, edit); setEdit(null); });
          }}
        >
          <label className="block text-sm">{t("bill.name")}<input className="input" value={edit.name} onChange={(e) => setEdit({ ...edit, name: e.target.value })} /></label>
          {errors.name && <p className="text-sm text-red-700">{errors.name}</p>}
          <fieldset className="grid grid-cols-3 gap-2 text-sm">
            <legend>{t("cust.birthday")}</legend>
            <input className="input" inputMode="numeric" placeholder={t("cust.day")} aria-label={t("cust.day")} value={edit.dobDay ?? ""} onChange={(e) => setEdit({ ...edit, dobDay: num(e.target.value) })} />
            <input className="input" inputMode="numeric" placeholder={t("cust.month")} aria-label={t("cust.month")} value={edit.dobMonth ?? ""} onChange={(e) => setEdit({ ...edit, dobMonth: num(e.target.value) })} />
            <input className="input" inputMode="numeric" placeholder={t("cust.yearOptional")} aria-label={t("cust.yearOptional")} value={edit.dobYear ?? ""} onChange={(e) => setEdit({ ...edit, dobYear: num(e.target.value) })} />
          </fieldset>
          {errors.dob && <p className="text-sm text-red-700">{errors.dob}</p>}
          <fieldset className="grid grid-cols-3 gap-2 text-sm">
            <legend>{t("cust.anniversary")}</legend>
            <input className="input" inputMode="numeric" placeholder={t("cust.day")} aria-label={t("cust.day")} value={edit.anniversaryDay ?? ""} onChange={(e) => setEdit({ ...edit, anniversaryDay: num(e.target.value) })} />
            <input className="input" inputMode="numeric" placeholder={t("cust.month")} aria-label={t("cust.month")} value={edit.anniversaryMonth ?? ""} onChange={(e) => setEdit({ ...edit, anniversaryMonth: num(e.target.value) })} />
          </fieldset>
          {errors.anniversary && <p className="text-sm text-red-700">{errors.anniversary}</p>}
          <label className="block text-sm">{t("cust.notes")}<textarea className="input" rows={2} maxLength={500} value={edit.notes} onChange={(e) => setEdit({ ...edit, notes: e.target.value })} /></label>
          <div className="flex gap-2">
            <button className="btn-primary">{t("security.save")}</button>
            <button type="button" className="btn-ghost" onClick={() => setEdit(null)}>{t("approve.cancel")}</button>
          </div>
        </form>
      ) : (
        <div className="space-y-1 text-sm">
          {p.dobDay && p.dobMonth && <div>{t("cust.birthday")}: {p.dobDay}/{p.dobMonth}{p.dobYear ? `/${p.dobYear}` : ""}</div>}
          {p.anniversaryDay && p.anniversaryMonth && <div>{t("cust.anniversary")}: {p.anniversaryDay}/{p.anniversaryMonth}</div>}
          {p.notes && <div className="whitespace-pre-line text-slate-600 dark:text-slate-300">{p.notes}</div>}
          <button
            className="text-accent underline"
            onClick={() => setEdit({ name: p.name, dobDay: p.dobDay, dobMonth: p.dobMonth, dobYear: p.dobYear, anniversaryDay: p.anniversaryDay, anniversaryMonth: p.anniversaryMonth, notes: p.notes })}
          >
            {t("cust.edit")}
          </button>
        </div>
      )}
      {error && <p className="err" role="alert">{error}</p>}
      <Memberships customerId={id} canPause={role !== "staff"} />

      <details open>
        <summary className="cursor-pointer font-semibold">{t("cust.timeline")}</summary>
        <ul className="mt-1 text-sm">
          {p.timeline.map((v) => (
            <li key={v.date} className="flex justify-between border-b border-slate-100 py-1 dark:border-slate-700">
              <span>{fmtDate(v.date)}</span>
              <span className="text-slate-500">{v.source === "checkin" ? t("cust.checkin") : v.billNumber}</span>
              {v.totalPaise !== null && <span>{formatPaise(v.totalPaise)}</span>}
            </li>
          ))}
          {p.timeline.length === 0 && <li className="text-slate-500">{t("cust.noVisits")}</li>}
        </ul>
      </details>
      {p.offers.length > 0 && (
        <details>
          <summary className="cursor-pointer font-semibold">{t("cust.offers", { n: p.offers.length })}</summary>
          <ul className="mt-1 text-sm">
            {p.offers.map((o) => (
              <li key={o.code} className="py-1">{o.label} · {o.code} · {t(`offer.${o.state}`)} · {t("cust.validTill", { date: fmtDate(o.validTo) })}</li>
            ))}
          </ul>
        </details>
      )}
      {p.messages.length > 0 && (
        <details>
          <summary className="cursor-pointer font-semibold">{t("cust.messages", { n: p.messages.length })}</summary>
          <ul className="mt-1 text-sm">
            {p.messages.map((x, i) => (
              <li key={i} className="py-1">{fmtDate(x.dueOn)} · {t(`msg.kind.${x.kind}`)} · {t(`msg.status.${x.status}` as "msg.status.sent")}</li>
            ))}
          </ul>
        </details>
      )}
      <details>
        <summary className="cursor-pointer font-semibold">{t("cust.consentHistory")}</summary>
        <ul className="mt-1 text-sm">
          {p.consentHistory.map((c, i) => (
            <li key={i} className="py-1">
              {new Date(c.at * 1000).toLocaleDateString("en-IN")} · {c.consent ? t("cust.gave", { v: c.textVersion ?? "" }) : t(`cust.src.${c.source}` as "cust.src.opt_out")}
              {c.by && ` · ${c.by}`}
            </li>
          ))}
          {p.consentHistory.length === 0 && <li className="text-slate-500">{t("cust.noConsentRecords")}</li>}
        </ul>
      </details>

      {role === "owner" && <MergeInto id={id} name={p.name} guard={guard} onMerged={onChanged} />}
      {role === "owner" && (
        <div className="border-t border-slate-200 pt-3 dark:border-slate-700">
          {erasing ? (
            <div className="space-y-2">
              <p className="text-sm">{t("cust.eraseConfirm", { name: p.name })}</p>
              <div className="flex gap-2">
                <button className="btn-primary bg-red-700" onClick={() => run(() => guard(async () => { await api.customerErase(id); onChanged(); onClose(); }))}>{t("cust.eraseYes")}</button>
                <button className="btn-ghost" onClick={() => setErasing(false)}>{t("approve.cancel")}</button>
              </div>
            </div>
          ) : (
            <button className="text-sm text-red-700 underline" onClick={() => setErasing(true)}>{t("cust.erase")}</button>
          )}
        </div>
      )}
      {dialog}
    </section>
  );
}

/** Memberships and packages on the profile; managers can pause and resume. */
function Memberships({ customerId, canPause }: { customerId: number; canPause: boolean }) {
  const [list, setList] = useState<Membership[]>([]);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(() => {
    api.membershipsFor(customerId).then(setList, () => setList([]));
  }, [customerId]);
  useEffect(load, [load]);
  if (list.length === 0) return null;
  const d = (iso: string) => iso.split("-").reverse().join("/");
  return (
    <div className="space-y-1 rounded-lg bg-sky-50 px-3 py-2 text-sm text-sky-900 dark:bg-sky-950 dark:text-sky-100">
      <div className="font-semibold">{t("cust.memberships")}</div>
      {error && <p className="err" role="alert">{error}</p>}
      {list.map((m) => (
        <div key={m.id} className={`flex flex-wrap items-center gap-2 ${m.status === "cancelled" ? "opacity-50" : ""}`}>
          <span className="flex-1">
            {m.name} · {d(m.startOn)} – {d(m.endOn)}
            {m.sessionsLeft !== null && ` · ${t("bill.sessionsLeft", { n: m.sessionsLeft })}`}
            {m.status === "frozen" && ` · ${t("bill.memberPaused")}`}
            {m.status === "cancelled" && ` · ${t("cust.memberCancelled")}`}
          </span>
          {canPause && m.status !== "cancelled" && m.coversItemId === null && (
            <button
              className="underline"
              onClick={() => api.membershipFreeze(m.id, m.status === "active").then(() => { setError(null); load(); }, (e) => setError(errorMessage(e)))}
            >
              {m.status === "active" ? t("cust.pause") : t("cust.resume")}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

/** Owner: likely duplicates (same name, different numbers). Nothing is
 * merged without the owner choosing which record to keep. */
function Duplicates({ onMerged }: { onMerged: () => void }) {
  const [pairs, setPairs] = useState<DuplicatePair[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { guard, dialog } = useReauth();
  const load = () => guard(async () => setPairs(await api.customerDuplicates())).catch((e) => setError(errorMessage(e)));
  const merge = (keep: number, remove: number) =>
    guard(async () => { await api.customerMerge(keep, remove); setPairs(await api.customerDuplicates()); onMerged(); }).catch((e) => setError(errorMessage(e)));
  const who = (c: DuplicatePair["a"]) => `${c.name} · ${c.phone.replace("+91", "")} · ${t("cust.dupVisits", { n: c.visits })}`;
  return (
    <div className="text-sm">
      {dialog}
      {pairs === null ? (
        <button className="underline" onClick={load}>{t("cust.findDuplicates")}</button>
      ) : (
        <div className="space-y-2 rounded-lg bg-slate-50 p-3 dark:bg-slate-800">
          <div className="font-medium">{pairs.length ? t("cust.duplicatesFound", { n: pairs.length }) : t("cust.noDuplicates")}</div>
          {error && <p className="err">{error}</p>}
          {pairs.map((d) => (
            <div key={`${d.a.id}-${d.b.id}`} className="flex flex-wrap items-center gap-2 border-t border-slate-200 pt-2 dark:border-slate-700">
              <span className="flex-1">{who(d.a)}<br />{who(d.b)}</span>
              <button className="btn-ghost" onClick={() => merge(d.a.id, d.b.id)}>{t("cust.keep", { name: d.a.phone.slice(-4) })}</button>
              <button className="btn-ghost" onClick={() => merge(d.b.id, d.a.id)}>{t("cust.keep", { name: d.b.phone.slice(-4) })}</button>
            </div>
          ))}
          <p className="text-xs text-slate-500">{t("cust.mergeHint")}</p>
        </div>
      )}
    </div>
  );
}

/** Owner: merge another record (found by its mobile number) into this one. */
function MergeInto({ id, name, guard, onMerged }: { id: number; name: string; guard: (a: () => Promise<void>) => Promise<void>; onMerged: () => void }) {
  const [open, setOpen] = useState(false);
  const [phone, setPhone] = useState("");
  const [other, setOther] = useState<{ id: number; name: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const digits = phone.replace(/\D/g, "");
    if (digits.length < 10) return setOther(null);
    api.customerLookup(digits.slice(-10)).then((c) => setOther(c && c.id !== id ? { id: c.id, name: c.name } : null), () => setOther(null));
  }, [phone, id]);
  if (!open) return <button className="text-sm underline" onClick={() => setOpen(true)}>{t("cust.mergeOpen")}</button>;
  return (
    <div className="space-y-2 rounded-lg border border-slate-200 p-3 text-sm dark:border-slate-700">
      <label className="block">{t("cust.mergePhone")}
        <input className="input" inputMode="tel" maxLength={16} value={phone} onChange={(e) => setPhone(e.target.value)} />
      </label>
      {other && <p>{t("cust.mergeConfirm", { other: other.name, name })}</p>}
      {error && <p className="err">{error}</p>}
      <div className="flex gap-2">
        <button className="btn-primary" disabled={!other} onClick={() => other && guard(async () => { await api.customerMerge(id, other.id); setOpen(false); setPhone(""); onMerged(); }).catch((e) => setError(errorMessage(e)))}>
          {t("cust.mergeBtn")}
        </button>
        <button className="btn-ghost" onClick={() => setOpen(false)}>{t("approve.cancel")}</button>
      </div>
    </div>
  );
}
