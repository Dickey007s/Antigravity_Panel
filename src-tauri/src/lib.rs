mod backdrop_win;
mod cred_win;
mod dock;
mod instance;
mod panel_hotkey;
mod process_win;
mod quota;
mod storage;
mod system_win;
mod updates;
mod watcher;

use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, Position, RunEvent, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

use crate::backdrop_win::{capture_panel_backdrop, BackdropCapture, BackdropPixels};

use crate::cred_win::{
    capture_live_credential, clear_live_credential, delete_encrypted_slot,
    extract_oauth_tokens, load_encrypted_slot, restore_live_credential, save_encrypted_slot,
    save_oauth_secret,
};
use crate::process_win::{close_antigravity_gracefully, is_antigravity_running, launch_antigravity};
use crate::quota::{fetch_google_userinfo_email, fetch_quota_for_slot};
use crate::storage::{
    default_antigravity_exe, edit_config, load_config, next_account_id, resolve_antigravity_exe,
    save_quota_updates, AccountColor, AccountEntry, AppConfig, AppLanguage, QuotaData,
};
use crate::system_win::{
    create_desktop_shortcut, is_autostart_enabled, keep_panel_focus_on_launch,
    release_panel_launch_focus, set_autostart_enabled,
};

static LAST_BLUR_MS: AtomicI64 = AtomicI64::new(0);
static LAST_SHOW_MS: AtomicI64 = AtomicI64::new(0);
// Matches --toast-lane-height in styles.css; no resize is needed when a toast appears.
const TOAST_LANE_HEIGHT: f64 = 58.0;

type BackdropCache = Mutex<Option<(BackdropPixels, BackdropCapture)>>;
static BACKDROP_CACHE: Mutex<Option<Arc<BackdropCache>>> = Mutex::new(None);

fn backdrop_cache() -> Option<Arc<BackdropCache>> {
    BACKDROP_CACHE.lock().ok()?.clone()
}

