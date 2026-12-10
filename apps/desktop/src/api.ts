/**
 * Typed wrappers for the Rust commands. The UI never decides anything that
 * matters for security: every call is re-checked in the backend.
 */
import { invoke } from "@tauri-apps/api/core";
import type { Profile } from "@revisit/core";

export type Role = "owner" | "manager" | "staff";
export interface SessionInfo { user_id: number; name: string; role: Role }
export interface AppStatus {
  business_type: string;
  setup_complete: boolean;
  session: SessionInfo | null;
  idle_timeout_secs: number;
  audit_ok: boolean;
}
export type StatusOut = ({ state: "ready" } & AppStatus) | { state: "fatal"; code: string; message: string };
export interface UserSummary { id: number; name: string; role: Role; active: boolean }
export interface OwnerSetupChallenge { recovery_key: string; confirm_group: number }
export interface LoginResult { session: SessionInfo; lockouts_since_last_owner_login: number }
export interface AuditReport { ok: boolean; entries_checked: number; broken_at: number | null; reason: string | null }

export type ItemType = "product" | "service" | "membership";
export interface ItemInput {
  type: ItemType;
  name: string;
  category: string;
  pricePaise: number;
  isFree: boolean;
  gstRateBp: number;
  hsnSac: string | null;
  durationMin: number | null;
  validityDays: number | null;
  sessions: number | null;
  variants: string[];
  stock: number | null;
}
export interface Item extends ItemInput { id: number; active: boolean }
export interface FieldError { field: string; message: string }
export interface IndexedErrors { index: number; errors: FieldError[] }
export interface RowError { row: number; messages: string[] }
export interface ImportPreview { valid: ItemInput[]; errors: RowError[]; total_rows: number }

export type GstStatus = "unregistered" | "regular" | "composition";
export interface BusinessDetails {
  name: string;
  address: string;
  phone: string;
  invoicePrefix: string;
  gstStatus: GstStatus;
  gstin: string | null;
  legalName: string | null;
  stateCode: string;
  fyStartMonth: number;
}
export type PaymentMode = "cash" | "upi" | "card" | "other";
export interface BillingSettings {
  paymentModes: PaymentMode[];
  upiId: string | null;
  footer: string;
  roundToRupee: boolean;
  paperWidthMm: number;
  pricesIncludeTax?: boolean;
  allowWalkin?: boolean;
  staffDiscountCapBp?: number;
  managerDiscountCapBp?: number;
}
export interface MessagingSettings {
  mode: "assisted" | "automatic";
  ownerWhatsapp: string | null;
  quietStartMin: number;
  quietEndMin: number;
}
export interface SetupDraft {
  items: ItemInput[];
  business: BusinessDetails | null;
  billing: BillingSettings | null;
  messaging: MessagingSettings | null;
}
export interface GstMeta {
  config: { version: string; checked_on: string; current_rates_bp: number[]; legacy_rates_bp: number[] };
  states: { code: string; name: string }[];
}


// ---------------------------------------------------------------- Phase 3: billing

