import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatPaise, parseRupees, paiseToInput, type Profile } from "@revisit/core";
import {
  api,
  errorMessage,
  fieldErrors,
  isApiError,
  type BillDraft,
  type BillExtras,
  type Membership,
  type BillingSettings,
  type BillPreview,
  type CustomerSummary,
  type Discount,
  type GstBuyerInput,
  type PosOverride,
  type Item,
  type PaymentMode,
  type Role,
  type UpiQr,
  type UserSummary,
} from "../api";
import { t } from "../i18n";
import { QrSvg, ReceiptView } from "../components/Receipt";

interface Line {
  key: number;
  itemId: number;
  name: string;
  variant: string | null;
  qty: number;
  discount: Discount;
  staffId: number | null;
  useMembership?: number | null;
}

/** What gets held ("parked"). Plain data only. */
interface Held {
  customerPhone: string;
  lines: Line[];
}

const PREVIEW_DELAY_MS = 150;

/** A bill in progress survives an auto-lock: it is kept in memory only
 * (never on disk) and given back only to the same person when they sign in
 * again. Closing the app forgets it. */
const unfinished = new Map<number, Held>();
let nextKey = 1;

function ordinal(n: number): string {
  const s = ["th", "st", "nd", "rd"];
  const v = n % 100;
  return n + (s[(v - 20) % 10] ?? s[v] ?? s[0]!);
}

