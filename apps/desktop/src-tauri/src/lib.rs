//! Tauri shell. Commands are thin wrappers: every rule (roles, lockout,
//! audit) lives in `revisit_core::Core`. Commands that hash PINs run on a
//! blocking thread so the window never freezes.

mod cloud;
mod files;
mod keys;
mod maint;

use revisit_core::app::{AppStatus, LoginResult, OwnerSetupChallenge, SessionInfo, UserSummary};
use revisit_core::audit::AuditReport;
use revisit_core::billing::{
    BillDetail, BillDraft, BillListItem, BillPreview, ChainReport, DayReport, LoyaltySettings,
    ParkedBill, SaveBillInput, SavedBill,
};
use revisit_core::catalog::{ImportPreview, Item, ItemInput, MAX_IMPORT_BYTES};
use revisit_core::crm::{CustomerEdit, CustomerFilter, CustomerProfile, CustomerRow};
use revisit_core::customers::{CustomerInput, CustomerSummary};
use revisit_core::gst::HsnSuggestion;
use revisit_core::gstr::{GstExport, GstSummary};
use revisit_core::messaging::CloudTransport;
use revisit_core::modules::{Appointment, AppointmentInput, Membership, StockRow};
use revisit_core::receipt::{Receipt, UpiQr};
use revisit_core::reports::{Dashboard, ExportFormat, ReportKind, Table};
use revisit_core::retention::{
    CloudConfig, CloudSendSummary, CloudSetup, QueueView, RetentionSettings, SecretStore,
    WeeklyReport,
};
use revisit_core::setup::{
    BillingSettings, BusinessDetails, MessagingSettings, PaymentMode, SetupDraft,
};
use revisit_core::tax::{MissingHsn, Registration, TaxChangeInput, TaxOverview, TaxSettings};
use revisit_core::{AppError, AppResult, BusinessType, Core, Role};
use serde::Serialize;
use std::sync::Arc;
use tauri::{Manager, Url};

/// Business type baked in at build time (see build.rs).
pub const BUSINESS_TYPE: &str = env!("REVISIT_BUSINESS_TYPE");
const PROFILE_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../profiles/",
    env!("REVISIT_BUSINESS_TYPE"),
    ".json"
));

// Hard caps on IPC string inputs, before any hashing or DB work.
const MAX_SECRET: usize = 256;
const MAX_NAME: usize = 200;
const MAX_RECOVERY: usize = 100;

fn cap(s: &str, max: usize) -> AppResult<()> {
    if s.len() > max {
        Err(AppError::validation("That input is too long."))
    } else {
        Ok(())
    }
}