export type Discount = { kind: "none" } | { kind: "percent"; value: number } | { kind: "flat"; value: number };
export interface BillLineInput { itemId: number; variant: string | null; qty: number; discount: Discount; staffId: number | null }
export interface BillDraft { customerId: number | null; lines: BillLineInput[]; applyMilestone: number | null }
export interface PaymentInput { mode: PaymentMode; amountPaise: number; reference: string | null }
export interface SaveBillInput {
  draft: BillDraft;
  payments: PaymentInput[];
  expectedTotalPaise: number;
  approver: { userId: number; secret: string } | null;
}
export interface LineResult {
  grossPaise: number; discountPaise: number; lineDiscountPaise: number; taxablePaise: number;
  cgstPaise: number; sgstPaise: number; igstPaise: number; totalPaise: number;
}
export interface BillResult {
  lines: LineResult[];
  subtotalPaise: number; lineDiscountPaise: number; billDiscountPaise: number; discountPaise: number;
  taxablePaise: number; cgstPaise: number; sgstPaise: number; igstPaise: number; taxPaise: number;
  roundoffPaise: number; totalPaise: number; discountBp: number;
}
export interface LoyaltyOffer { visit: number; label: string; amountPaise: number }
export interface BillPreview {
  lines: { itemId: number; name: string; variant: string | null; unitPricePaise: number; qty: number; gstRateBp: number }[];
  calc: BillResult;
  docType: "tax_invoice" | "bill_of_supply";
  loyaltyOffer: LoyaltyOffer | null;
  loyaltyAppliedPaise: number;
  needsApproval: boolean;
  discountCapBp: number | null;
}
export interface SavedBill { id: number; number: string; totalPaise: number }
export interface CustomerInput {
  phone: string; name: string;
  dobDay: number | null; dobMonth: number | null; dobYear: number | null;
  anniversaryDay: number | null; anniversaryMonth: number | null;
  marketingConsent: boolean;
}
export interface CustomerSummary {
  id: number; name: string; phone: string; marketingConsent: boolean;
  pastVisits: number; visitNumber: number; visitedToday: boolean;
  lastVisit: string | null; daysSinceLastVisit: number | null; usualGapDays: number | null;
  totalSpendPaise: number | null; birthdayThisWeek: boolean; topTen: boolean;
}
export interface BillListItem {
  id: number; number: string; docType: string; createdAt: number; time: string;
  customerName: string | null; totalPaise: number; status: "final" | "cancelled"; userName: string;
}
export interface BillLineOut {
  name: string; variant: string | null; hsnSac: string | null; unitPricePaise: number; qty: number;
  grossPaise: number; discountPaise: number; taxablePaise: number; gstRateBp: number;
  cgstPaise: number; sgstPaise: number; igstPaise: number; staffName: string | null;
}
export interface BillDetail {
  id: number; number: string; docType: "tax_invoice" | "bill_of_supply" | "credit_note"; status: "final" | "cancelled";
  createdAt: number; date: string; time: string; customerName: string | null; customerPhone: string | null; userName: string;
  lines: BillLineOut[]; payments: { mode: PaymentMode; amountPaise: number }[];
  subtotalPaise: number; discountPaise: number; loyaltyPaise: number; taxablePaise: number;
  cgstPaise: number; sgstPaise: number; igstPaise: number; roundoffPaise: number; totalPaise: number;
  pricesIncludeTax: boolean; cancelsNumber: string | null; cancelledByNumber: string | null; cancelReason: string | null;
}
export interface Receipt {
  business: BusinessDetails; logo: string | null; footer: string; paperWidthMm: number; bill: BillDetail;
}
export interface UpiQr { link: string; size: number; modules: boolean[] }
export interface ParkedBill { id: number; label: string; createdAt: number; draft: unknown }
export interface Closing {
  openingPaise: number; expectedPaise: number; countedPaise: number; differencePaise: number;
  note: string; closedBy: string; closedAt: number;
}
export interface DayReport {
  date: string; bills: number; billsWithoutCustomer: number; salesPaise: number; creditNotes: number;
  refundsPaise: number; netSalesPaise: number; discountPaise: number; loyaltyPaise: number; loyaltyRewards: number;
  overrides: number; taxPaise: number; byMode: { mode: PaymentMode; amountPaise: number }[];
  cashInPaise: number; cashRefundsPaise: number;
  staleParked: { id: number; label: string; createdAt: number }[];
  loyaltyByStaff: { name: string; count: number; amountPaise: number }[];
  numberingGaps: { series: string; fy: string; missing: number[] }[];
  invoicesOk: boolean; closing: Closing | null;
}
export interface Reward { kind: "percent" | "flat" | "freeItem"; valueBp?: number; valuePaise?: number; maxPaise: number }
export interface LoyaltySettings {
  suggestionsEnabled: boolean;
  milestones: { visit: number; reward: Reward }[];
  everyN: { visit: number; reward: Reward } | null;
  minVisitPaise: number;
  showSpendToStaff: boolean;
}

export interface ApiError {
  code: string;
  message: string;
  fields?: FieldError[];
  items?: IndexedErrors[];
}

export function isApiError(e: unknown): e is ApiError {
  return typeof e === "object" && e !== null && "code" in e && "message" in e;
}
export function errorMessage(e: unknown): string {
  return isApiError(e) ? e.message : "Something went wrong. Please try again.";
}