export function Billing({ profile, role, userId, userName }: { profile: Profile; role: Role; userId: number; userName: string }) {
  const [items, setItems] = useState<Item[]>([]);
  const [top, setTop] = useState<number[]>([]);
  const [settings, setSettings] = useState<BillingSettings | null>(null);
  const [staff, setStaff] = useState<[number, string][]>([]);
  const [query, setQuery] = useState("");
  const [lines, setLines] = useState<Line[]>(() => unfinished.get(userId)?.lines ?? []);
  const [phone, setPhone] = useState(() => unfinished.get(userId)?.customerPhone ?? "");
  const [customer, setCustomer] = useState<CustomerSummary | null>(null);
  const [lookupDone, setLookupDone] = useState(false);
  const [applyReward, setApplyReward] = useState<number | null>(null);
  const [offerCode, setOfferCode] = useState<string | null>(null);
  const [extras, setExtras] = useState<BillExtras>({ tableToken: null, followUpOn: null, alterationDue: null });
  const [gstRegular, setGstRegular] = useState(false);
  const [buyer, setBuyer] = useState<GstBuyerInput | null>(null);
  const [pos, setPos] = useState<PosOverride | null>(null);
  const [preview, setPreview] = useState<BillPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [mode, setMode] = useState<PaymentMode>("cash");
  const [split, setSplit] = useState(false);
  const [splitCash, setSplitCash] = useState("");
  const [received, setReceived] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [approval, setApproval] = useState(false);
  const [savedId, setSavedId] = useState<number | null>(null);
  const [qr, setQr] = useState<UpiQr | null>(null);
  const [held, setHeld] = useState<{ id: number; label: string }[]>([]);
  const searchRef = useRef<HTMLInputElement>(null);
  const showStaff = profile.modules.includes("staffServed");
  const mod = (m: string) => profile.modules.includes(m);

  const reloadHeld = useCallback(() => api.parkedList().then((h) => setHeld(h.map(({ id, label }) => ({ id, label }))), () => {}), []);

  useEffect(() => {
    api.catalogList(false).then(setItems, (e) => setError(errorMessage(e)));
    api.topItems().then(setTop, () => {});
    api.billingSettingsGet().then((s) => { setSettings(s); setMode(s.paymentModes[0] ?? "cash"); }, () => {});
    if (showStaff) api.staffForBilling().then(setStaff, () => {});
    api.businessDetails().then((b) => setGstRegular(b?.gstStatus === "regular"), () => {});
    reloadHeld();
    searchRef.current?.focus();
  }, [showStaff, reloadHeld]);

  useEffect(() => {
    if (lines.length > 0) unfinished.set(userId, { customerPhone: phone, lines });
    else unfinished.delete(userId);
  }, [userId, lines, phone]);

  const draft: BillDraft = useMemo(
    () => ({
      customerId: customer?.id ?? null,
      lines: lines.map(({ itemId, variant, qty, discount, staffId, useMembership }) => ({
        itemId, variant, qty, discount, staffId, useMembership: useMembership ?? null,
      })),
      applyMilestone: applyReward,
      offerCode,
      extras,
      buyer: gstRegular ? buyer : null,
      placeOfSupply: gstRegular && role === "owner" ? pos : null,
    }),
    [customer, lines, applyReward, offerCode, extras, buyer, pos, gstRegular, role],
  );

  // A business bill waits until the full 15-character GSTIN is typed.
  const buyerIncomplete = gstRegular && buyer !== null && buyer.gstin.trim().length < 15;

  // The backend computes every total; the screen only shows them.
  useEffect(() => {
    if (lines.length === 0 || buyerIncomplete) {
      setPreview(null);
      setPreviewError(null);
      return;
    }
    const h = setTimeout(() => {
      api.billPreview(draft).then(
        (p) => { setPreview(p); setPreviewError(null); },
        (e) => { setPreview(null); setPreviewError(errorMessage(e)); },
      );
    }, PREVIEW_DELAY_MS);
    return () => clearTimeout(h);
  }, [draft, lines.length, buyerIncomplete]);

  // Look the customer up as soon as 10 digits are typed.
  useEffect(() => {
    const digits = phone.replace(/\D/g, "").replace(/^(91|0)(?=\d{10}$)/, "");
    setApplyReward(null);
    setOfferCode(null);
    if (digits.length !== 10) {
      setCustomer(null);
      setLookupDone(false);
      return;
    }
    let live = true;
    api.customerLookup(digits).then(
      (c) => { if (live) { setCustomer(c); setLookupDone(true); } },
      (e) => live && setError(errorMessage(e)),
    );
    return () => { live = false; };
  }, [phone]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (q) return items.filter((i) => i.name.toLowerCase().includes(q)).slice(0, 24);
    const byId = new Map(items.map((i) => [i.id, i]));
    const tops = top.map((id) => byId.get(id)).filter((i): i is Item => !!i);
    return tops.length >= 4 ? tops : items.slice(0, 24);
  }, [items, top, query]);

  function add(item: Item, variant: string | null = null) {
    setSavedId(null);
    setLines((ls) => {
      const same = ls.find((l) => l.itemId === item.id && l.variant === variant && l.discount.kind === "none");
      if (same) return ls.map((l) => (l === same ? { ...l, qty: Math.min(999, l.qty + 1) } : l));
      return [...ls, { key: nextKey++, itemId: item.id, name: item.name, variant, qty: 1, discount: { kind: "none" }, staffId: null }];
    });
    setQuery("");
    searchRef.current?.focus();
  }

  const update = (key: number, patch: Partial<Line>) => setLines((ls) => ls.map((l) => (l.key === key ? { ...l, ...patch } : l)));
  const remove = (key: number) => setLines((ls) => ls.filter((l) => l.key !== key));

  function reset() {
    setLines([]);
    setPhone("");
    setCustomer(null);
    setApplyReward(null);
    setOfferCode(null);
    setExtras({ tableToken: null, followUpOn: null, alterationDue: null });
    setBuyer(null);
    setPos(null);
    setReceived("");
    setSplit(false);
    setSplitCash("");
    setError(null);
    setMode(settings?.paymentModes[0] ?? "cash");
    searchRef.current?.focus();
  }

  const total = preview?.calc.totalPaise ?? 0;
  const upiPart = mode === "upi" ? (split ? total - (parseRupees(splitCash) ?? 0) : total) : 0;
  useEffect(() => {
    if (upiPart <= 0) return setQr(null);
    let live = true;
    api.upiQr(upiPart).then((q) => live && setQr(q), () => live && setQr(null));
    return () => { live = false; };
  }, [upiPart]);
  const receivedPaise = parseRupees(received);
  const change = mode === "cash" && !split && receivedPaise !== null ? receivedPaise - total : null;

  function payments() {
    if (total === 0) return [];
    if (!split) return [{ mode, amountPaise: total, reference: null }];
    const cash = parseRupees(splitCash);
    if (cash === null || cash <= 0 || cash >= total) return null;
    const other = mode === "cash" ? "upi" : mode;
    return [
      { mode: "cash" as PaymentMode, amountPaise: cash, reference: null },
      { mode: other, amountPaise: total - cash, reference: null },
    ];
  }

  async function save(approver: { userId: number; secret: string } | null = null) {
    if (!preview || saving) return;
    if (preview.needsApproval && !approver) return setApproval(true);
    const pays = payments();
    if (!pays) return setError(t("bill.splitInvalid"));
    setSaving(true);
    setError(null);
    try {
      const b = await api.billSave({ draft, payments: pays, expectedTotalPaise: total, approver });
      setApproval(false);
      reset();
      setSavedId(b.id);
      api.topItems().then(setTop, () => {});
    } catch (e) {
      if (approver) throw e;
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }

  async function hold() {
    if (lines.length === 0) return;
    const label = customer?.name ?? (phone || t("bill.heldLabel", { n: held.length + 1 }));
    const h: Held = { customerPhone: phone, lines };
    try {
      await api.billPark(label, h);
      reset();
      reloadHeld();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function resume(id: number) {
    if (lines.length > 0) await hold();
    try {
      const h = (await api.parkedTake(id)) as Held;
      setLines((h.lines ?? []).map((l) => ({ ...l, key: nextKey++ })));
      setPhone(h.customerPhone ?? "");
      reloadHeld();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  // Keyboard: F9 or Ctrl+Enter saves, F8 holds, Esc clears the search.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (approval) return;
      if (e.key === "F9" || (e.ctrlKey && e.key === "Enter")) { e.preventDefault(); save(); }
      else if (e.key === "F8") { e.preventDefault(); hold(); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (savedId !== null && lines.length === 0) {
    return (
      <div className="space-y-4">
        <div className="flex flex-wrap items-center gap-3">
          <p className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-800">{t("bill.saved")}</p>
          <button className="btn-primary" onClick={() => window.print()}>{t("bill.print")}</button>
          <button className="btn-ghost" autoFocus onClick={() => { setSavedId(null); searchRef.current?.focus(); }}>{t("bill.new")}</button>
        </div>
        <p className="text-sm text-slate-500">{t("bill.pdfHint")}</p>
        <ReceiptView id={savedId} />
      </div>
    );
  }

  const cust = profile.terminology.customer;
  const offer = preview?.loyaltyOffer ?? null;
  return (
    <div className="grid gap-4 lg:grid-cols-[1fr_26rem]">
      <section className="space-y-3">
        <input
          ref={searchRef}
          className="input text-lg"
          placeholder={t("bill.search", { items: profile.terminology.items.toLowerCase() })}
          aria-label={t("bill.search", { items: profile.terminology.items.toLowerCase() })}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && shown[0]) { e.preventDefault(); add(shown[0]); }
            if (e.key === "Escape") setQuery("");
          }}
        />
        <div className="grid grid-cols-2 gap-2 md:grid-cols-3 xl:grid-cols-4">
          {shown.map((i) => (
            <div key={i.id} className="rounded-xl bg-white p-3 text-left shadow-sm ring-1 ring-slate-200 dark:bg-slate-800 dark:ring-slate-700">
              <button className="w-full text-left" onClick={() => add(i)}>
                <div className="font-medium">{i.name}</div>
                <div className="text-sm text-slate-500">{i.isFree ? t("bill.free") : formatPaise(i.pricePaise)}</div>
              </button>
              {i.variants.length > 0 && (
                <div className="mt-2 flex flex-wrap gap-1">
                  {i.variants.map((v) => (
                    <button key={v} className="rounded-md border border-slate-300 px-2 py-1 text-sm" onClick={() => add(i, v)}>{v}</button>
                  ))}
                </div>
              )}
            </div>
          ))}
          {shown.length === 0 && <p className="text-slate-500">{t("bill.noMatch")}</p>}
        </div>
        {held.length > 0 && (
          <div className="card space-y-2">
            <h2 className="font-semibold">{t("bill.heldTitle")}</h2>
            <div className="flex flex-wrap gap-2">
              {held.map((h) => (
                <button key={h.id} className="btn-ghost" onClick={() => resume(h.id)}>{h.label}</button>
              ))}
            </div>
          </div>
        )}
      </section>

      <section className="card space-y-3 self-start">
        <label className="block">
          <span className="text-sm text-slate-500">{t("bill.mobile", { customer: cust })}</span>
          <input className="input" inputMode="tel" maxLength={16} value={phone} onChange={(e) => setPhone(e.target.value)} placeholder={t("bill.mobileHint")} />
        </label>
        {customer && <CustomerBanner c={customer} role={role} />}
        {preview && <MembershipInfo list={preview.memberships} />}
        {customer && lines.length === 0 && mod("repeatLastOrder") && (
          <button
            className="btn-ghost w-full"
            onClick={async () => {
              const last = await api.lastOrder(customer.id).catch(() => []);
              const byId = new Map(items.map((i) => [i.id, i]));
              setLines(last.filter(([id]) => byId.has(id)).map(([id, variant, qty]) => ({
                key: nextKey++, itemId: id, name: byId.get(id)!.name, variant, qty, discount: { kind: "none" }, staffId: null,
              })));
            }}
          >
            {t("bill.repeatLast")}
          </button>
        )}
        {lookupDone && !customer && <QuickAdd phone={phone} customerWord={cust} onAdded={setCustomer} />}

        {offer && (
          <div className="rounded-lg bg-amber-50 px-3 py-2 text-amber-900 dark:bg-amber-950 dark:text-amber-100" role="status">
            <div className="font-semibold">{t("bill.offerTitle", { nth: ordinal(offer.visit) })}</div>
            <div>{t("bill.offerText", { reward: offer.label, amount: formatPaise(offer.amountPaise) })}</div>
            <label className="mt-1 flex items-center gap-2">
              <input type="checkbox" className="h-5 w-5" checked={applyReward === offer.visit} onChange={(e) => setApplyReward(e.target.checked ? offer.visit : null)} />
              {t("bill.offerApply")}
            </label>
          </div>
        )}

        {preview && preview.offersAvailable.length > 0 && (
          <div className="rounded-lg bg-emerald-50 px-3 py-2 text-emerald-900 dark:bg-emerald-950 dark:text-emerald-100" role="status">
            <div className="font-semibold">{t("bill.offersTitle")}</div>
            {preview.offersAvailable.map((o) => (
              <label key={o.code} className="mt-1 flex items-center gap-2">
                <input
                  type="radio"
                  name="offer"
                  className="h-5 w-5"
                  checked={offerCode === o.code}
                  onChange={() => setOfferCode(o.code)}
                />
                {t("bill.offerLine", { label: o.label, code: o.code, amount: formatPaise(o.amountPaise) })}
              </label>
            ))}
            {offerCode && (
              <button className="mt-1 text-sm underline" onClick={() => setOfferCode(null)}>{t("bill.offerNone")}</button>
            )}
          </div>
        )}

        <ul className="divide-y divide-slate-200 dark:divide-slate-700">
          {lines.map((l, idx) => (
            <LineRow
              key={l.key}
              line={l}
              amount={preview?.calc.lines[idx]}
              staff={showStaff ? staff : null}
              packages={(preview?.memberships ?? []).filter((m) => m.usable && m.coversItemId === l.itemId)}
              onChange={(p) => update(l.key, p)}
              onRemove={() => remove(l.key)}
            />
          ))}
          {lines.length === 0 && <li className="py-6 text-center text-slate-500">{t("bill.empty")}</li>}
        </ul>

        {(mod("tableToken") || (customer && (mod("followUpDate") || mod("alterations")))) && (
          <div className="grid gap-2 sm:grid-cols-2">
            {mod("tableToken") && (
              <label className="block text-sm">{t("bill.token")}
                <input className="input" maxLength={8} value={extras.tableToken ?? ""} onChange={(e) => setExtras({ ...extras, tableToken: e.target.value || null })} />
              </label>
            )}
            {customer && mod("followUpDate") && (
              <label className="block text-sm">{t("bill.followUp")}
                <input className="input" type="date" value={extras.followUpOn ?? ""} onChange={(e) => setExtras({ ...extras, followUpOn: e.target.value || null })} />
              </label>
            )}
            {customer && mod("alterations") && (
              <label className="block text-sm">{t("bill.alteration")}
                <input className="input" type="date" value={extras.alterationDue ?? ""} onChange={(e) => setExtras({ ...extras, alterationDue: e.target.value || null })} />
              </label>
            )}
          </div>
        )}
        {gstRegular && lines.length > 0 && (
          <GstPanel buyer={buyer} setBuyer={setBuyer} pos={pos} setPos={setPos} customer={customer} preview={preview} isOwner={role === "owner"} />
        )}
        {previewError && <p className="err" role="alert">{previewError}</p>}
        {preview && <Totals p={preview} />}

        {preview && total > 0 && settings && (
          <div className="space-y-2">
            <div className="flex flex-wrap gap-2" role="radiogroup" aria-label={t("bill.payBy")}>
              {settings.paymentModes.map((m) => (
                <button key={m} role="radio" aria-checked={mode === m} className={mode === m ? "btn-primary" : "btn-ghost"} onClick={() => setMode(m)}>
                  {t(`pay.${m}`)}
                </button>
              ))}
              {settings.paymentModes.includes("cash") && settings.paymentModes.length > 1 && (
                <label className="flex items-center gap-2 text-sm">
                  <input type="checkbox" checked={split} onChange={(e) => setSplit(e.target.checked)} />
                  {t("bill.split")}
                </label>
              )}
            </div>
            {split ? (
              <label className="block">
                <span className="text-sm">{t("bill.splitCash", { other: t(`pay.${mode === "cash" ? "upi" : mode}`) })}</span>
                <input className="input" inputMode="decimal" value={splitCash} onChange={(e) => setSplitCash(e.target.value)} />
              </label>
            ) : (
              mode === "cash" && (
                <label className="block">
                  <span className="text-sm">{t("bill.received")}</span>
                  <input className="input" inputMode="decimal" value={received} onChange={(e) => setReceived(e.target.value)} placeholder={paiseToInput(total)} />
                  {change !== null && (
                    <span className={change < 0 ? "text-red-700" : "font-semibold"}>
                      {change < 0 ? t("bill.short", { amount: formatPaise(-change) }) : t("bill.change", { amount: formatPaise(change) })}
                    </span>
                  )}
                </label>
              )
            )}
          </div>
        )}

        {qr && upiPart > 0 && (
          <div className="flex flex-col items-center rounded-lg bg-white p-2">
            <QrSvg size={qr.size} modules={qr.modules} px={4} />
            <div className="text-sm text-slate-700">{t("bill.scanToPay", { amount: formatPaise(upiPart) })}</div>
          </div>
        )}
        {error && <p className="err" role="alert">{error}</p>}
        <div className="flex gap-2">
          <button className="btn-primary flex-1 text-lg" disabled={!preview || saving} onClick={() => save()}>
            {preview ? t("bill.save", { total: formatPaise(total) }) : t("bill.saveEmpty")}
          </button>
          <button className="btn-ghost" disabled={lines.length === 0} onClick={hold} title="F8">{t("bill.hold")}</button>
        </div>
        <p className="text-xs text-slate-500">{t("bill.keys", { name: userName })}</p>
      </section>

      {approval && preview && (
        <ApprovalDialog
          capBp={preview.discountCapBp ?? 0}
          onCancel={() => setApproval(false)}
          onApprove={(userId, secret) => save({ userId, secret })}
        />
      )}
    </div>
  );
}

function CustomerBanner({ c, role }: { c: CustomerSummary; role: Role }) {
  const parts = [t("bill.visitNth", { nth: ordinal(c.visitNumber) })];
  if (c.lastVisit && c.daysSinceLastVisit !== null) parts.push(t("bill.lastVisit", { days: c.daysSinceLastVisit }));
  if (c.usualGapDays !== null) parts.push(t("bill.usualGap", { days: c.usualGapDays }));
  return (
    <div className="rounded-lg bg-slate-100 px-3 py-2 dark:bg-slate-700">
      <div className="font-semibold">
        {c.name}
        {c.topTen && <span className="ml-2 rounded bg-accent px-1.5 py-0.5 text-xs text-white">{t("bill.topTen")}</span>}
        {c.birthdayThisWeek && <span className="ml-2 text-sm">🎂 {t("bill.birthday")}</span>}
      </div>
      <div className="text-sm">{parts.join(" · ")}</div>
      {c.visitedToday && <div className="text-sm text-slate-500">{t("bill.alreadyToday")}</div>}
      {c.totalSpendPaise !== null && role !== "staff" && <div className="text-sm text-slate-500">{t("bill.spend", { amount: formatPaise(c.totalSpendPaise) })}</div>}
    </div>
  );
}

function QuickAdd({ phone, customerWord, onAdded }: { phone: string; customerWord: string; onAdded: (c: CustomerSummary) => void }) {
  const [name, setName] = useState("");
  const [consent, setConsent] = useState(false);
  const [consentText, setConsentText] = useState("");
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { api.consentText().then(setConsentText, () => {}); }, []);
  return (
    <form
      className="space-y-2 rounded-lg border border-dashed border-slate-300 p-3 dark:border-slate-600"
      onSubmit={async (e) => {
        e.preventDefault();
        try {
          onAdded(await api.customerCreate({
            phone, name, marketingConsent: consent,
            dobDay: null, dobMonth: null, dobYear: null, anniversaryDay: null, anniversaryMonth: null,
          }));
        } catch (err) {
          setErrors(fieldErrors(err));
          setError(isApiError(err) && err.fields ? null : errorMessage(err));
        }
      }}
    >
      <div className="text-sm">{t("bill.newCustomer", { customer: customerWord.toLowerCase() })}</div>
      <input className="input" placeholder={t("bill.name")} aria-label={t("bill.name")} value={name} onChange={(e) => setName(e.target.value)} />
      {errors.name && <p className="text-sm text-red-700">{errors.name}</p>}
      {errors.phone && <p className="text-sm text-red-700">{errors.phone}</p>}
      <label className="flex items-start gap-2 text-sm">
        <input type="checkbox" className="mt-1 h-5 w-5 shrink-0" checked={consent} onChange={(e) => setConsent(e.target.checked)} />
        <span>{t("bill.consentAsk")} <span className="text-slate-500">“{consentText}”</span></span>
      </label>
      {error && <p className="err">{error}</p>}
      <button className="btn-ghost w-full">{t("bill.addCustomer", { customer: customerWord.toLowerCase() })}</button>
    </form>
  );
}

function MembershipInfo({ list }: { list: Membership[] }) {
  const shown = list.filter((m) => m.status !== "cancelled");
  if (shown.length === 0) return null;
  return (
    <div className="rounded-lg bg-sky-50 px-3 py-2 text-sm text-sky-900 dark:bg-sky-950 dark:text-sky-100">
      {shown.map((m) => (
        <div key={m.id}>
          <span className="font-semibold">{m.name}</span>{" "}
          {m.status === "frozen"
            ? t("bill.memberPaused")
            : m.usable
              ? t("bill.memberActive", { days: m.daysLeft })
              : m.daysLeft < 0 ? t("bill.memberEnded") : t("bill.memberNotUsable")}
          {m.sessionsLeft !== null && ` · ${t("bill.sessionsLeft", { n: m.sessionsLeft })}`}
        </div>
      ))}
    </div>
  );
}

function LineRow({
  line, amount, staff, packages, onChange, onRemove,
}: {
  line: Line;
  amount?: { grossPaise: number; lineDiscountPaise: number };
  staff: [number, string][] | null;
  packages: Membership[];
  onChange: (p: Partial<Line>) => void;
  onRemove: () => void;
}) {
  const [discOpen, setDiscOpen] = useState(line.discount.kind !== "none");
  const pct = line.discount.kind === "percent" ? String(line.discount.value / 100) : "";
  return (
    <li className="space-y-1 py-2">
      <div className="flex items-center gap-2">
        <div className="flex-1">
          <div className="font-medium">{line.name}{line.variant && <span className="text-slate-500"> · {line.variant}</span>}</div>
          {amount && (
            <div className="text-sm text-slate-500">
              {formatPaise(amount.grossPaise - amount.lineDiscountPaise)}
              {amount.lineDiscountPaise > 0 && <span> ({t("bill.lineOff", { amount: formatPaise(amount.lineDiscountPaise) })})</span>}
            </div>
          )}
        </div>
        <button className="btn-ghost px-3" aria-label={t("bill.less")} onClick={() => (line.qty > 1 ? onChange({ qty: line.qty - 1 }) : onRemove())}>−</button>
        <span className="w-8 text-center" aria-label={t("bill.qty")}>{line.qty}</span>
        <button className="btn-ghost px-3" aria-label={t("bill.more")} onClick={() => onChange({ qty: Math.min(999, line.qty + 1) })}>+</button>
      </div>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        {staff && staff.length > 0 && (
          <select className="rounded border border-slate-300 bg-transparent px-2 py-1" aria-label={t("bill.servedBy")} value={line.staffId ?? ""} onChange={(e) => onChange({ staffId: e.target.value ? Number(e.target.value) : null })}>
            <option value="">{t("bill.servedBy")}</option>
            {staff.map(([id, n]) => <option key={id} value={id}>{n}</option>)}
          </select>
        )}
        {discOpen ? (
          <label className="flex items-center gap-1">
            {t("bill.discount")}
            <input
              className="w-16 rounded border border-slate-300 bg-transparent px-2 py-1"
              inputMode="decimal"
              autoFocus={line.discount.kind === "none"}
              aria-label={t("bill.discount")}
              defaultValue={pct}
              onChange={(e) => {
                const m = /^(\d{1,3})(?:\.(\d{1,2}))?$/.exec(e.target.value.trim());
                const bp = m ? Number(m[1]) * 100 + Number(((m[2] ?? "") + "00").slice(0, 2)) : 0;
                onChange({ discount: bp > 0 && bp <= 10000 ? { kind: "percent", value: bp } : { kind: "none" } });
              }}
            />
            %
          </label>
        ) : (
          <button className="text-accent underline" onClick={() => setDiscOpen(true)}>{t("bill.addDiscount")}</button>
        )}
        {packages.map((p) => (
          <label key={p.id} className="flex items-center gap-1">
            <input
              type="checkbox"
              checked={line.useMembership === p.id}
              onChange={(e) => onChange({ useMembership: e.target.checked ? p.id : null, discount: { kind: "none" } })}
            />
            {t("bill.usePackage", { name: p.name, n: p.sessionsLeft ?? 0 })}
          </label>
        ))}
        <button className="ml-auto text-red-700 underline" onClick={onRemove}>{t("bill.remove")}</button>
      </div>
    </li>
  );
}

function Totals({ p }: { p: BillPreview }) {
  const c = p.calc;
  const row = (label: string, v: number, strong = false) => (
    <div className={`flex justify-between ${strong ? "text-xl font-semibold" : "text-sm"}`}>
      <span>{label}</span>
      <span>{formatPaise(v)}</span>
    </div>
  );
  return (
    <div className="space-y-1 border-t border-slate-200 pt-2 dark:border-slate-700">
      {c.discountPaise > 0 && row(t("bill.subtotal"), c.subtotalPaise)}
      {c.lineDiscountPaise > 0 && row(t("bill.discountTotal"), -c.lineDiscountPaise)}
      {p.loyaltyAppliedPaise > 0 && row(t("bill.reward"), -p.loyaltyAppliedPaise)}
      {p.offerAppliedPaise > 0 && row(t("bill.offer"), -p.offerAppliedPaise)}
      {c.taxPaise > 0 && row(t("bill.gst"), c.taxPaise)}
      {c.roundoffPaise !== 0 && row(t("bill.roundoff"), c.roundoffPaise)}
      {row(t("bill.total"), c.totalPaise, true)}
      {p.needsApproval && <p className="text-sm text-amber-700">{t("bill.needsApproval")}</p>}
    </div>
  );
}

function ApprovalDialog({ capBp, onCancel, onApprove }: { capBp: number; onCancel: () => void; onApprove: (userId: number, secret: string) => Promise<void> }) {
  const [users, setUsers] = useState<UserSummary[]>([]);
  const [userId, setUserId] = useState<number | null>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.loginUsers().then((u) => {
      const ok = u.filter((x) => x.role !== "staff");
      setUsers(ok);
      setUserId(ok[0]?.id ?? null);
    }, () => {});
  }, []);
  return (
    <div className="fixed inset-0 z-10 grid place-items-center bg-black/40" role="dialog" aria-modal="true">
      <form
        className="card w-96 space-y-3"
        onSubmit={async (e) => {
          e.preventDefault();
          if (userId === null) return;
          try {
            await onApprove(userId, pin);
          } catch (err) {
            setPin("");
            setError(errorMessage(err));
          }
        }}
      >
        <h2 className="text-lg font-semibold">{t("approve.title")}</h2>
        <p>{t("approve.intro", { cap: capBp / 100 })}</p>
        <select className="input" aria-label={t("approve.who")} value={userId ?? ""} onChange={(e) => setUserId(Number(e.target.value))}>
          {users.map((u) => <option key={u.id} value={u.id}>{u.name} ({t(`role.${u.role}`)})</option>)}
        </select>
        <input className="input" type="password" autoFocus inputMode="numeric" aria-label={t("approve.pin")} placeholder={t("approve.pin")} value={pin} onChange={(e) => setPin(e.target.value)} />
        {error && <p className="err" role="alert">{error}</p>}
        <div className="flex gap-2">
          <button className="btn-primary flex-1" disabled={!pin}>{t("approve.ok")}</button>
          <button type="button" className="btn-ghost" onClick={onCancel}>{t("approve.cancel")}</button>
        </div>
      </form>
    </div>
  );
}

