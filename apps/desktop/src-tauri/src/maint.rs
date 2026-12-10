//! Phase 6 in the shell: backup folder and files (OS dialogs only), restore,
//! signing out when Windows locks or the PC sleeps, daily automatic backups,
//! and signed updates.

use crate::{AppCore, BUSINESS_TYPE, MAX_RECOVERY, blocking, cap, open_slot};
use revisit_core::backup::{self, BackupStatus, BackupSummary, CompareReport};
use revisit_core::crm::DuplicatePair;
use revisit_core::customers::CustomerSummary;
use revisit_core::{AppError, AppResult, Permission};
use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

/// The backup file the owner picked for restoring (still encrypted).
#[derive(Default)]
pub struct PickedBackup(Mutex<Option<(String, Vec<u8>)>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedFile {
    name: String,
    bytes: u64,
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

// ---------------------------------------------------------------- backups

#[tauri::command]
pub fn backup_status(state: tauri::State<'_, AppCore>) -> AppResult<BackupStatus> {
    state.get()?.backup_status()
}

#[tauri::command]
pub async fn backup_choose_folder(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
) -> AppResult<Option<BackupStatus>> {
    // Owner + fresh PIN before the dialog opens.
    state.get()?.require(Permission::ManageBackups)?;
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("Choose where to keep backups")
        .set_parent(&window)
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let path = folder.path().to_string_lossy().to_string();
    blocking(&state, move |c| c.backup_set_folder(&path))
        .await
        .map(Some)
}

#[tauri::command]
pub async fn backup_now(state: tauri::State<'_, AppCore>) -> AppResult<String> {
    blocking(&state, |c| c.backup_now()).await
}

#[tauri::command]
pub fn backup_set_retention(
    state: tauri::State<'_, AppCore>,
    years: u32,
) -> AppResult<BackupStatus> {
    state.get()?.backup_set_retention(years)
}

#[tauri::command]
pub async fn backup_pick_file(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppCore>,
    picked: tauri::State<'_, PickedBackup>,
) -> AppResult<Option<PickedFile>> {
    state.get()?.restore_check()?;
    let Some(handle) = rfd::AsyncFileDialog::new()
        .set_title("Choose a Revisit backup")
        .add_filter("Revisit backup", &[backup::EXTENSION])
        .set_parent(&window)
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = handle.path().to_path_buf();
    let name = handle.file_name();
    let bytes = tauri::async_runtime::spawn_blocking(move || -> AppResult<Vec<u8>> {
        let meta = std::fs::metadata(&path)?;
        if meta.len() > backup::MAX_BACKUP_BYTES {
            return Err(AppError::validation(
                "That file is too large to be a Revisit backup.",
            ));
        }
        Ok(std::fs::read(&path)?)
    })
    .await
    .map_err(|_| AppError::Internal("read task".into()))??;
    backup::read_header(&bytes)?;
    let size = bytes.len() as u64;
    *picked.0.lock().unwrap_or_else(|p| p.into_inner()) = Some((name.clone(), bytes));
    Ok(Some(PickedFile { name, bytes: size }))
}

fn take_bytes(picked: &PickedBackup) -> AppResult<Vec<u8>> {
    picked
        .0
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|(_, b)| b.clone())
        .ok_or_else(|| AppError::validation("Choose the backup file first."))
}

#[tauri::command]
pub async fn backup_inspect(
    state: tauri::State<'_, AppCore>,
    picked: tauri::State<'_, PickedBackup>,
    recovery_key: String,
) -> AppResult<BackupSummary> {
    cap(&recovery_key, MAX_RECOVERY)?;
    let bytes = take_bytes(&picked)?;
    blocking(&state, move |c| c.backup_inspect(&bytes, &recovery_key)).await
}

#[tauri::command]
pub async fn backup_compare(
    state: tauri::State<'_, AppCore>,
    picked: tauri::State<'_, PickedBackup>,
    recovery_key: String,
) -> AppResult<CompareReport> {
    cap(&recovery_key, MAX_RECOVERY)?;
    let bytes = take_bytes(&picked)?;
    let r = blocking(&state, move |c| c.backup_compare(&bytes, &recovery_key)).await?;
    *picked.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    Ok(r)
}

#[tauri::command]
pub async fn backup_restore(
    state: tauri::State<'_, AppCore>,
    picked: tauri::State<'_, PickedBackup>,
    recovery_key: String,
) -> AppResult<BackupSummary> {
    cap(&recovery_key, MAX_RECOVERY)?;
    let bytes = take_bytes(&picked)?;
    let r = blocking(&state, move |c| c.backup_restore(&bytes, &recovery_key)).await?;
    *picked.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    Ok(r)
}

/// The data file couldn't be opened (damaged, or this computer's key is
/// gone). Move it aside (nothing is deleted) and start fresh so a backup
/// can be restored. Only possible in that state.
#[tauri::command]
pub fn app_set_aside_unreadable(state: tauri::State<'_, AppCore>) -> AppResult<()> {
    let mut slot = state.slot.write().unwrap_or_else(|p| p.into_inner());
    let allowed = slot.core.is_none()
        && matches!(
            slot.open_error.as_ref().map(|e| e.0),
            Some("key_missing" | "db_corrupt" | "bad_key")
        );
    if !allowed {
        return Err(AppError::Forbidden);
    }
    let dir = state
        .data_dir
        .clone()
        .ok_or_else(|| AppError::Internal("no data dir".into()))?;
    backup::set_aside_unreadable(&dir)?;
    *slot = open_slot(Some(&dir));
    Ok(())
}

// ---------------------------------------------------------------- customers & GST menu

#[tauri::command]
pub fn customer_duplicates(state: tauri::State<'_, AppCore>) -> AppResult<Vec<DuplicatePair>> {
    state.get()?.customer_duplicates()
}

#[tauri::command]
pub fn customer_merge(
    state: tauri::State<'_, AppCore>,
    keep: i64,
    remove: i64,
) -> AppResult<CustomerSummary> {
    state.get()?.customer_merge(keep, remove)
}

#[tauri::command]
pub fn gst_menu(state: tauri::State<'_, AppCore>) -> AppResult<bool> {
    state.get()?.gst_menu()
}

// ---------------------------------------------------------------- watchers

#[cfg(windows)]
fn workstation_locked() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop,
    };
    // While Windows is locked the input desktop is the secure one, which a
    // normal app can't open.
    // SAFETY: plain Win32 calls; the handle is closed right away.
    unsafe {
        let h = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if h.is_null() {
            return true;
        }
        CloseDesktop(h);
    }
    false
}