fn read_panel_backdrop(
    cache: &BackdropCache,
    window: &WebviewWindow,
    visible: bool,
    applied_revision: Option<u32>,
    include_toast: bool,
) -> Option<BackdropCapture> {
    let top_inset = if include_toast { 0.0 } else { TOAST_LANE_HEIGHT };
    let pixels = capture_panel_backdrop(window, visible, top_inset)?;
    let mut cache = cache.lock().ok()?;
    // Skip PNG encoding and IPC when the underlying pixels and geometry are unchanged.
    if let Some((previous, image)) = cache.as_ref() {
        if image.includes_toast == include_toast && *previous == pixels {
            return (applied_revision != Some(image.revision)).then(|| image.clone());
        }
    }
    let revision = cache.as_ref().map_or(1, |(_, image)| image.revision + 1);
    let image = pixels.encode(revision, include_toast)?;
    *cache = Some((pixels, image.clone()));
    Some(image)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn logical_height_for_count(count: usize) -> f64 {
    // Three full rows at most; the account list handles scroll beyond that.
    let vis = count.clamp(1, 3);
    let cards_h = (vis as f64) * 84.0 + ((vis.saturating_sub(1)) as f64) * 8.0;
    10.0 + 40.0 + 8.0 + cards_h + 32.0
}

#[derive(Debug, Clone, Serialize)]
pub struct PanelState {
    pub config: AppConfig,
    pub language: AppLanguage,
    pub autostart_enabled: bool,
    pub default_exe: Option<String>,
}

fn build_panel_state() -> Result<PanelState, String> {
    let config = load_config()?;
    Ok(PanelState {
        language: config.settings.language.unwrap_or_else(system_win::default_language),
        config,
        autostart_enabled: is_autostart_enabled(),
        default_exe: default_antigravity_exe().map(|p| p.display().to_string()),
    })
}

const TRAY_COPY: [(&str, &str, &str); 4] = [
    ("show", "Show Panel", "显示面板"),
    ("capture", "Add / Sync Current Account", "添加 / 同步当前账号"),
    ("launch", "Launch Active Account", "启动当前账号"),
    ("quit", "Quit", "退出"),
];

struct TrayLabels(Vec<MenuItem<tauri::Wry>>);

#[tauri::command]
fn set_app_language(app: AppHandle, language: AppLanguage) -> Result<PanelState, String> {
    edit_config(|cfg| {
        cfg.settings.language = Some(language);
        Ok(())
    })?;
    for (item, &(_, en, zh)) in app.state::<TrayLabels>().0.iter().zip(&TRAY_COPY) {
        let _ = item.set_text(language.pick(en, zh));
    }
    build_panel_state()
}

fn sync_window_to_accounts(app: &AppHandle, min_override: Option<f64>) {
    let count = load_config().map(|c| c.accounts.len()).unwrap_or(1);
    let target_h = logical_height_for_count(count).max(min_override.unwrap_or(0.0))
        + TOAST_LANE_HEIGHT;
    if let Some(w) = app.get_webview_window("main") {
        let window = w.clone();
        let _ = w.run_on_main_thread(move || dock::resize(&window, target_h));
    }
}

#[tauri::command]
fn get_state() -> Result<PanelState, String> {
    build_panel_state()
}

#[tauri::command]
fn get_antigravity_running() -> bool {
    is_antigravity_running()
}

#[tauri::command]
fn get_backdrop() -> Option<BackdropCapture> {
    // Normally delivered by backdrop-updated; recover if the WebView loaded after that event.
    let session = backdrop_cache()?;
    let cache = session.lock().ok()?;
    cache.as_ref().map(|(_, image)| image.clone())
}

#[tauri::command]
async fn refresh_backdrop(
    window: WebviewWindow,
    applied_revision: Option<u32>,
    include_toast: Option<bool>,
) -> Option<BackdropCapture> {
    let cache = backdrop_cache()?;
    tauri::async_runtime::spawn_blocking(move || {
        if dock::dragging() || !window.is_visible().ok()? {
            return None;
        }
        read_panel_backdrop(&cache, &window, true, applied_revision, include_toast.unwrap_or(false))
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
fn set_min_panel_height(app: AppHandle, min_height: Option<f64>) {
    sync_window_to_accounts(&app, min_height);
}

/// Captures the currently logged-in account, without allowing an arbitrary slot or identity.
#[tauri::command]
async fn capture_account() -> Result<PanelState, String> {
    let mut snap = capture_live_credential()?;

    let oauth_email = match extract_oauth_tokens(&snap).and_then(|t| t.access_token) {
        Some(tok) => fetch_google_userinfo_email(&tok).await,
        None => None,
    };

    let resolved_email = oauth_email
        .or_else(|| snap.last_login_username.clone())
        .filter(|email| !email.is_empty())
        .ok_or_else(|| "Could not read the signed-in account. Sign in inside Antigravity first.".to_string())?;
    snap.last_login_username = Some(resolved_email.clone());

    let (target_id, cfg) = edit_config(|cfg| {
        let existing = cfg.accounts.iter().position(|a| a.email.eq_ignore_ascii_case(&resolved_email));
        let target_id = existing.map_or_else(
            || next_account_id(&cfg.accounts),
            |index| cfg.accounts[index].id.clone(),
        );
        save_encrypted_slot(&target_id, &snap)?;
        if let Some(index) = existing {
            cfg.accounts[index].bound = true;
            cfg.accounts[index].email = resolved_email.clone();
        } else {
            cfg.accounts.push(AccountEntry {
                id: target_id.clone(),
                email: resolved_email.clone(),
                bound: true,
                color: None,
                quota: QuotaData::default(),
            });
        }
        cfg.active_id = target_id.clone();
        Ok(target_id)
    })?;

    // Best-effort initial quota fetch for the captured account
    if let Some(existing_q) = cfg
        .accounts
        .iter()
        .find(|a| a.id == target_id)
        .map(|a| a.quota.clone())
    {
        if let Ok(outcome) = fetch_quota_for_slot(&cfg, &target_id, &existing_q).await {
            let _ = save_quota_updates([(target_id, resolved_email, outcome.quota)]);
        }
    }

    build_panel_state()
}

#[tauri::command]
fn remove_account(slot_id: String) -> Result<PanelState, String> {
    edit_config(|cfg| {
        let index = cfg.accounts.iter().position(|a| a.id == slot_id)
            .ok_or_else(|| format!("Unknown account: {slot_id}"))?;
        let _ = delete_encrypted_slot(&slot_id);
        cfg.accounts.remove(index);
        if cfg.active_id == slot_id {
            cfg.active_id = cfg.accounts.first().map(|a| a.id.clone()).unwrap_or_default();
        }
        Ok(())
    })?;
    build_panel_state()
}

fn preserve_live_account(cfg: &AppConfig) {
    let Ok(snap) = capture_live_credential() else { return };
    // Save only to a slot whose identity actually matches the live session.
    if let Some(account) = cfg.accounts.iter().find(|a| a.bound && snap.matches_email(&a.email)) {
        let _ = save_encrypted_slot(&account.id, &snap);
    }
}

#[tauri::command]
async fn switch_account(window: WebviewWindow, slot_id: String) -> Result<PanelState, String> {
    let cfg = load_config()?;
    let prev_id = cfg.active_id.clone();

    let target_acc = cfg
        .accounts
        .iter()
        .find(|a| a.id == slot_id)
        .cloned()
        .ok_or_else(|| format!("Unknown account: {slot_id}"))?;

    if !target_acc.bound {
        return Err(format!("Account {} has no saved login.", target_acc.email));
    }

    // Preserve outgoing active account's latest credential snapshot before switching
    if prev_id != slot_id && !prev_id.is_empty() {
        preserve_live_account(&cfg);
    }

    let restart_now = cfg.settings.restart_on_switch;
    let exe = resolve_antigravity_exe(&cfg)?;
    let target_snap = load_encrypted_slot(&slot_id)?;

    let (_, cfg) = edit_config(|cfg| {
        if !cfg.accounts.iter().any(|account| account.id == slot_id && account.email == target_acc.email) {
            return Err("The account changed during the switch.".to_string());
        }
        cfg.active_id = slot_id.clone();
        Ok(())
    })?;

    if restart_now {
        let email_clone = target_acc.email.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
            close_antigravity_gracefully(Duration::from_secs(4))?;
            restore_live_credential(&target_snap, Some(&email_clone))?;
            launch_antigravity_for_panel(&exe, Some(&window))
        })
        .await
        .map_err(|e| format!("Switch task error: {e}"))??;
    }

    // Best-effort refresh if target account has a fresh token
    if let Ok(outcome) = fetch_quota_for_slot(&cfg, &slot_id, &target_acc.quota).await {
        let _ = save_quota_updates([(slot_id, target_acc.email, outcome.quota)]);
    }

    build_panel_state()
}

#[tauri::command]
async fn launch_active_account(window: WebviewWindow) -> Result<PanelState, String> {
    launch_active_account_impl(Some(window)).await
}

fn launch_antigravity_for_panel(exe: &Path, window: Option<&WebviewWindow>) -> Result<(), String> {
    let locked = window.is_some_and(keep_panel_focus_on_launch);
    let result = launch_antigravity(exe);
    if locked && result.is_err() {
        release_panel_launch_focus();
    }
    result
}

async fn launch_active_account_impl(window: Option<WebviewWindow>) -> Result<PanelState, String> {
    let cfg = load_config()?;
    let active_id = cfg.active_id.clone();
    let acc = cfg
        .accounts
        .iter()
        .find(|a| a.id == active_id)
        .cloned()
        .ok_or_else(|| "No active account configured yet".to_string())?;
    let exe = resolve_antigravity_exe(&cfg)?;
    let maybe_snap = if acc.bound {
        Some(load_encrypted_slot(&active_id)?)
    } else {
        None
    };

    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        close_antigravity_gracefully(Duration::from_secs(4))?;
        if let Some(snap) = maybe_snap {
            restore_live_credential(&snap, Some(&acc.email))?;
        }
        launch_antigravity_for_panel(&exe, window.as_ref())
    })
    .await
    .map_err(|e| format!("Launch task error: {e}"))??;

    build_panel_state()
}

