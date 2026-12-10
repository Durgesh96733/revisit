//! Build script: bakes the business type into the binary (so a tampered
//! settings file can't change it) and registers the exact IPC command
//! allow-list used by `capabilities/main.json`.

const BUSINESS_TYPES: [&str; 5] = ["cafe", "salon", "gym", "boutique", "clinic"];

/// Every command the UI may call. Anything not listed here (and granted in a
/// capability file) is rejected by Tauri before it reaches our code.
const COMMANDS: &[&str] = &[
    "app_status",
    "business_profile",
    "login_users",
    "begin_owner_setup",
    "complete_owner_setup",
    "cancel_owner_setup",
    "login",
    "logout",
    "heartbeat",
    "reauth",
    "reset_owner_secret",
    "list_users",
    "create_user",
    "set_user_active",
    "set_idle_timeout",
    "verify_audit_log",
    "setup_draft",
    "setup_save_items",
    "setup_save_business",
    "setup_save_billing",
    "setup_save_messaging",
    "setup_parse_import",
    "setup_import_csv_file",
    "setup_pick_logo",
    "setup_clear_logo",
    "save_csv_template",
    "gst_meta",
    "catalog_list",
    "catalog_create",
    "catalog_update",
    "catalog_set_active",
    "catalog_parse_import",
    "catalog_import_csv_file",
    "catalog_import",
    "business_details",
    "customer_lookup",
    "customer_create",
    "consent_text",
    "bill_preview",
    "bill_save",
    "bills_for_day",
    "bill_detail",
    "bill_cancel",
    "bill_park",
    "parked_list",
    "parked_take",
    "day_report",
    "day_close",
    "billing_settings_get",
    "billing_settings_update",
    "loyalty_settings_get",
    "loyalty_settings_update",
    "top_items",
    "verify_invoices",
    "staff_for_billing",
    "receipt",
    "upi_qr",
    "memberships_for",
    "memberships_expiring",
    "membership_freeze",
    "appointments_for_day",
    "appointment_book",
    "appointment_set_status",
    "stock_list",
    "stock_adjust",
    "last_order",
    "dashboard",
    "report",
    "report_export",
    "my_day",
    "tax_overview",
    "tax_change",
    "tax_withdraw",
    "tax_settings_update",
    "gst_items_missing_hsn",
    "hsn_suggestions",
    "gst_summary",
    "gst_export",
    "gst_mark_filed",
    "backup_status",
    "backup_choose_folder",
    "backup_now",
    "backup_set_retention",
    "backup_pick_file",
    "backup_inspect",
    "backup_compare",
    "backup_restore",
    "app_set_aside_unreadable",
    "customer_duplicates",
    "customer_merge",
    "gst_menu",
    "update_check",
    "update_install",
    "messages_queue",
    "message_open",
    "message_mark",
    "messages_send_due",
    "weekly_report",
    "open_chat",
    "retention_settings_get",
    "retention_settings_update",
    "messaging_settings_get",
    "messaging_settings_update",
    "cloud_connect",
    "cloud_disconnect",
    "customers_list",
    "customer_profile",
    "customer_update",
    "customer_set_consent",
    "customer_erase",
    "customer_checkin",
];

fn main() {
    println!("cargo:rerun-if-env-changed=REVISIT_BUSINESS_TYPE");
    println!("cargo:rerun-if-changed=updater-key.pub");
    let profile = std::env::var("PROFILE").unwrap_or_default();
    let bt = match std::env::var("REVISIT_BUSINESS_TYPE") {
        Ok(v) => v,
        Err(_) if profile == "release" => {
            panic!(
                "REVISIT_BUSINESS_TYPE must be set for release builds (one of {BUSINESS_TYPES:?})"
            )
        }
        Err(_) => {
            println!(
                "cargo:warning=REVISIT_BUSINESS_TYPE not set; using 'cafe' for this debug build"
            );
            "cafe".to_string()
        }
    };
    assert!(
        BUSINESS_TYPES.contains(&bt.as_str()),
        "invalid REVISIT_BUSINESS_TYPE '{bt}'"
    );
    println!("cargo:rustc-env=REVISIT_BUSINESS_TYPE={bt}");
    println!("cargo:rerun-if-changed=../../../profiles/{bt}.json");

    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build failed");
}
