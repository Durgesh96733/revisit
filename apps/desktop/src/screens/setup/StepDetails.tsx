import { useState } from "react";
import {
  api,
  errorMessage,
  fieldErrors,
  type BillingSettings,
  type BusinessDetails,
  type GstMeta,
  type MessagingSettings,
  type PaymentMode,
} from "../../api";
import { Err } from "../../catalog/ItemFields";
import { t } from "../../i18n";

function Nav({ busy, onBack, onNext, nextLabel }: { busy: boolean; onBack: () => void; onNext?: () => void; nextLabel?: string }) {
  return (
    <div className="flex justify-between">
      <button type="button" className="btn-ghost" onClick={onBack}>{t("setup.back")}</button>
      <button type={onNext ? "button" : "submit"} className="btn-primary" disabled={busy} onClick={onNext}>
        {busy ? t("common.working") : nextLabel ?? t("setup.next")}
      </button>
    </div>
  );
}

function useSave<T>(save: (v: T) => Promise<unknown>, onNext: () => void) {
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (v: T) => {
    setBusy(true);
    setFormError(null);
    try {
      await save(v);
      setErrors({});
      onNext();
    } catch (e) {
      setErrors(fieldErrors(e));
      setFormError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return { errors, formError, busy, submit };
}

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

// ------------------------------------------------------------------ step 2

export function StepBusiness({
  gst,
  value,
  onChange,
  logo,
  setLogo,
  onBack,
  onNext,
}: {
  gst: GstMeta;
  value: BusinessDetails;
  onChange: (b: BusinessDetails) => void;
  logo: string | null;
  setLogo: (l: string | null) => void;
  onBack: () => void;
  onNext: () => void;
}) {
  const { errors, formError, busy, submit } = useSave(api.setupSaveBusiness, onNext);
  const [logoError, setLogoError] = useState<string | null>(null);
  const b = value;
  const set = <K extends keyof BusinessDetails>(k: K, v: BusinessDetails[K]) => onChange({ ...b, [k]: v });
  const registered = b.gstStatus !== "unregistered";

  return (
    <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); submit(b); }}>
      <h1 className="text-2xl font-semibold">{t("setup.business.title")}</h1>
      <div className="card grid grid-cols-1 gap-4 md:grid-cols-2">
        <label className="block">
          {t("setup.business.name")}
          <input className="input mt-1" value={b.name} maxLength={80} onChange={(e) => set("name", e.target.value)} autoFocus />
          <Err msg={errors.name} />
        </label>
        <label className="block">
          {t("setup.business.phone")}
          <input className="input mt-1" inputMode="tel" value={b.phone} maxLength={20} onChange={(e) => set("phone", e.target.value)} />
          <Err msg={errors.phone} />
        </label>
        <label className="block md:col-span-2">
          {t("setup.business.address")}
          <textarea className="input mt-1 h-20" value={b.address} maxLength={300} onChange={(e) => set("address", e.target.value)} />
          <Err msg={errors.address} />
        </label>
        <label className="block">
          {t("setup.business.state")}
          <select className="input mt-1" value={b.stateCode} onChange={(e) => set("stateCode", e.target.value)}>
            <option value="">{t("setup.business.chooseState")}</option>
            {gst.states.map((s) => (
              <option key={s.code} value={s.code}>{s.name}</option>
            ))}
          </select>
          <Err msg={errors.stateCode} />
        </label>
        <label className="block">
          {t("setup.business.prefix")}
          <input className="input mt-1 uppercase" value={b.invoicePrefix} maxLength={4} onChange={(e) => set("invoicePrefix", e.target.value)} />
          <span className="text-sm text-slate-500">{t("setup.business.prefixHelp")}</span>
          <Err msg={errors.invoicePrefix} />
        </label>
        <label className="block">
          {t("setup.business.fy")}
          <select className="input mt-1" value={b.fyStartMonth} onChange={(e) => set("fyStartMonth", Number(e.target.value))}>
            {MONTHS.map((m, i) => (
              <option key={m} value={i + 1}>{m}</option>
            ))}
          </select>
        </label>
        <div>
          {t("setup.business.logo")}
          <div className="mt-1 flex items-center gap-3">
            {logo && <img src={logo} alt={t("setup.business.logoAlt")} className="h-14 w-14 rounded-lg object-contain ring-1 ring-slate-200" />}
            <button
              type="button"
              className="btn-ghost"
              onClick={async () => {
                setLogoError(null);
                try {
                  const l = await api.setupPickLogo();
                  if (l) setLogo(l);
                } catch (e) {
                  setLogoError(errorMessage(e));
                }
              }}
            >
              {logo ? t("setup.business.logoChange") : t("setup.business.logoPick")}
            </button>
            {logo && (
              <button type="button" className="btn-ghost" onClick={async () => { await api.setupClearLogo(); setLogo(null); }}>
                {t("common.remove")}
              </button>
            )}
          </div>
          <span className="text-sm text-slate-500">{t("setup.business.logoHelp")}</span>
          <Err msg={logoError ?? undefined} />
        </div>
      </div>

      <fieldset className="card space-y-3">
        <legend className="px-1 font-medium">{t("setup.business.gst")}</legend>
        {(["unregistered", "regular", "composition"] as const).map((g) => (
          <label key={g} className="flex items-center gap-2">
            <input type="radio" name="gst" checked={b.gstStatus === g} onChange={() => set("gstStatus", g)} />
            {t(`setup.business.gst.${g}`)}
          </label>
        ))}
        {registered && (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <label className="block">
              {t("setup.business.gstin")}
              <input className="input mt-1 font-mono uppercase" value={b.gstin ?? ""} maxLength={15} onChange={(e) => set("gstin", e.target.value)} />
              <Err msg={errors.gstin} />
            </label>
            <label className="block">
              {t("setup.business.legalName")}
              <input className="input mt-1" value={b.legalName ?? ""} maxLength={100} onChange={(e) => set("legalName", e.target.value)} />
              <Err msg={errors.legalName} />
            </label>
          </div>
        )}
      </fieldset>

      {formError && <p className="err" role="alert">{formError}</p>}
      <Nav busy={busy} onBack={onBack} />
    </form>
  );
}

