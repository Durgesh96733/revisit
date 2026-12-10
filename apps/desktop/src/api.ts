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
  backup_folder_set: boolean;
  backup_overdue: boolean;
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
  coversItemId?: number | null;
  lowStockAt?: number | null;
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
  allowOfferStacking?: boolean;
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
export interface BillLineInput { itemId: number; variant: string | null; qty: number; discount: Discount; staffId: number | null; useMembership: number | null }
export interface BillExtras { tableToken: string | null; followUpOn: string | null; alterationDue: string | null }
export interface GstBuyerInput { gstin: string; name: string; address: string }
export interface PosOverride { code: string; reason: string }
export interface BillDraft {
  customerId: number | null; lines: BillLineInput[]; applyMilestone: number | null; offerCode: string | null; extras: BillExtras;
  buyer?: GstBuyerInput | null; placeOfSupply?: PosOverride | null;
}
export interface GstPreview {
  posCode: string; posName: string; interState: boolean; posChanged: boolean;
  buyerStateName: string | null; checkGstinWarning: boolean;
}
export interface Membership {
  id: number; customerId: number; customerName: string; name: string; coversItemId: number | null;
  startOn: string; endOn: string; sessionsTotal: number | null; sessionsLeft: number | null;
  status: "active" | "frozen" | "cancelled"; frozenOn: string | null; usable: boolean; daysLeft: number;
}
export interface OfferChoice { code: string; label: string; validTo: string; amountPaise: number }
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
  offersAvailable: OfferChoice[];
  offerAppliedPaise: number;
  memberships: Membership[];
  needsApproval: boolean;
  discountCapBp: number | null;
  gst: GstPreview | null;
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
  gst: { gstin: string; name: string; address: string } | null;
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
  offerLabel: string | null; offerPaise: number; extras: BillExtras;
  cancelsDate: string | null; interState: boolean;
  gst: { posCode: string; posName: string; posReason: string | null; buyerGstin: string | null; buyerName: string | null; buyerAddress: string | null } | null;
}
export interface RateTotal { gstRateBp: number; taxablePaise: number; cgstPaise: number; sgstPaise: number; igstPaise: number }
export interface Receipt {
  business: BusinessDetails; stateName: string; logo: string | null; footer: string; paperWidthMm: number; bill: BillDetail;
  amountInWords: string; taxByRate: RateTotal[]; showReverseCharge: boolean; signatory: string;
}

// Phase 5b: GST
export interface Registration {
  id: number; status: GstStatus; gstin: string | null; legalName: string | null; tradeName: string;
  address: string; effectiveFrom: string; series: string;
}
export interface TaxSettings { largeTaxpayer: boolean; showReverseCharge: boolean; signatory: string }
export interface TaxOverview {
  current: Registration; pending: Registration | null; history: Registration[]; settings: TaxSettings;
  stateCode: string; today: string; lastBillDate: string | null; usedSeries: string[];
  einvoiceTurnoverLabel: string; largeTurnoverLabel: string;
}
export interface TaxChangeInput {
  status: GstStatus; gstin: string | null; legalName: string | null; tradeName: string; address: string;
  effectiveFrom: string; series: string;
}
export interface MissingHsn { itemId: number; name: string; hsnSac: string | null; problem: string }
export interface HsnSuggestion { code: string; desc: string }
export interface GstTot { taxablePaise: number; igstPaise: number; cgstPaise: number; sgstPaise: number }
export interface GstSummary {
  from: string; to: string; status: GstStatus; gstin: string | null;
  sections: { section: string; count: number; tot: GstTot }[];
  gstr3b: { outwardTaxable: GstTot; nilExemptPaise: number; interstateUnregistered: { posCode: string; posName: string; taxablePaise: number; igstPaise: number }[] } | null;
  registerNet: GstTot; compositionTurnoverPaise: number | null;
  issues: { level: "error" | "warning"; kind: string; message: string }[];
  filed: boolean; canFile: boolean; filings: { from: string; to: string; filedAt: number }[];
}
export type GstExportKind = "gstr1Json" | "gstr1Xlsx" | "gstr3b" | "registers" | "pack";