#[cfg(not(windows))]
fn workstation_locked() -> bool {
    false
}

/// Background helpers. They look the core up each time (never keep it), so
/// a restore or re-open is never blocked by them.
pub fn spawn_watchers(app: &AppHandle) {
    let h = app.clone();
    std::thread::spawn(move || {
        // A missed tick of more than a minute means the PC was asleep.
        let mut last = SystemTime::now();
        let mut was_locked = false;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let now = SystemTime::now();
            let slept = now
                .duration_since(last)
                .is_ok_and(|gap| gap > Duration::from_secs(60));
            last = now;
            let locked = workstation_locked();
            if let Ok(core) = h.state::<AppCore>().get() {
                if slept {
                    core.lock_now("sleep");
                } else if locked && !was_locked {
                    core.lock_now("windows_locked");
                }
            }
            was_locked = locked;
        }
    });
    let h = app.clone();
    std::thread::spawn(move || {
        // Daily backup: shortly after start, then checked every hour.
        std::thread::sleep(Duration::from_secs(20));
        loop {
            if let Ok(core) = h.state::<AppCore>().get() {
                let _ = core.backup_auto();
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

// ---------------------------------------------------------------- updates

/// Public key for update signatures (not a secret). Empty until the owner
/// of the repository creates the signing key; then updates are checked.
pub const UPDATER_PUBKEY: &str = include_str!("../updater-key.pub");

fn updates_enabled() -> bool {
    !UPDATER_PUBKEY.trim().is_empty()
}

fn endpoint() -> tauri::Url {
    // Each business type has its own update feed, so a Salon install can
    // only ever be offered the Salon installer.
    tauri::Url::parse(&format!(
        "https://github.com/Durgesh96733/revisit/releases/latest/download/latest-{BUSINESS_TYPE}.json"
    ))
    .expect("valid URL")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    enabled: bool,
    current: String,
    available: Option<String>,
    notes: Option<String>,
}

async fn find_update(app: &AppHandle) -> AppResult<Option<tauri_plugin_updater::Update>> {
    let offline = |_| AppError::validation("Couldn't check for updates. Is the internet on?");
    app.updater_builder()
        .pubkey(UPDATER_PUBKEY.trim())
        .endpoints(vec![endpoint()])
        .map_err(|_| AppError::Internal("updater endpoint".into()))?
        .build()
        .map_err(|_| AppError::Internal("updater".into()))?
        .check()
        .await
        .map_err(offline)
}

/// Owner or manager: is there a newer version? Nothing is downloaded.
#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    state: tauri::State<'_, AppCore>,
) -> AppResult<UpdateInfo> {
    state.get()?.require(Permission::ViewReports)?;
    let current = app.package_info().version.to_string();
    if !updates_enabled() {
        return Ok(UpdateInfo {
            enabled: false,
            current,
            available: None,
            notes: None,
        });
    }
    let u = find_update(&app).await?;
    Ok(UpdateInfo {
        enabled: true,
        current,
        notes: u
            .as_ref()
            .and_then(|u| u.body.clone())
            .map(|n| n.chars().take(2000).collect()),
        available: u.map(|u| u.version),
    })
}

/// Owner with a fresh PIN: back up, then download, verify the signature
/// (done by the updater with the built-in public key) and install.
#[tauri::command]
pub async fn update_install(app: AppHandle, state: tauri::State<'_, AppCore>) -> AppResult<()> {
    state.get()?.require(Permission::ManageBackups)?;
    if !updates_enabled() {
        return Err(AppError::validation(
            "Updates aren't set up for this copy of Revisit.",
        ));
    }
    let Some(update) = find_update(&app).await? else {
        return Err(AppError::validation("You already have the latest version."));
    };
    // Same business type only (defence in depth: the feed is per type too).
    let expected = format!("Revisit-{}-Setup", title_case(BUSINESS_TYPE));
    if !update.download_url.path().contains(&expected) || update.download_url.scheme() != "https" {
        return Err(AppError::validation(
            "That update isn't for this app. It was not installed.",
        ));
    }
    blocking(&state, |c| c.backup_before_update()).await?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|_| {
            AppError::validation(
                "The update couldn't be installed. Nothing was changed; try again later.",
            )
        })?;
    app.restart();
}