/// WhatsApp Cloud API plumbing (token store and HTTPS transport).
struct Messaging {
    secrets: Arc<dyn SecretStore>,
    transport: Arc<dyn CloudTransport>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MessagingInfo {
    settings: MessagingSettings,
    cloud: Option<CloudConfig>,
}

/// The open core, or why it couldn't be opened. Replaceable so a damaged
/// or unreadable database can be set aside and a backup restored.
struct AppCore {
    slot: std::sync::RwLock<CoreSlot>,
    data_dir: Option<std::path::PathBuf>,
}

struct CoreSlot {
    core: Option<Arc<Core>>,
    open_error: Option<(&'static str, String)>,
}

impl AppCore {
    fn get(&self) -> AppResult<Arc<Core>> {
        self.slot
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .core
            .clone()
            .ok_or_else(|| AppError::Internal("core not open".into()))
    }
}

async fn blocking<T: Send + 'static>(
    state: &AppCore,
    f: impl FnOnce(&Core) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let core = state.get()?;
    tauri::async_runtime::spawn_blocking(move || f(&core))
        .await
        .map_err(|_| AppError::Internal("task failed".into()))?
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum StatusOut {
    Ready(AppStatus),
    Fatal { code: &'static str, message: String },
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn app_status(state: tauri::State<'_, AppCore>) -> StatusOut {
    let slot = state.slot.read().unwrap_or_else(|p| p.into_inner());
    match (&slot.core, &slot.open_error) {
        (Some(c), _) => match c.status() {
            Ok(s) => StatusOut::Ready(s),
            Err(e) => StatusOut::Fatal {
                code: e.code(),
                message: e.to_string(),
            },
        },
        (None, Some((code, message))) => StatusOut::Fatal {
            code,
            message: message.clone(),
        },
        (None, None) => StatusOut::Fatal {
            code: "internal",
            message: "Not started.".into(),
        },
    }
}

#[tauri::command]
fn business_profile() -> serde_json::Value {
    serde_json::from_str(PROFILE_JSON).expect("profile JSON is validated in CI")
}

#[tauri::command]
fn login_users(state: tauri::State<'_, AppCore>) -> AppResult<Vec<UserSummary>> {
    state.get()?.login_users()
}

#[tauri::command]
async fn begin_owner_setup(
    state: tauri::State<'_, AppCore>,
    name: String,
    secret: String,
) -> AppResult<OwnerSetupChallenge> {
    cap(&name, MAX_NAME)?;
    cap(&secret, MAX_SECRET)?;
    blocking(&state, move |c| c.begin_owner_setup(&name, &secret)).await
}

#[tauri::command]
async fn complete_owner_setup(
    state: tauri::State<'_, AppCore>,
    group: String,
) -> AppResult<SessionInfo> {
    cap(&group, 32)?;
    blocking(&state, move |c| c.complete_owner_setup(&group)).await
}

#[tauri::command]
fn cancel_owner_setup(state: tauri::State<'_, AppCore>) -> AppResult<()> {
    state.get()?.cancel_owner_setup();
    Ok(())
}

#[tauri::command]
async fn login(
    state: tauri::State<'_, AppCore>,
    user_id: i64,
    secret: String,
) -> AppResult<LoginResult> {
    cap(&secret, MAX_SECRET)?;
    blocking(&state, move |c| c.login(user_id, &secret)).await
}

#[tauri::command]
fn logout(state: tauri::State<'_, AppCore>) -> AppResult<()> {
    state.get()?.logout();
    Ok(())
}

#[tauri::command]
fn heartbeat(state: tauri::State<'_, AppCore>) -> AppResult<bool> {
    Ok(state.get()?.heartbeat())
}

#[tauri::command]
async fn reauth(state: tauri::State<'_, AppCore>, secret: String) -> AppResult<()> {
    cap(&secret, MAX_SECRET)?;
    blocking(&state, move |c| c.reauth(&secret)).await
}

#[tauri::command]
async fn reset_owner_secret(
    state: tauri::State<'_, AppCore>,
    recovery_key: String,
    new_secret: String,
) -> AppResult<()> {
    cap(&recovery_key, MAX_RECOVERY)?;
    cap(&new_secret, MAX_SECRET)?;
    blocking(&state, move |c| {
        c.reset_owner_secret(&recovery_key, &new_secret)
    })
    .await
}

#[tauri::command]
fn list_users(state: tauri::State<'_, AppCore>) -> AppResult<Vec<UserSummary>> {
    state.get()?.list_users()
}

#[tauri::command]
async fn create_user(
    state: tauri::State<'_, AppCore>,
    name: String,
    role: Role,
    secret: String,
) -> AppResult<UserSummary> {
    cap(&name, MAX_NAME)?;
    cap(&secret, MAX_SECRET)?;
    blocking(&state, move |c| c.create_user(&name, role, &secret)).await
}

#[tauri::command]
fn set_user_active(state: tauri::State<'_, AppCore>, user_id: i64, active: bool) -> AppResult<()> {
    state.get()?.set_user_active(user_id, active)
}

#[tauri::command]
fn set_idle_timeout(state: tauri::State<'_, AppCore>, secs: u64) -> AppResult<()> {
    state.get()?.set_idle_timeout(secs)
}

#[tauri::command]
async fn verify_audit_log(state: tauri::State<'_, AppCore>) -> AppResult<AuditReport> {
    blocking(&state, |c| c.verify_audit_log()).await
}

// ---------------------------------------------------------------- setup wizard (steps 1–4)

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetupDraftOut {
    draft: SetupDraft,
    logo: Option<String>,
}

#[tauri::command]
fn setup_draft(state: tauri::State<'_, AppCore>) -> AppResult<SetupDraftOut> {
    let (draft, logo) = state.get()?.setup_draft()?;
    Ok(SetupDraftOut { draft, logo })
}

#[tauri::command]
async fn setup_save_items(
    state: tauri::State<'_, AppCore>,
    items: Vec<ItemInput>,
) -> AppResult<()> {
    blocking(&state, move |c| c.setup_save_items(items)).await
}

#[tauri::command]
fn setup_save_business(
    state: tauri::State<'_, AppCore>,
    business: BusinessDetails,
) -> AppResult<BusinessDetails> {
    state.get()?.setup_save_business(business)
}

#[tauri::command]
fn setup_save_billing(
    state: tauri::State<'_, AppCore>,
    billing: BillingSettings,
) -> AppResult<BillingSettings> {
    state.get()?.setup_save_billing(billing)
}

#[tauri::command]
fn setup_save_messaging(
    state: tauri::State<'_, AppCore>,
    messaging: MessagingSettings,
) -> AppResult<MessagingSettings> {
    state.get()?.setup_save_messaging(messaging)
}

#[tauri::command]
async fn setup_parse_import(
    state: tauri::State<'_, AppCore>,
    text: String,
    current_names: Vec<String>,
    default_gst_bp: i64,
) -> AppResult<ImportPreview> {
    cap(&text, MAX_IMPORT_BYTES)?;
    blocking(&state, move |c| {
        c.setup_parse_import(&text, &current_names, default_gst_bp)
    })
    .await
}

#[tauri::command]
async fn setup_import_csv_file(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
    current_names: Vec<String>,
    default_gst_bp: i64,
) -> AppResult<Option<ImportPreview>> {
    state.get()?.setup_draft()?; // refuse after setup, before opening a dialog
    let Some(bytes) = files::pick_and_read(
        &window,
        "Import items from CSV",
        "CSV file",
        &["csv", "txt"],
        MAX_IMPORT_BYTES,
    )
    .await?
    else {
        return Ok(None);
    };
    let text = files::utf8(bytes)?;
    blocking(&state, move |c| {
        c.setup_parse_import(&text, &current_names, default_gst_bp)
    })
    .await
    .map(Some)
}

#[tauri::command]
async fn setup_pick_logo(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
) -> AppResult<Option<String>> {
    state.get()?.setup_draft()?;
    let Some(bytes) = files::pick_and_read(
        &window,
        "Choose your logo",
        "PNG or JPG image",
        &["png", "jpg", "jpeg"],
        revisit_core::setup::MAX_LOGO_INPUT,
    )
    .await?
    else {
        return Ok(None);
    };
    blocking(&state, move |c| c.setup_set_logo(&bytes))
        .await
        .map(Some)
}

#[tauri::command]
fn setup_clear_logo(state: tauri::State<'_, AppCore>) -> AppResult<()> {
    state.get()?.setup_clear_logo()
}

#[tauri::command]
async fn save_csv_template(window: tauri::WebviewWindow) -> AppResult<bool> {
    files::save_text(
        &window,
        "Save CSV template",
        "revisit-items-template.csv",
        "csv",
        revisit_core::catalog::csv_template(),
    )
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GstMeta {
    config: &'static revisit_core::gst::GstConfig,
    states: Vec<&'static revisit_core::gst::State>,
}

#[tauri::command]
fn gst_meta() -> GstMeta {
    GstMeta {
        config: revisit_core::gst::config(),
        states: revisit_core::gst::STATES
            .iter()
            .filter(|s| !s.legacy)
            .collect(),
    }
}

// ---------------------------------------------------------------- catalog

#[tauri::command]
fn catalog_list(state: tauri::State<'_, AppCore>, include_inactive: bool) -> AppResult<Vec<Item>> {
    state.get()?.catalog_list(include_inactive)
}

#[tauri::command]
fn catalog_create(state: tauri::State<'_, AppCore>, item: ItemInput) -> AppResult<Item> {
    state.get()?.catalog_create(item)
}

#[tauri::command]
fn catalog_update(state: tauri::State<'_, AppCore>, id: i64, item: ItemInput) -> AppResult<Item> {
    state.get()?.catalog_update(id, item)
}

#[tauri::command]
fn catalog_set_active(state: tauri::State<'_, AppCore>, id: i64, active: bool) -> AppResult<()> {
    state.get()?.catalog_set_active(id, active)
}

#[tauri::command]
async fn catalog_parse_import(
    state: tauri::State<'_, AppCore>,
    text: String,
    default_gst_bp: i64,
) -> AppResult<ImportPreview> {
    cap(&text, MAX_IMPORT_BYTES)?;
    blocking(&state, move |c| {
        c.catalog_parse_import(&text, default_gst_bp)
    })
    .await
}

#[tauri::command]
async fn catalog_import_csv_file(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
    default_gst_bp: i64,
) -> AppResult<Option<ImportPreview>> {
    // Check the role before showing a dialog (parse_import re-checks).
    state
        .get()?
        .require(revisit_core::Permission::EditCatalog)?;
    let Some(bytes) = files::pick_and_read(
        &window,
        "Import items from CSV",
        "CSV file",
        &["csv", "txt"],
        MAX_IMPORT_BYTES,
    )
    .await?
    else {
        return Ok(None);
    };
    let text = files::utf8(bytes)?;
    blocking(&state, move |c| {
        c.catalog_parse_import(&text, default_gst_bp)
    })
    .await
    .map(Some)
}

#[tauri::command]
async fn catalog_import(
    state: tauri::State<'_, AppCore>,
    items: Vec<ItemInput>,
) -> AppResult<usize> {
    blocking(&state, move |c| c.catalog_import(items)).await
}

#[tauri::command]
fn business_details(state: tauri::State<'_, AppCore>) -> AppResult<Option<BusinessDetails>> {
    state.get()?.business_details()
}

// ---------------------------------------------------------------- Phase 3: billing

#[tauri::command]
fn customer_lookup(
    state: tauri::State<'_, AppCore>,
    phone: String,
) -> AppResult<Option<CustomerSummary>> {
    cap(&phone, 40)?;
    state.get()?.customer_lookup(&phone)
}

#[tauri::command]
fn customer_create(
    state: tauri::State<'_, AppCore>,
    customer: CustomerInput,
) -> AppResult<CustomerSummary> {
    cap(&customer.name, MAX_NAME)?;
    cap(&customer.phone, 40)?;
    state.get()?.customer_create(customer)
}

#[tauri::command]
fn consent_text(state: tauri::State<'_, AppCore>) -> AppResult<&'static str> {
    Ok(state.get()?.consent_text())
}

#[tauri::command]
fn bill_preview(state: tauri::State<'_, AppCore>, draft: BillDraft) -> AppResult<BillPreview> {
    state.get()?.bill_preview(&draft)
}

#[tauri::command]
async fn bill_save(state: tauri::State<'_, AppCore>, input: SaveBillInput) -> AppResult<SavedBill> {
    if let Some(a) = &input.approver {
        cap(&a.secret, MAX_SECRET)?;
    }
    blocking(&state, move |c| c.bill_save(&input)).await
}

#[tauri::command]
fn bills_for_day(
    state: tauri::State<'_, AppCore>,
    date: Option<String>,
) -> AppResult<Vec<BillListItem>> {
    state.get()?.bills_for_day(date.as_deref())
}

#[tauri::command]
fn bill_detail(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<BillDetail> {
    state.get()?.bill_detail(id)
}

#[tauri::command]
fn bill_cancel(
    state: tauri::State<'_, AppCore>,
    id: i64,
    reason: String,
    refund_mode: PaymentMode,
) -> AppResult<SavedBill> {
    cap(&reason, 1000)?;
    state.get()?.bill_cancel(id, &reason, refund_mode)
}

#[tauri::command]
fn bill_park(
    state: tauri::State<'_, AppCore>,
    label: String,
    draft: serde_json::Value,
) -> AppResult<i64> {
    cap(&label, MAX_NAME)?;
    state.get()?.bill_park(&label, draft)
}

#[tauri::command]
fn parked_list(state: tauri::State<'_, AppCore>) -> AppResult<Vec<ParkedBill>> {
    state.get()?.parked_list()
}

#[tauri::command]
fn parked_take(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<serde_json::Value> {
    state.get()?.parked_take(id)
}

#[tauri::command]
fn day_report(state: tauri::State<'_, AppCore>, date: String) -> AppResult<DayReport> {
    cap(&date, 20)?;
    state.get()?.day_report(&date)
}

#[tauri::command]
fn day_close(
    state: tauri::State<'_, AppCore>,
    date: String,
    opening_paise: i64,
    counted_paise: i64,
    note: String,
) -> AppResult<DayReport> {
    cap(&date, 20)?;
    cap(&note, 2000)?;
    state
        .get()?
        .day_close(&date, opening_paise, counted_paise, &note)
}

#[tauri::command]
fn billing_settings_get(state: tauri::State<'_, AppCore>) -> AppResult<BillingSettings> {
    state.get()?.billing_settings_get()
}

#[tauri::command]
fn billing_settings_update(
    state: tauri::State<'_, AppCore>,
    settings: BillingSettings,
) -> AppResult<BillingSettings> {
    state.get()?.billing_settings_update(settings)
}

#[tauri::command]
fn loyalty_settings_get(state: tauri::State<'_, AppCore>) -> AppResult<LoyaltySettings> {
    state.get()?.loyalty_settings_get()
}

#[tauri::command]
fn loyalty_settings_update(
    state: tauri::State<'_, AppCore>,
    settings: LoyaltySettings,
) -> AppResult<LoyaltySettings> {
    state.get()?.loyalty_settings_update(settings)
}

#[tauri::command]
fn top_items(state: tauri::State<'_, AppCore>) -> AppResult<Vec<i64>> {
    state.get()?.top_items(12)
}

#[tauri::command]
fn verify_invoices(state: tauri::State<'_, AppCore>) -> AppResult<ChainReport> {
    state.get()?.verify_invoices()
}

#[tauri::command]
fn staff_for_billing(state: tauri::State<'_, AppCore>) -> AppResult<Vec<(i64, String)>> {
    state.get()?.staff_for_billing()
}

#[tauri::command]
fn upi_qr(state: tauri::State<'_, AppCore>, amount_paise: i64) -> AppResult<Option<UpiQr>> {
    state.get()?.upi_qr(amount_paise)
}

#[tauri::command]
fn receipt(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<Receipt> {
    state.get()?.receipt(id)
}

// ---------------------------------------------------------------- Phase 4: retention + messaging

#[tauri::command]
fn messages_queue(state: tauri::State<'_, AppCore>) -> AppResult<QueueView> {
    state.get()?.messages_queue()
}

#[tauri::command]
fn message_open(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<()> {
    let link = state.get()?.message_open(id)?;
    cloud::open_wa(&link).map_err(AppError::Validation)
}

#[tauri::command]
fn message_mark(state: tauri::State<'_, AppCore>, id: i64, sent: bool) -> AppResult<()> {
    state.get()?.message_mark(id, sent)
}

#[tauri::command]
async fn messages_send_due(
    state: tauri::State<'_, AppCore>,
    msg: tauri::State<'_, Messaging>,
) -> AppResult<CloudSendSummary> {
    let secrets = msg.secrets.clone();
    let transport = msg.transport.clone();
    blocking(&state, move |c| {
        c.messages_send_due(transport.as_ref(), secrets.as_ref())
    })
    .await
}

#[tauri::command]
fn weekly_report(state: tauri::State<'_, AppCore>) -> AppResult<WeeklyReport> {
    state.get()?.weekly_report()
}

#[tauri::command]
fn open_chat(state: tauri::State<'_, AppCore>, customer_id: i64) -> AppResult<()> {
    let link = state.get()?.customer_chat_link(customer_id)?;
    cloud::open_wa(&link).map_err(AppError::Validation)
}

#[tauri::command]
fn retention_settings_get(state: tauri::State<'_, AppCore>) -> AppResult<RetentionSettings> {
    state.get()?.retention_settings_get()
}

#[tauri::command]
fn retention_settings_update(
    state: tauri::State<'_, AppCore>,
    settings: RetentionSettings,
) -> AppResult<RetentionSettings> {
    state.get()?.retention_settings_update(settings)
}

#[tauri::command]
fn messaging_settings_get(state: tauri::State<'_, AppCore>) -> AppResult<MessagingInfo> {
    let (settings, cloud) = state.get()?.messaging_settings_get()?;
    Ok(MessagingInfo { settings, cloud })
}

#[tauri::command]
fn messaging_settings_update(
    state: tauri::State<'_, AppCore>,
    settings: MessagingSettings,
) -> AppResult<MessagingSettings> {
    state.get()?.messaging_settings_update(settings)
}

#[tauri::command]
async fn cloud_connect(
    state: tauri::State<'_, AppCore>,
    msg: tauri::State<'_, Messaging>,
    setup: CloudSetup,
) -> AppResult<CloudConfig> {
    cap(&setup.token, 2048)?;
    let secrets = msg.secrets.clone();
    let transport = msg.transport.clone();
    blocking(&state, move |c| {
        c.cloud_connect(setup, transport.as_ref(), secrets.as_ref())
    })
    .await
}

#[tauri::command]
fn cloud_disconnect(
    state: tauri::State<'_, AppCore>,
    msg: tauri::State<'_, Messaging>,
) -> AppResult<()> {
    state.get()?.cloud_disconnect(msg.secrets.as_ref())
}

#[tauri::command]
fn customers_list(
    state: tauri::State<'_, AppCore>,
    filter: CustomerFilter,
    query: String,
) -> AppResult<Vec<CustomerRow>> {
    cap(&query, 80)?;
    state.get()?.customers_list(filter, &query)
}

#[tauri::command]
fn customer_profile(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<CustomerProfile> {
    state.get()?.customer_profile(id)
}

#[tauri::command]
fn customer_update(state: tauri::State<'_, AppCore>, id: i64, edit: CustomerEdit) -> AppResult<()> {
    cap(&edit.name, MAX_NAME)?;
    cap(&edit.notes, 2000)?;
    state.get()?.customer_update(id, edit)
}

#[tauri::command]
fn customer_set_consent(state: tauri::State<'_, AppCore>, id: i64, consent: bool) -> AppResult<()> {
    state.get()?.customer_set_consent(id, consent)
}

#[tauri::command]
fn customer_erase(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<()> {
    state.get()?.customer_erase(id)
}

#[tauri::command]
fn customer_checkin(state: tauri::State<'_, AppCore>, phone: String) -> AppResult<CustomerSummary> {
    cap(&phone, 40)?;
    state.get()?.customer_checkin(&phone)
}

// ---------------------------------------------------------------- Phase 5: modules + reports

#[tauri::command]
fn memberships_for(
    state: tauri::State<'_, AppCore>,
    customer_id: i64,
) -> AppResult<Vec<Membership>> {
    state.get()?.memberships_for(customer_id)
}

#[tauri::command]
fn memberships_expiring(state: tauri::State<'_, AppCore>) -> AppResult<Vec<Membership>> {
    state.get()?.memberships_expiring(14)
}

#[tauri::command]
fn membership_freeze(state: tauri::State<'_, AppCore>, id: i64, freeze: bool) -> AppResult<()> {
    state.get()?.membership_freeze(id, freeze)
}

#[tauri::command]
fn appointments_for_day(
    state: tauri::State<'_, AppCore>,
    date: String,
) -> AppResult<Vec<Appointment>> {
    cap(&date, 20)?;
    state.get()?.appointments_for_day(&date)
}

#[tauri::command]
fn appointment_book(
    state: tauri::State<'_, AppCore>,
    appointment: AppointmentInput,
) -> AppResult<i64> {
    cap(&appointment.date, 20)?;
    state.get()?.appointment_book(appointment)
}

#[tauri::command]
fn appointment_set_status(
    state: tauri::State<'_, AppCore>,
    id: i64,
    status: String,
) -> AppResult<()> {
    cap(&status, 20)?;
    state.get()?.appointment_set_status(id, &status)
}

#[tauri::command]
fn stock_list(state: tauri::State<'_, AppCore>) -> AppResult<Vec<StockRow>> {
    state.get()?.stock_list()
}

#[tauri::command]
fn stock_adjust(
    state: tauri::State<'_, AppCore>,
    item_id: i64,
    variant: Option<String>,
    count: i64,
    note: String,
) -> AppResult<()> {
    cap(&note, 500)?;
    if let Some(v) = &variant {
        cap(v, 60)?;
    }
    state.get()?.stock_adjust(item_id, variant, count, &note)
}

#[tauri::command]
fn last_order(
    state: tauri::State<'_, AppCore>,
    customer_id: i64,
) -> AppResult<Vec<(i64, Option<String>, i64)>> {
    state.get()?.last_order(customer_id)
}

#[tauri::command]
fn dashboard(state: tauri::State<'_, AppCore>) -> AppResult<Dashboard> {
    state.get()?.dashboard()
}

#[tauri::command]
fn report(
    state: tauri::State<'_, AppCore>,
    kind: ReportKind,
    from: String,
    to: String,
) -> AppResult<Table> {
    cap(&from, 20)?;
    cap(&to, 20)?;
    state.get()?.report(kind, &from, &to)
}

#[tauri::command]
async fn report_export(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
    kind: ReportKind,
    from: String,
    to: String,
    format: ExportFormat,
) -> AppResult<bool> {
    cap(&from, 20)?;
    cap(&to, 20)?;
    // Role and PIN checks happen while building, before any dialog opens.
    let file = blocking(&state, move |c| c.report_export(kind, &from, &to, format)).await?;
    let ext = if format == ExportFormat::Csv {
        "csv"
    } else {
        "xlsx"
    };
    files::save_bytes(&window, "Save report", &file.file_name, ext, file.bytes).await
}

#[tauri::command]
fn my_day(state: tauri::State<'_, AppCore>) -> AppResult<Table> {
    state.get()?.my_day()
}

// ---------------------------------------------------------------- GST (Phase 5b)

#[tauri::command]
fn tax_overview(state: tauri::State<'_, AppCore>) -> AppResult<TaxOverview> {
    state.get()?.tax_overview()
}

#[tauri::command]
fn tax_change(state: tauri::State<'_, AppCore>, input: TaxChangeInput) -> AppResult<Registration> {
    cap(&input.trade_name, 400)?;
    cap(&input.address, 1200)?;
    cap(&input.series, 20)?;
    cap(&input.effective_from, 20)?;
    cap(input.gstin.as_deref().unwrap_or(""), 40)?;
    cap(input.legal_name.as_deref().unwrap_or(""), 400)?;
    state.get()?.tax_change(&input)
}

#[tauri::command]
fn tax_withdraw(state: tauri::State<'_, AppCore>, id: i64) -> AppResult<()> {
    state.get()?.tax_withdraw(id)
}

#[tauri::command]
fn tax_settings_update(
    state: tauri::State<'_, AppCore>,
    settings: TaxSettings,
) -> AppResult<TaxSettings> {
    cap(&settings.signatory, 240)?;
    state.get()?.tax_settings_update(settings)
}

#[tauri::command]
fn gst_items_missing_hsn(state: tauri::State<'_, AppCore>) -> AppResult<Vec<MissingHsn>> {
    state.get()?.gst_items_missing_hsn()
}

#[tauri::command]
fn hsn_suggestions(state: tauri::State<'_, AppCore>) -> AppResult<Vec<HsnSuggestion>> {
    state.get()?.hsn_suggestions()
}

#[tauri::command]
async fn gst_summary(
    state: tauri::State<'_, AppCore>,
    from: String,
    to: String,
) -> AppResult<GstSummary> {
    cap(&from, 20)?;
    cap(&to, 20)?;
    blocking(&state, move |c| c.gst_summary(&from, &to)).await
}

#[tauri::command]
async fn gst_export(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
    kind: GstExport,
    from: String,
    to: String,
    password: Option<String>,
) -> AppResult<bool> {
    cap(&from, 20)?;
    cap(&to, 20)?;
    cap(password.as_deref().unwrap_or(""), 256)?;
    // Owner/PIN checks and the pre-export checks run before any dialog opens.
    let file = blocking(&state, move |c| {
        c.gst_export(
            kind,
            &from,
            &to,
            password.as_deref().filter(|p| !p.is_empty()),
        )
    })
    .await?;
    let ext = file
        .file_name
        .rsplit('.')
        .next()
        .unwrap_or("bin")
        .to_string();
    files::save_bytes(&window, "Save GST file", &file.file_name, &ext, file.bytes).await
}

#[tauri::command]
fn gst_mark_filed(state: tauri::State<'_, AppCore>, from: String, to: String) -> AppResult<()> {
    cap(&from, 20)?;
    cap(&to, 20)?;
    state.get()?.gst_mark_filed(&from, &to)
}

// ---------------------------------------------------------------- navigation guard

/// The webview may only ever show the bundled app. External links (WhatsApp,
/// tel:) are opened later through a dedicated, validated Rust command.
fn is_app_url(url: &Url) -> bool {
    match (url.scheme(), url.host_str()) {
        ("tauri", Some("localhost")) => true,
        ("http" | "https", Some("tauri.localhost")) => true,
        #[cfg(debug_assertions)]
        ("http", Some("localhost")) => url.port() == Some(1420),
        _ => false,
    }
}

pub(crate) fn open_slot(dir: Option<&std::path::Path>) -> CoreSlot {
    let business = BusinessType::parse(BUSINESS_TYPE).expect("checked in build.rs");
    let result = dir
        .ok_or_else(|| AppError::Internal("no data dir".into()))
        .and_then(|dir| {
            std::fs::create_dir_all(dir)?;
            let keys = keys::key_store(dir);
            Core::open(dir, keys.as_ref(), business)
        });
    match result {
        Ok(core) => CoreSlot {
            core: Some(Arc::new(core)),
            open_error: None,
        },
        Err(e) => CoreSlot {
            core: None,
            open_error: Some((e.code(), e.to_string())),
        },
    }
}

fn open_core(app: &tauri::App) -> AppCore {
    let data_dir = app.path().app_local_data_dir().ok();
    AppCore {
        slot: std::sync::RwLock::new(open_slot(data_dir.as_deref())),
        data_dir,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be first: a second launch focuses the existing window instead
        // of opening the database twice.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        // Signed updates; only our own Rust commands use it (no JS access).
        .plugin(
            tauri_plugin_updater::Builder::new()
                .pubkey(maint::UPDATER_PUBKEY.trim())
                .build(),
        )
        .plugin(
            tauri::plugin::Builder::<tauri::Wry, ()>::new("nav-guard")
                .on_navigation(|_webview, url| is_app_url(url))
                .build(),
        )
        .setup(|app| {
            let state = open_core(app);
            app.manage(state);
            app.manage(maint::PickedBackup::default());
            maint::spawn_watchers(app.handle());
            app.manage(Messaging {
                secrets: Arc::from(cloud::secret_store(&app.config().identifier)),
                transport: Arc::new(cloud::GraphTransport::new()),
            });
            if let Some(w) = app.get_webview_window("main") {
                let profile: serde_json::Value = serde_json::from_str(PROFILE_JSON)?;
                if let Some(name) = profile["productName"].as_str() {
                    let _ = w.set_title(name);
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_status,
            business_profile,
            login_users,
            begin_owner_setup,
            complete_owner_setup,
            cancel_owner_setup,
            login,
            logout,
            heartbeat,
            reauth,
            reset_owner_secret,
            list_users,
            create_user,
            set_user_active,
            set_idle_timeout,
            verify_audit_log,
            setup_draft,
            setup_save_items,
            setup_save_business,
            setup_save_billing,
            setup_save_messaging,
            setup_parse_import,
            setup_import_csv_file,
            setup_pick_logo,
            setup_clear_logo,
            save_csv_template,
            gst_meta,
            catalog_list,
            catalog_create,
            catalog_update,
            catalog_set_active,
            catalog_parse_import,
            catalog_import_csv_file,
            catalog_import,
            business_details,
            customer_lookup,
            customer_create,
            consent_text,
            bill_preview,
            bill_save,
            bills_for_day,
            bill_detail,
            bill_cancel,
            bill_park,
            parked_list,
            parked_take,
            day_report,
            day_close,
            billing_settings_get,
            billing_settings_update,
            loyalty_settings_get,
            loyalty_settings_update,
            top_items,
            verify_invoices,
            staff_for_billing,
            receipt,
            upi_qr,
            memberships_for,
            memberships_expiring,
            membership_freeze,
            appointments_for_day,
            appointment_book,
            appointment_set_status,
            stock_list,
            stock_adjust,
            last_order,
            dashboard,
            report,
            report_export,
            my_day,
            tax_overview,
            tax_change,
            tax_withdraw,
            tax_settings_update,
            gst_items_missing_hsn,
            hsn_suggestions,
            gst_summary,
            gst_export,
            gst_mark_filed,
            maint::backup_status,
            maint::backup_choose_folder,
            maint::backup_now,
            maint::backup_set_retention,
            maint::backup_pick_file,
            maint::backup_inspect,
            maint::backup_compare,
            maint::backup_restore,
            maint::app_set_aside_unreadable,
            maint::customer_duplicates,
            maint::customer_merge,
            maint::gst_menu,
            maint::update_check,
            maint::update_install,
            messages_queue,
            message_open,
            message_mark,
            messages_send_due,
            weekly_report,
            open_chat,
            retention_settings_get,
            retention_settings_update,
            messaging_settings_get,
            messaging_settings_update,
            cloud_connect,
            cloud_disconnect,
            customers_list,
            customer_profile,
            customer_update,
            customer_set_consent,
            customer_erase,
            customer_checkin,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Revisit");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_guard_blocks_external_sites() {
        for ok in [
            "tauri://localhost/",
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/",
        ] {
            assert!(is_app_url(&Url::parse(ok).unwrap()), "{ok}");
        }
        for bad in [
            "https://evil.example/",
            "https://wa.me/919999999999",
            "file:///C:/Windows/System32/",
            "http://tauri.localhost.evil.example/",
            "javascript:alert(1)",
            "http://localhost:8080/",
        ] {
            assert!(!is_app_url(&Url::parse(bad).unwrap()), "{bad}");
        }
    }

    #[test]
    fn embedded_profile_matches_business_type() {
        let p = business_profile();
        assert_eq!(p["id"], BUSINESS_TYPE);
    }
}