// Phase 6: backups, restore, merge, updates
export interface BackupStatus { folder: string | null; lastOkAt: number | null; lastError: string | null; overdue: boolean; retentionYears: number }
export interface CompareReport {
  createdDate: string;
  sameShop: boolean;
  recordsChecked: number;
  changed: number;
  missing: number;
  problems: string[];
  ok: boolean;
}

export interface BackupSummary {
  createdAt: number; createdDate: string; schemaVersion: number; appVersion: string; businessName: string;
  bills: number; customers: number; lastBillDate: string | null;
  billsOnlyHere: number;
  sameShop: boolean;
}
export interface DuplicatePair { a: DupCustomer; b: DupCustomer }
export interface DupCustomer { id: number; name: string; phone: string; visits: number }
export interface UpdateInfo { enabled: boolean; current: string; available: string | null; notes: string | null }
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

// ---------------------------------------------------------------- Phase 4: retention + messaging

export type CustomerStatus = "new" | "active" | "atRisk" | "overdue" | "lapsed";
export type CustomerFilter = "all" | "regular" | "atRisk" | "overdue" | "lapsed" | "birthdays" | "noConsent";
export type MessageKind = "winback" | "birthday" | "anniversary" | "report" | "renewal" | "appointment" | "followup" | "alteration";
export interface QueueItem {
  id: number; customerId: number | null; name: string; phone: string; kind: MessageKind; body: string;
  status: "queued" | "opened" | "sent" | "skipped" | "failed" | "cancelled"; mode: "assisted" | "cloud" | null;
  error: string | null; dueOn: string;
}
export interface QueueView {
  items: QueueItem[]; mode: "assisted" | "automatic"; quietNow: boolean; quietMessage: string | null;
  sentToday: number; dailyCap: number; cloudPaused: string | null;
  plan: { winbacks: number; birthdays: number; anniversaries: number; capped: boolean };
}
export interface CloudSendSummary { sent: number; failed: number; retryLater: number; stopped: string | null }
export interface AtRiskRow {
  customerId: number; name: string; phone: string; lastVisit: string; daysSince: number; usualGapDays: number | null;
  totalSpendPaise: number; status: CustomerStatus;
}
export interface WeeklyReport {
  date: string; atRisk: AtRiskRow[]; overdueCount: number; lapsedCount: number; nudgesSent: number; cameBack: number;
  revenueRecoveredPaise: number; revenueRecovered30dPaise: number;
  upcoming: { customerId: number; name: string; kind: MessageKind; date: string }[];
  cloudSentThisMonth: number;
}
export interface Metrics {
  visitCount: number; lastVisit: string | null; daysSince: number | null; medianGapDays: number | null;
  expectedNext: string | null; overdueAfterDays: number | null; regular: boolean; status: CustomerStatus;
}
export interface CustomerRow {
  id: number; name: string; phone: string; status: CustomerStatus; regular: boolean; visits: number;
  lastVisit: string | null; totalSpendPaise: number | null; consent: boolean; optedOut: boolean; birthdayThisWeek: boolean;
}
export interface CustomerProfile {
  id: number; name: string; phone: string; dobDay: number | null; dobMonth: number | null; dobYear: number | null;
  anniversaryDay: number | null; anniversaryMonth: number | null; notes: string; consent: boolean; optedOut: boolean;
  metrics: Metrics; totalSpendPaise: number | null;
  timeline: { date: string; source: "invoice" | "checkin"; billNumber: string | null; totalPaise: number | null }[];
  offers: { code: string; kind: string; label: string; validFrom: string; validTo: string; state: "open" | "used" | "expired" | "cancelled" }[];
  messages: { kind: MessageKind; status: string; dueOn: string; sentAt: number | null }[];
  consentHistory: { consent: boolean; source: string; textVersion: string | null; by: string | null; at: number }[];
}
export interface CustomerEdit {
  name: string; dobDay: number | null; dobMonth: number | null; dobYear: number | null;
  anniversaryDay: number | null; anniversaryMonth: number | null; notes: string;
}
export interface OfferTemplate { label: string; reward: Reward; validityDays: number }
export interface Occasion { enabled: boolean; daysBefore: number; offer: OfferTemplate | null; template: string }
export interface RetentionSettings {
  regularWindowDays: number; regularMinVisits: number; overdueDays: number | null; minGapFloorDays: number;
  nudgeGapDays: number; maxNudges: number; lapseAfterDays: number; dailyCap: number;
  winbackEnabled: boolean; winbackOffer: OfferTemplate | null; winbackTemplate: string;
  birthday: Occasion; anniversary: Occasion; reportWeekday: number; reportToOwner: boolean;
}
export interface CloudConfig {
  phoneNumberId: string; wabaId: string; language: string; templateWinback: string; templateBirthday: string;
  templateAnniversary: string; templateReport: string; templateReminder?: string; tokenHint: string; pausedReason: string | null;
}
export interface CloudSetup {
  phoneNumberId: string; wabaId: string; language: string; templateWinback: string; templateBirthday: string;
  templateAnniversary: string; templateReport: string; templateReminder: string; token: string;
}