// ------------------------------------------------------------------ step 3

export function StepBilling({
  value,
  onChange,
  onBack,
  onNext,
}: {
  value: BillingSettings;
  onChange: (b: BillingSettings) => void;
  onBack: () => void;
  onNext: () => void;
}) {
  const { errors, formError, busy, submit } = useSave(api.setupSaveBilling, onNext);
  const b = value;
  const set = <K extends keyof BillingSettings>(k: K, v: BillingSettings[K]) => onChange({ ...b, [k]: v });
  const toggle = (m: PaymentMode) =>
    set("paymentModes", b.paymentModes.includes(m) ? b.paymentModes.filter((x) => x !== m) : [...b.paymentModes, m]);

  return (
    <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); submit(b); }}>
      <h1 className="text-2xl font-semibold">{t("setup.billing.title")}</h1>
      <fieldset className="card space-y-2">
        <legend className="px-1 font-medium">{t("setup.billing.modes")}</legend>
        <div className="flex flex-wrap gap-4">
          {(["cash", "upi", "card", "other"] as const).map((m) => (
            <label key={m} className="flex items-center gap-2">
              <input type="checkbox" checked={b.paymentModes.includes(m)} onChange={() => toggle(m)} />
              {t(`pay.${m}`)}
            </label>
          ))}
        </div>
        <Err msg={errors.paymentModes} />
      </fieldset>
      <div className="card grid grid-cols-1 gap-4 md:grid-cols-2">
        <label className="block">
          {t("setup.billing.upi")}
          <input className="input mt-1" value={b.upiId ?? ""} maxLength={100} placeholder="yourshop@okaxis" onChange={(e) => set("upiId", e.target.value)} />
          <span className="text-sm text-slate-500">{t("setup.billing.upiHelp")}</span>
          <Err msg={errors.upiId} />
        </label>
        <fieldset>
          <legend>{t("setup.billing.paper")}</legend>
          <div className="mt-2 flex gap-4">
            {[58, 80].map((w) => (
              <label key={w} className="flex items-center gap-2">
                <input type="radio" name="paper" checked={b.paperWidthMm === w} onChange={() => set("paperWidthMm", w)} />
                {w} mm
              </label>
            ))}
          </div>
          <span className="text-sm text-slate-500">{t("setup.billing.printerLater")}</span>
        </fieldset>
        <label className="block md:col-span-2">
          {t("setup.billing.footer")}
          <input className="input mt-1" value={b.footer} maxLength={200} onChange={(e) => set("footer", e.target.value)} />
          <Err msg={errors.footer} />
        </label>
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={b.roundToRupee} onChange={(e) => set("roundToRupee", e.target.checked)} />
          {t("setup.billing.round")}
        </label>
      </div>
      {formError && <p className="err" role="alert">{formError}</p>}
      <Nav busy={busy} onBack={onBack} />
    </form>
  );
}