#[tauri::command]
async fn refresh_active_quota() -> Result<PanelState, String> {
    let cfg = load_config()?;
    let active_id = cfg.active_id.clone();

    // Refresh active account + any bound account that has never been populated yet
    let targets: Vec<_> = cfg
        .accounts
        .iter()
        .filter(|a| {
            a.bound && (a.id == active_id || (a.quota.five_pct.is_none() && a.quota.week_pct.is_none()))
        })
        .map(|a| (a.id.clone(), a.email.clone(), a.quota.clone()))
        .collect();

    if targets.is_empty() {
        return Err("No active bound account selected".to_string());
    }

    let mut updates = Vec::new();
    let mut last_err: Option<String> = None;

    for (tid, email, existing) in targets {
        match fetch_quota_for_slot(&cfg, &tid, &existing).await {
            Ok(outcome) => {
                updates.push((tid, email, outcome.quota));
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    if updates.is_empty() {
        return Err(last_err.unwrap_or_else(|| "Quota refresh failed".to_string()));
    }

    save_quota_updates(updates)?;
    build_panel_state()
}

#[tauri::command]
fn set_account_color(slot_id: String, color: Option<AccountColor>) -> Result<PanelState, String> {
    edit_config(|cfg| {
        let acc = cfg.accounts.iter_mut().find(|a| a.id == slot_id)
            .ok_or_else(|| format!("Unknown account: {slot_id}"))?;
        acc.color = color;
        Ok(())
    })?;
    build_panel_state()
}

#[tauri::command]
fn set_restart_on_switch(enabled: bool) -> Result<PanelState, String> {
    edit_config(|cfg| {
        cfg.settings.restart_on_switch = enabled;
        Ok(())
    })?;
    build_panel_state()
}

#[tauri::command]
async fn set_panel_hotkey(shortcut: String) -> Result<String, String> {
    panel_hotkey::set(shortcut).await
}

static PANEL_PINNED: AtomicBool = AtomicBool::new(false);

#[tauri::command]
fn set_panel_pinned(enabled: bool) -> Result<(), String> {
    edit_config(|cfg| {
        cfg.settings.panel_pinned = enabled;
        Ok(())
    })?;
    PANEL_PINNED.store(enabled, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
fn update_settings(
    auto_refresh_on_chat: bool,
    antigravity_exe: Option<String>,
    oauth_client_id: Option<String>,
    oauth_client_secret: Option<String>,
) -> Result<PanelState, String> {
    edit_config(|cfg| {
        cfg.settings.auto_refresh_on_chat = auto_refresh_on_chat;
        cfg.settings.antigravity_exe = antigravity_exe
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(client_id) = oauth_client_id {
            cfg.settings.oauth_client_id = Some(client_id.trim().to_string()).filter(|s| !s.is_empty());
        }
        if let Some(secret) = oauth_client_secret {
            if secret == "__CLEAR__" {
                save_oauth_secret("")?;
            } else if !secret.trim().is_empty() {
                save_oauth_secret(&secret)?;
            }
        }
        Ok(())
    })?;
    build_panel_state()
}

#[tauri::command]
async fn sign_out_and_relogin() -> Result<PanelState, String> {
    let cfg = load_config()?;
    let exe = resolve_antigravity_exe(&cfg)?;

    preserve_live_account(&cfg);

    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        close_antigravity_gracefully(Duration::from_secs(4))?;
        clear_live_credential()?;
        launch_antigravity(&exe)?;
        Ok(())
    })
    .await
    .map_err(|e| format!("Re-login task error: {e}"))??;

    build_panel_state()
}

#[tauri::command]
fn set_autostart(enabled: bool) -> Result<PanelState, String> {
    set_autostart_enabled(enabled)?;
    build_panel_state()
}

#[tauri::command]
fn create_shortcut() -> Result<String, String> {
    create_desktop_shortcut()
}

#[tauri::command]
fn hide_panel(window: WebviewWindow) {
    dismiss_panel(&window);
}

fn dismiss_panel(window: &WebviewWindow) {
    release_panel_launch_focus();
    let _ = window.destroy();
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

static PANEL_OPERATION: Mutex<()> = Mutex::new(());
static PANEL_SHOWN: AtomicBool = AtomicBool::new(false);

fn request_panel(app: &AppHandle, anchor: Option<Position>, toggle: bool) {
    let app = app.clone();
    // WebView creation and backdrop encoding must not block the Windows message loop.
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(_operation) = PANEL_OPERATION.try_lock() else { return };
        if toggle && now_ms() - LAST_BLUR_MS.load(Ordering::Relaxed) < 220 {
            return;
        }
        if let Some(window) = app.get_webview_window("main") {
            if toggle {
                dismiss_panel(&window);
            } else {
                let _ = window.set_focus();
            }
            return;
        }

        let Some(template) = app.config().app.windows.iter().find(|config| config.label == "main") else { return };
        let mut config = template.clone();
        let count = load_config().map(|cfg| cfg.accounts.len()).unwrap_or(1);
        config.height = logical_height_for_count(count) + TOAST_LANE_HEIGHT;
        let window = match WebviewWindowBuilder::from_config(&app, &config).and_then(|builder| builder.build()) {
            Ok(window) => window,
            Err(err) => {
                eprintln!("Could not open Antigravity panel: {err}");
                return;
            }
        };

        // Finish native placement (including cross-monitor scaling) before sampling the screen.
        let placed_window = window.clone();
        let (placed, ready) = mpsc::sync_channel(1);
        let height = config.height;
        if window.run_on_main_thread(move || {
            dock::prepare(&placed_window, anchor, height);
            let _ = placed.send(());
        }).is_err() || ready.recv().is_err() {
            dismiss_panel(&window);
            return;
        }

        let cache = Arc::new(Mutex::new(None));
        if let Ok(mut active) = BACKDROP_CACHE.lock() {
            *active = Some(cache.clone());
        }
        if let Some(cap) = read_panel_backdrop(&cache, &window, false, None, false) {
            let _ = window.emit("backdrop-updated", &cap);
        }
        let draw_window = window.clone();
        let (shown, finished) = mpsc::sync_channel(1);
        if window.run_on_main_thread(move || {
            LAST_SHOW_MS.store(now_ms(), Ordering::Relaxed);
            PANEL_SHOWN.store(true, Ordering::Relaxed);
            let _ = draw_window.show();
            let _ = draw_window.set_focus();
            let _ = draw_window.emit("panel-visibility", true);
            let _ = shown.send(());
        }).is_ok() {
            let _ = finished.recv();
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let Some(instance) = instance::Instance::acquire() else { return };
    let open_on_launch = !std::env::args().any(|arg| arg == "--autostart");

    let app = tauri::Builder::default()
        .setup(move |app| {
            let settings = load_config().map(|cfg| cfg.settings).unwrap_or_default();
            PANEL_PINNED.store(settings.panel_pinned, Ordering::Relaxed);

            let language = settings.language.unwrap_or_else(system_win::default_language);
            let tray_menu = Menu::new(app)?;
            let mut tray_labels = Vec::with_capacity(TRAY_COPY.len());
            for (id, en, zh) in TRAY_COPY {
                let item = MenuItem::with_id(app, id, language.pick(en, zh), true, None::<&str>)?;
                tray_menu.append(&item)?;
                tray_labels.push(item);
            }
            app.manage(TrayLabels(tray_labels));

            let icon_bytes = include_bytes!("../icons/32x32.png");
            let tray_icon = Image::from_bytes(icon_bytes)?;

            TrayIconBuilder::with_id("main-tray")
                .icon(tray_icon)
                .tooltip("Antigravity Account Panel")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => request_panel(app, None, false),
                    "capture" => {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if capture_account().await.is_ok() {
                                let _ = handle.emit("state-changed", ());
                            }
                            request_panel(&handle, None, false);
                        });
                    }
                    "launch" => {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if launch_active_account_impl(None).await.is_ok() {
                                let _ = handle.emit("state-changed", ());
                            }
                        });
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        rect,
                        ..
                    } = event
                    {
                        request_panel(tray.app_handle(), Some(rect.position), true);
                    }
                })
                .build(app)?;

            let wake = app.handle().clone();
            instance.listen(move || request_panel(&wake, None, false));

            let hk_handle = app.handle().clone();
            panel_hotkey::spawn(settings.panel_hotkey, move || request_panel(&hk_handle, None, true));

            watcher::spawn_chat_activity_watcher(app.handle().clone());

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::Focused(false) => {
                    // A hidden WebView can report a blur while it is still preparing glass.
                    if !PANEL_SHOWN.load(Ordering::Relaxed) || dock::dragging() {
                        return;
                    }
                    let launch_protected = release_panel_launch_focus();
                    if PANEL_PINNED.load(Ordering::Relaxed)
                        || (!launch_protected && now_ms() - LAST_SHOW_MS.load(Ordering::Relaxed) < 650)
                    {
                        return;
                    }
                    LAST_BLUR_MS.store(now_ms(), Ordering::Relaxed);
                    let _ = window.destroy();
                }
                WindowEvent::Destroyed => {
                    PANEL_SHOWN.store(false, Ordering::Relaxed);
                    release_panel_launch_focus();
                    // A capture started just before close can finish in its old cache only.
                    if let Ok(mut active) = BACKDROP_CACHE.lock() {
                        *active = None;
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            get_antigravity_running,
            get_backdrop,
            refresh_backdrop,
            set_min_panel_height,
            capture_account,
            remove_account,
            switch_account,
            launch_active_account,
            refresh_active_quota,
            set_account_color,
            set_restart_on_switch,
            update_settings,
            set_panel_hotkey,
            set_app_language,
            updates::get_update_info,
            updates::check_update,
            updates::open_update_download,
            set_panel_pinned,
            sign_out_and_relogin,
            set_autostart,
            create_shortcut,
            hide_panel,
            quit_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Antigravity Account Panel");
    app.run(move |app, event| match event {
        RunEvent::Ready => {
            if open_on_launch {
                request_panel(app, None, false);
            }
            let handle = app.clone();
            let update_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                updates::check_update(update_handle).await;
            });
            tauri::async_runtime::spawn(async move {
                if refresh_active_quota().await.is_ok() {
                    let _ = handle.emit("state-changed", ());
                }
            });
        }
        // Closing the last panel window leaves only the tray service.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        _ => {}
    });
}