export const api = {
  status: () => invoke<StatusOut>("app_status"),
  profile: () => invoke<Profile>("business_profile"),
  loginUsers: () => invoke<UserSummary[]>("login_users"),
  beginOwnerSetup: (name: string, secret: string) => invoke<OwnerSetupChallenge>("begin_owner_setup", { name, secret }),
  completeOwnerSetup: (group: string) => invoke<SessionInfo>("complete_owner_setup", { group }),
  cancelOwnerSetup: () => invoke<void>("cancel_owner_setup"),
  login: (userId: number, secret: string) => invoke<LoginResult>("login", { userId, secret }),
  logout: () => invoke<void>("logout"),
  heartbeat: () => invoke<boolean>("heartbeat"),
  reauth: (secret: string) => invoke<void>("reauth", { secret }),
  resetOwnerSecret: (recoveryKey: string, newSecret: string) =>
    invoke<void>("reset_owner_secret", { recoveryKey, newSecret }),
  listUsers: () => invoke<UserSummary[]>("list_users"),
  createUser: (name: string, role: Role, secret: string) => invoke<UserSummary>("create_user", { name, role, secret }),
  setUserActive: (userId: number, active: boolean) => invoke<void>("set_user_active", { userId, active }),
  setIdleTimeout: (secs: number) => invoke<void>("set_idle_timeout", { secs }),
  verifyAuditLog: () => invoke<AuditReport>("verify_audit_log"),

  setupDraft: () => invoke<{ draft: SetupDraft; logo: string | null }>("setup_draft"),
  setupSaveItems: (items: ItemInput[]) => invoke<void>("setup_save_items", { items }),
  setupSaveBusiness: (business: BusinessDetails) => invoke<BusinessDetails>("setup_save_business", { business }),
  setupSaveBilling: (billing: BillingSettings) => invoke<BillingSettings>("setup_save_billing", { billing }),
  setupSaveMessaging: (messaging: MessagingSettings) => invoke<MessagingSettings>("setup_save_messaging", { messaging }),
  setupParseImport: (text: string, currentNames: string[], defaultGstBp: number) =>
    invoke<ImportPreview>("setup_parse_import", { text, currentNames, defaultGstBp }),
  setupImportCsvFile: (currentNames: string[], defaultGstBp: number) =>
    invoke<ImportPreview | null>("setup_import_csv_file", { currentNames, defaultGstBp }),
  setupPickLogo: () => invoke<string | null>("setup_pick_logo"),
  setupClearLogo: () => invoke<void>("setup_clear_logo"),
  saveCsvTemplate: () => invoke<boolean>("save_csv_template"),
  gstMeta: () => invoke<GstMeta>("gst_meta"),

  catalogList: (includeInactive: boolean) => invoke<Item[]>("catalog_list", { includeInactive }),
  catalogCreate: (item: ItemInput) => invoke<Item>("catalog_create", { item }),
  catalogUpdate: (id: number, item: ItemInput) => invoke<Item>("catalog_update", { id, item }),
  catalogSetActive: (id: number, active: boolean) => invoke<void>("catalog_set_active", { id, active }),
  catalogParseImport: (text: string, defaultGstBp: number) => invoke<ImportPreview>("catalog_parse_import", { text, defaultGstBp }),
  catalogImportCsvFile: (defaultGstBp: number) => invoke<ImportPreview | null>("catalog_import_csv_file", { defaultGstBp }),
  catalogImport: (items: ItemInput[]) => invoke<number>("catalog_import", { items }),
  businessDetails: () => invoke<BusinessDetails | null>("business_details"),

  customerLookup: (phone: string) => invoke<CustomerSummary | null>("customer_lookup", { phone }),
  customerCreate: (customer: CustomerInput) => invoke<CustomerSummary>("customer_create", { customer }),
  consentText: () => invoke<string>("consent_text"),
  billPreview: (draft: BillDraft) => invoke<BillPreview>("bill_preview", { draft }),
  billSave: (input: SaveBillInput) => invoke<SavedBill>("bill_save", { input }),
  billsForDay: (date: string | null) => invoke<BillListItem[]>("bills_for_day", { date }),
  billDetail: (id: number) => invoke<BillDetail>("bill_detail", { id }),
  billCancel: (id: number, reason: string, refundMode: PaymentMode) => invoke<SavedBill>("bill_cancel", { id, reason, refundMode }),
  billPark: (label: string, draft: unknown) => invoke<number>("bill_park", { label, draft }),
  parkedList: () => invoke<ParkedBill[]>("parked_list"),
  parkedTake: (id: number) => invoke<unknown>("parked_take", { id }),
  dayReport: (date: string) => invoke<DayReport>("day_report", { date }),
  dayClose: (date: string, openingPaise: number, countedPaise: number, note: string) =>
    invoke<DayReport>("day_close", { date, openingPaise, countedPaise, note }),
  billingSettingsGet: () => invoke<BillingSettings>("billing_settings_get"),
  billingSettingsUpdate: (settings: BillingSettings) => invoke<BillingSettings>("billing_settings_update", { settings }),
  loyaltySettingsGet: () => invoke<LoyaltySettings>("loyalty_settings_get"),
  loyaltySettingsUpdate: (settings: LoyaltySettings) => invoke<LoyaltySettings>("loyalty_settings_update", { settings }),
  topItems: () => invoke<number[]>("top_items"),
  verifyInvoices: () => invoke<{ ok: boolean; checked: number; brokenAt: string | null }>("verify_invoices"),
  staffForBilling: () => invoke<[number, string][]>("staff_for_billing"),
  receipt: (id: number) => invoke<Receipt>("receipt", { id }),
  upiQr: (amountPaise: number) => invoke<UpiQr | null>("upi_qr", { amountPaise }),
};

/** Field-level errors from an API error, keyed by field name. */
export function fieldErrors(e: unknown): Record<string, string> {
  const out: Record<string, string> = {};
  if (isApiError(e) && e.fields) for (const f of e.fields) out[f.field] ??= f.message;
  return out;
}
