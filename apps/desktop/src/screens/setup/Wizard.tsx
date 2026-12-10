import { useEffect, useState } from "react";
import type { Profile } from "@revisit/core";
import {
  api,
  errorMessage,
  type BillingSettings,
  type BusinessDetails,
  type GstMeta,
  type MessagingSettings,
} from "../../api";
import { draftFromInput, draftFromTemplate, type ItemDraft } from "../../catalog/itemDraft";
import { t } from "../../i18n";
import { OwnerSetup } from "../OwnerSetup";
import { StepBilling, StepBusiness, StepMessaging } from "./StepDetails";
import { StepItems } from "./StepItems";

const DEFAULT_BUSINESS: BusinessDetails = {
  name: "", address: "", phone: "", invoicePrefix: "INV", gstStatus: "unregistered",
  gstin: null, legalName: null, stateCode: "", fyStartMonth: 4,
};
const DEFAULT_BILLING: BillingSettings = {
  paymentModes: ["cash", "upi"], upiId: null, footer: "Thank you! Visit again.", roundToRupee: true, paperWidthMm: 80,
};
const DEFAULT_MESSAGING: MessagingSettings = {
  mode: "assisted", ownerWhatsapp: null, quietStartMin: 20 * 60, quietEndMin: 10 * 60,
};

const STEP_KEYS = ["setup.step1", "setup.step2", "setup.step3", "setup.step4", "setup.step5"] as const;

/**
 * First-run setup, in the order the spec requires. Each step is validated
 * and saved as a draft by the backend; nothing becomes live until step 5.
 */
export function Wizard({ profile, onDone }: { profile: Profile; onDone: () => void }) {
  const [step, setStep] = useState(0);
  const [gst, setGst] = useState<GstMeta | null>(null);
  const [drafts, setDrafts] = useState<ItemDraft[]>([]);
  const [business, setBusiness] = useState<BusinessDetails>(DEFAULT_BUSINESS);
  const [billing, setBilling] = useState<BillingSettings>(DEFAULT_BILLING);
  const [messaging, setMessaging] = useState<MessagingSettings>(DEFAULT_MESSAGING);
  const [logo, setLogo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([api.gstMeta(), api.setupDraft()]).then(
      ([g, { draft, logo }]) => {
        setGst(g);
        setDrafts(draft.items.length ? draft.items.map((i) => draftFromInput(i)) : profile.catalogTemplates.map(draftFromTemplate));
        if (draft.business) setBusiness(draft.business);
        if (draft.billing) setBilling(draft.billing);
        if (draft.messaging) setMessaging(draft.messaging);
        setLogo(logo);
        // Resume at the first unfinished step.
        setStep(!draft.items.length ? 0 : !draft.business ? 1 : !draft.billing ? 2 : 3);
      },
      (e) => setError(errorMessage(e)),
    );
  }, [profile]);

  if (error) return <p className="err m-8">{error}</p>;
  if (!gst) return <p className="p-8">{t("app.loading")}</p>;

  const go = (n: number) => {
    setStep(n);
    window.scrollTo(0, 0);
  };

  return (
    <div className="mx-auto max-w-5xl p-6">
      <nav aria-label={t("setup.progress")} className="mb-6">
        <p className="mb-2 text-sm text-slate-500">{t("setup.stepOf", { n: step + 1, total: 5 })}</p>
        <ol className="grid grid-cols-5 gap-2">
          {STEP_KEYS.map((k, i) => (
            <li key={k}>
              <button
                type="button"
                className={`w-full rounded-full py-1 text-xs ${i <= step ? "bg-accent text-white" : "bg-slate-200 text-slate-600 dark:bg-slate-700 dark:text-slate-300"}`}
                disabled={i > step}
                aria-current={i === step ? "step" : undefined}
                onClick={() => i < step && go(i)}
              >
                {t(k)}
              </button>
            </li>
          ))}
        </ol>
      </nav>

      {step === 0 && (
        <StepItems
          profile={profile}
          gst={gst}
          gstRegistered={business.gstStatus !== "unregistered"}
          drafts={drafts}
          setDrafts={setDrafts}
          onNext={() => go(1)}
        />
      )}
      {step === 1 && (
        <StepBusiness gst={gst} value={business} onChange={setBusiness} logo={logo} setLogo={setLogo} onBack={() => go(0)} onNext={() => go(2)} />
      )}
      {step === 2 && <StepBilling value={billing} onChange={setBilling} onBack={() => go(1)} onNext={() => go(3)} />}
      {step === 3 && <StepMessaging value={messaging} onChange={setMessaging} onBack={() => go(2)} onNext={() => go(4)} />}
      {step === 4 && <OwnerSetup onBack={() => go(3)} onDone={onDone} />}
    </div>
  );
}