// ---------------------------------------------------------------- Phase 5: modules + reports

export interface Appointment {
  id: number; customerId: number; customerName: string; customerPhone: string | null; itemName: string | null;
  staffName: string | null; staffId: number | null; startsAt: number; time: string; durationMin: number;
  status: "booked" | "done" | "cancelled" | "no_show";
}
export interface AppointmentInput {
  customerId: number; itemId: number | null; staffId: number | null; date: string; startMin: number; durationMin: number | null;
}
export interface StockRow { itemId: number; name: string; variant: string | null; stock: number; lowStockAt: number | null; low: boolean }
export type ReportKind =
  | "salesByDay" | "salesByItem" | "salesByStaff" | "salesByUser" | "paymentModes" | "gstByRate" | "hsnSummary"
  | "discounts" | "newCustomers" | "stockMovements" | "customerList";
export interface ReportTable {
  title: string; from: string; to: string;
  columns: { label: string; kind: "text" | "int" | "money" | "rate" }[];
  rows: (string | number)[][];
  totals: (number | null)[];
}
export interface Dashboard {
  date: string; salesPaise: number; bills: number; newCustomers: number; returningCustomers: number; walkinBp: number;
  regulars: number; atRisk: number; winbacks30d: number; cameBack30d: number; recoveredMonthPaise: number;
  recoveredAllTimePaise: number; lowStock: number; membershipsExpiring7d: number; appointmentsToday: number; messagesWaiting: number;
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

  messagesQueue: () => invoke<QueueView>("messages_queue"),
  messageOpen: (id: number) => invoke<void>("message_open", { id }),
  messageMark: (id: number, sent: boolean) => invoke<void>("message_mark", { id, sent }),
  messagesSendDue: () => invoke<CloudSendSummary>("messages_send_due"),
  weeklyReport: () => invoke<WeeklyReport>("weekly_report"),
  openChat: (customerId: number) => invoke<void>("open_chat", { customerId }),
  retentionSettingsGet: () => invoke<RetentionSettings>("retention_settings_get"),
  retentionSettingsUpdate: (settings: RetentionSettings) => invoke<RetentionSettings>("retention_settings_update", { settings }),
  messagingSettingsGet: () => invoke<{ settings: MessagingSettings; cloud: CloudConfig | null }>("messaging_settings_get"),
  messagingSettingsUpdate: (settings: MessagingSettings) => invoke<MessagingSettings>("messaging_settings_update", { settings }),
  cloudConnect: (setup: CloudSetup) => invoke<CloudConfig>("cloud_connect", { setup }),
  cloudDisconnect: () => invoke<void>("cloud_disconnect"),
  customersList: (filter: CustomerFilter, query: string) => invoke<CustomerRow[]>("customers_list", { filter, query }),
  customerProfile: (id: number) => invoke<CustomerProfile>("customer_profile", { id }),
  customerUpdate: (id: number, edit: CustomerEdit) => invoke<void>("customer_update", { id, edit }),
  customerSetConsent: (id: number, consent: boolean) => invoke<void>("customer_set_consent", { id, consent }),
  customerErase: (id: number) => invoke<void>("customer_erase", { id }),
  customerCheckin: (phone: string) => invoke<CustomerSummary>("customer_checkin", { phone }),