// ------------------------------------------------------------------ step 4

const toTime = (min: number) => `${String(Math.floor(min / 60)).padStart(2, "0")}:${String(min % 60).padStart(2, "0")}`;
const fromTime = (s: string) => {
  const [h, m] = s.split(":").map(Number);
  return (h ?? 0) * 60 + (m ?? 0);
};

export function StepMessaging({
  value,
  onChange,
  onBack,
  onNext,
}: {
  value: MessagingSettings;
  onChange: (m: MessagingSettings) => void;
  onBack: () => void;
  onNext: () => void;
}) {
  const { errors, formError, busy, submit } = useSave(api.setupSaveMessaging, onNext);
  const m = value;
  const set = <K extends keyof MessagingSettings>(k: K, v: MessagingSettings[K]) => onChange({ ...m, [k]: v });

  return (
    <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); submit(m); }}>
      <div>
        <h1 className="text-2xl font-semibold">{t("setup.msg.title")}</h1>
        <p className="text-slate-600 dark:text-slate-300">{t("setup.msg.intro")}</p>
      </div>
      <fieldset className="card space-y-3">
        <label className="flex items-start gap-2">
          <input type="radio" name="mode" className="mt-1.5" checked={m.mode === "assisted"} onChange={() => set("mode", "assisted")} />
          <span>
            <span className="font-medium">{t("setup.msg.assisted")}</span>
            <span className="block text-sm text-slate-500">{t("setup.msg.assistedHelp")}</span>
          </span>
        </label>
        <label className="flex items-start gap-2 opacity-60">
          <input type="radio" name="mode" className="mt-1.5" disabled />
          <span>
            <span className="font-medium">{t("setup.msg.automatic")}</span>
            <span className="block text-sm text-slate-500">{t("setup.msg.automaticLater")}</span>
          </span>
        </label>
        <Err msg={errors.mode} />
      </fieldset>
      <div className="card grid grid-cols-1 gap-4 md:grid-cols-3">
        <label className="block">
          {t("setup.msg.owner")}
          <input className="input mt-1" inputMode="tel" value={m.ownerWhatsapp ?? ""} maxLength={20} onChange={(e) => set("ownerWhatsapp", e.target.value)} />
          <Err msg={errors.ownerWhatsapp} />
        </label>
        <label className="block">
          {t("setup.msg.quietFrom")}
          <input className="input mt-1" type="time" value={toTime(m.quietStartMin)} onChange={(e) => set("quietStartMin", fromTime(e.target.value))} />
        </label>
        <label className="block">
          {t("setup.msg.quietTo")}
          <input className="input mt-1" type="time" value={toTime(m.quietEndMin)} onChange={(e) => set("quietEndMin", fromTime(e.target.value))} />
          <Err msg={errors.quietHours} />
        </label>
      </div>
      {formError && <p className="err" role="alert">{formError}</p>}
      <div className="flex justify-between">
        <button type="button" className="btn-ghost" onClick={onBack}>{t("setup.back")}</button>
        <div className="flex gap-2">
          <button type="button" className="btn-ghost" onClick={onNext}>{t("setup.skip")}</button>
          <button type="submit" className="btn-primary" disabled={busy}>{busy ? t("common.working") : t("setup.next")}</button>
        </div>
      </div>
    </form>
  );
}