/** "GST bill for business": the buyer's GSTIN, name and address. The place
 * of supply and tax type come back from the backend; only the owner can
 * change the place of supply, with a reason. */
function GstPanel({ buyer, setBuyer, pos, setPos, customer, preview, isOwner }: {
  buyer: GstBuyerInput | null; setBuyer: (b: GstBuyerInput | null) => void;
  pos: PosOverride | null; setPos: (p: PosOverride | null) => void;
  customer: CustomerSummary | null; preview: BillPreview | null; isOwner: boolean;
}) {
  const [states, setStates] = useState<{ code: string; name: string }[]>([]);
  useEffect(() => {
    api.gstMeta().then((m) => setStates(m.states), () => {});
  }, []);
  const g = preview?.gst ?? null;
  return (
    <div className="space-y-2 rounded-lg border border-slate-200 p-3 text-sm dark:border-slate-700">
      <label className="flex items-center gap-2 font-medium">
        <input
          type="checkbox"
          checked={buyer !== null}
          onChange={(e) => setBuyer(e.target.checked ? (customer?.gst ? { ...customer.gst } : { gstin: "", name: customer?.name ?? "", address: "" }) : null)}
        />
        {t("gstbill.toggle")}
      </label>
      {buyer && (
        <div className="grid gap-2 sm:grid-cols-2">
          <label className="block">{t("gstbill.gstin")}
            <input className="input font-mono uppercase" maxLength={15} value={buyer.gstin} onChange={(e) => setBuyer({ ...buyer, gstin: e.target.value.toUpperCase().replace(/\s/g, "") })} />
            {g?.buyerStateName && <span className="text-xs text-slate-500">{t("gstbill.state", { name: g.buyerStateName })}</span>}
            {buyer.gstin.trim().length < 15 && <span className="text-xs text-slate-500">{t("gstbill.typeGstin")}</span>}
          </label>
          <label className="block">{t("gstbill.name")}
            <input className="input" maxLength={100} value={buyer.name} onChange={(e) => setBuyer({ ...buyer, name: e.target.value })} />
          </label>
          <label className="block sm:col-span-2">{t("gstbill.address")}
            <input className="input" maxLength={300} value={buyer.address} onChange={(e) => setBuyer({ ...buyer, address: e.target.value })} />
          </label>
        </div>
      )}
      {g && (
        <p className="text-slate-600 dark:text-slate-300">
          {t("gstbill.pos", { name: g.posName, code: g.posCode })} · {g.interState ? t("gstbill.igst") : t("gstbill.cgstSgst")}
        </p>
      )}
      {g?.checkGstinWarning && <p className="rounded bg-amber-50 px-2 py-1 text-amber-900">{t("gstbill.checkPortal")}</p>}
      {isOwner && (
        <details open={pos !== null}>
          <summary className="cursor-pointer text-slate-500">{t("gstbill.changePos")}</summary>
          <div className="mt-2 grid gap-2 sm:grid-cols-2">
            <select className="input" aria-label={t("gstbill.posLabel")} value={pos?.code ?? ""} onChange={(e) => setPos(e.target.value ? { code: e.target.value, reason: pos?.reason ?? "" } : null)}>
              <option value="">{t("gstbill.posDefault")}</option>
              {states.map((s) => <option key={s.code} value={s.code}>{s.name} ({s.code})</option>)}
            </select>
            {pos && (
              <input className="input" maxLength={200} placeholder={t("gstbill.posReason")} value={pos.reason} onChange={(e) => setPos({ ...pos, reason: e.target.value })} />
            )}
          </div>
        </details>
      )}
    </div>
  );
}