  membershipsFor: (customerId: number) => invoke<Membership[]>("memberships_for", { customerId }),
  membershipsExpiring: () => invoke<Membership[]>("memberships_expiring"),
  membershipFreeze: (id: number, freeze: boolean) => invoke<void>("membership_freeze", { id, freeze }),
  appointmentsForDay: (date: string) => invoke<Appointment[]>("appointments_for_day", { date }),
  appointmentBook: (appointment: AppointmentInput) => invoke<number>("appointment_book", { appointment }),
  appointmentSetStatus: (id: number, status: Appointment["status"]) => invoke<void>("appointment_set_status", { id, status }),
  stockList: () => invoke<StockRow[]>("stock_list"),
  stockAdjust: (itemId: number, variant: string | null, count: number, note: string) => invoke<void>("stock_adjust", { itemId, variant, count, note }),
  lastOrder: (customerId: number) => invoke<[number, string | null, number][]>("last_order", { customerId }),
  dashboard: () => invoke<Dashboard>("dashboard"),
  report: (kind: ReportKind, from: string, to: string) => invoke<ReportTable>("report", { kind, from, to }),
  reportExport: (kind: ReportKind, from: string, to: string, format: "csv" | "xlsx") => invoke<boolean>("report_export", { kind, from, to, format }),
  myDay: () => invoke<ReportTable>("my_day"),
  taxOverview: () => invoke<TaxOverview>("tax_overview"),
  taxChange: (input: TaxChangeInput) => invoke<Registration>("tax_change", { input }),
  taxWithdraw: (id: number) => invoke<void>("tax_withdraw", { id }),
  taxSettingsUpdate: (settings: TaxSettings) => invoke<TaxSettings>("tax_settings_update", { settings }),
  gstItemsMissingHsn: () => invoke<MissingHsn[]>("gst_items_missing_hsn"),
  hsnSuggestions: () => invoke<HsnSuggestion[]>("hsn_suggestions"),
  gstSummary: (from: string, to: string) => invoke<GstSummary>("gst_summary", { from, to }),
  gstExport: (kind: GstExportKind, from: string, to: string, password: string | null) => invoke<boolean>("gst_export", { kind, from, to, password }),
  gstMarkFiled: (from: string, to: string) => invoke<void>("gst_mark_filed", { from, to }),
  gstMenu: () => invoke<boolean>("gst_menu"),
  backupStatus: () => invoke<BackupStatus>("backup_status"),
  backupChooseFolder: () => invoke<BackupStatus | null>("backup_choose_folder"),
  backupNow: () => invoke<string>("backup_now"),
  backupSetRetention: (years: number) => invoke<BackupStatus>("backup_set_retention", { years }),
  backupPickFile: () => invoke<{ name: string; bytes: number } | null>("backup_pick_file"),
  backupInspect: (recoveryKey: string) => invoke<BackupSummary>("backup_inspect", { recoveryKey }),
  backupRestore: (recoveryKey: string) => invoke<BackupSummary>("backup_restore", { recoveryKey }),
  backupCompare: (recoveryKey: string) => invoke<CompareReport>("backup_compare", { recoveryKey }),
  setAsideUnreadable: () => invoke<void>("app_set_aside_unreadable"),
  customerDuplicates: () => invoke<DuplicatePair[]>("customer_duplicates"),
  customerMerge: (keep: number, remove: number) => invoke<CustomerSummary>("customer_merge", { keep, remove }),
  updateCheck: () => invoke<UpdateInfo>("update_check"),
  updateInstall: () => invoke<void>("update_install"),
};

/** Field-level errors from an API error, keyed by field name. */
export function fieldErrors(e: unknown): Record<string, string> {
  const out: Record<string, string> = {};
  if (isApiError(e) && e.fields) for (const f of e.fields) out[f.field] ??= f.message;
  return out;
}
