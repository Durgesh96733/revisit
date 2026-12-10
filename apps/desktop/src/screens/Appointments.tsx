import { useCallback, useEffect, useState } from "react";
import { api, errorMessage, type Appointment, type CustomerSummary, type Item } from "../api";
import { t } from "../i18n";
import { todayIso } from "./Bills";

/** Salon appointment book: one day at a time. */
export function Appointments() {
  const [date, setDate] = useState(todayIso());
  const [list, setList] = useState<Appointment[]>([]);
  const [services, setServices] = useState<Item[]>([]);
  const [staff, setStaff] = useState<[number, string][]>([]);
  const [phone, setPhone] = useState("");
  const [cust, setCust] = useState<CustomerSummary | null>(null);
  const [itemId, setItemId] = useState<number | null>(null);
  const [staffId, setStaffId] = useState<number | null>(null);
  const [time, setTime] = useState("10:00");
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    api.appointmentsForDay(date).then(setList, (e) => setError(errorMessage(e)));
  }, [date]);
  useEffect(load, [load]);
  useEffect(() => {
    api.catalogList(false).then((i) => setServices(i.filter((x) => x.type === "service")), () => {});
    api.staffForBilling().then(setStaff, () => {});
  }, []);
  useEffect(() => {
    const digits = phone.replace(/\D/g, "");
    if (digits.length < 10) return setCust(null);
    api.customerLookup(digits.slice(-10)).then(setCust, () => setCust(null));
  }, [phone]);

  const setStatus = (id: number, s: Appointment["status"]) =>
    api.appointmentSetStatus(id, s).then(load, (e) => setError(errorMessage(e)));

  return (
    <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_22rem]">
      <section className="card space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-xl font-semibold">{t("appt.title")}</h1>
          <input type="date" className="input w-auto" aria-label={t("bills.date")} value={date} onChange={(e) => e.target.value && setDate(e.target.value)} />
        </div>
        {error && <p className="err" role="alert">{error}</p>}
        <ul className="divide-y divide-slate-200 dark:divide-slate-700">
          {list.map((a) => (
            <li key={a.id} className={`flex flex-wrap items-center gap-3 py-2 ${a.status === "cancelled" ? "opacity-50" : ""}`}>
              <span className="w-20 font-semibold">{a.time}</span>
              <span className="flex-1">
                {a.customerName} <span className="text-sm text-slate-500">· {a.itemName ?? t("appt.anyService")} · {a.durationMin} min{a.staffName ? ` · ${a.staffName}` : ""}</span>
              </span>
              {a.status === "booked" ? (
                <span className="flex gap-2 text-sm">
                  <button className="underline" onClick={() => setStatus(a.id, "done")}>{t("appt.done")}</button>
                  <button className="underline" onClick={() => setStatus(a.id, "no_show")}>{t("appt.noShow")}</button>
                  <button className="text-red-700 underline" onClick={() => setStatus(a.id, "cancelled")}>{t("appt.cancel")}</button>
                </span>
              ) : (
                <span className="text-sm text-slate-500">{t(`appt.status.${a.status}`)}</span>
              )}
            </li>
          ))}
          {list.length === 0 && <li className="py-6 text-center text-slate-500">{t("appt.none")}</li>}
        </ul>
      </section>
      <form
        className="card space-y-2 self-start"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!cust) return setError(t("appt.needCustomer"));
          const [h, m] = time.split(":").map(Number);
          try {
            await api.appointmentBook({ customerId: cust.id, itemId, staffId, date, startMin: (h ?? 0) * 60 + (m ?? 0), durationMin: null });
            setPhone("");
            setError(null);
            load();
          } catch (err) {
            setError(errorMessage(err));
          }
        }}
      >
        <h2 className="font-semibold">{t("appt.book")}</h2>
        <label className="block text-sm">{t("bill.mobileHint")}<input className="input" inputMode="tel" maxLength={16} value={phone} onChange={(e) => setPhone(e.target.value)} /></label>
        {cust ? <p className="text-sm">{cust.name}</p> : phone.replace(/\D/g, "").length >= 10 && <p className="text-sm text-amber-700">{t("appt.notFound")}</p>}
        <label className="block text-sm">{t("appt.service")}
          <select className="input" value={itemId ?? ""} onChange={(e) => setItemId(e.target.value ? Number(e.target.value) : null)}>
            <option value="">{t("appt.anyService")}</option>
            {services.map((s) => <option key={s.id} value={s.id}>{s.name}{s.durationMin ? ` (${s.durationMin} min)` : ""}</option>)}
          </select>
        </label>
        <label className="block text-sm">{t("bill.servedBy")}
          <select className="input" value={staffId ?? ""} onChange={(e) => setStaffId(e.target.value ? Number(e.target.value) : null)}>
            <option value="">{t("appt.anyone")}</option>
            {staff.map(([id, n]) => <option key={id} value={id}>{n}</option>)}
          </select>
        </label>
        <label className="block text-sm">{t("appt.time")}<input className="input" type="time" step={900} value={time} onChange={(e) => setTime(e.target.value)} /></label>
        <button className="btn-primary w-full" disabled={!cust}>{t("appt.bookBtn")}</button>
        <p className="text-xs text-slate-500">{t("appt.reminderHint")}</p>
      </form>
    </div>
  );
}
