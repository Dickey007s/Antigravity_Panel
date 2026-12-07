use chrono::DateTime;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

use crate::quota;
use crate::storage::{self, AppConfig};

const DEBOUNCE_SECS: u64 = 25;
const COOLDOWN_SECS: i64 = 180;

static LAST_AUTO_OR_MANUAL_SYNC_SECS: AtomicI64 = AtomicI64::new(0);

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn mark_synced_now() {
    LAST_AUTO_OR_MANUAL_SYNC_SECS.store(now_secs(), Ordering::Relaxed);
}

fn cooldown_elapsed() -> bool {
    let last = LAST_AUTO_OR_MANUAL_SYNC_SECS.load(Ordering::Relaxed);
    last == 0 || now_secs().saturating_sub(last) >= COOLDOWN_SECS
}

fn antigravity_state_dirs() -> Vec<PathBuf> {
    let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) else {
        return Vec::new();
    };
    let gemini = PathBuf::from(home).join(".gemini");
    ["antigravity", "antigravity-cli"]
        .into_iter()
        .map(|name| gemini.join(name))
        .filter(|dir| dir.is_dir())
        .collect()
}

fn watch_targets() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for base in antigravity_state_dirs() {
        let conv = base.join("conversations");
        if conv.is_dir() {
            dirs.push(conv);
        } else {
            dirs.push(base);
        }
    }
    dirs
}

/// Returns the latest modification timestamp (Unix seconds) of Antigravity chat activity files.
fn latest_chat_mtime_secs() -> Option<i64> {
    let mut newest: Option<i64> = None;
    for base in antigravity_state_dirs() {
        for rel in ["conversations", "conversation_summaries.db-wal", "conversation_summaries.db"] {
            let path = base.join(rel);
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            let Ok(modified) = meta.modified() else { continue };
            let Ok(dur) = modified.duration_since(UNIX_EPOCH) else { continue };
            let secs = dur.as_secs() as i64;
            newest = Some(newest.map_or(secs, |cur| cur.max(secs)));
        }
    }
    newest
}

fn latest_saved_quota_secs(cfg: &AppConfig) -> Option<i64> {
    cfg.accounts
        .iter()
        .filter_map(|acc| acc.quota.updated_at.as_deref())
        .filter_map(|ts| DateTime::parse_from_rfc3339(ts).ok())
        .map(|dt| dt.timestamp())
        .max()
}

fn should_sync_for_config(cfg: &AppConfig, chat_mtime: Option<i64>, force_check: bool) -> bool {
    if !cfg.settings.auto_refresh_on_chat || !cfg.accounts.iter().any(|a| a.bound) {
        return false;
    }
    if !cooldown_elapsed() {
        return false;
    }
    if force_check {
        return true;
    }
    match (chat_mtime, latest_saved_quota_secs(cfg)) {
        (Some(chat), Some(saved)) => chat > saved,
        (Some(_), None) => true,
        _ => false,
    }
}

async fn run_quiet_sync(app: &AppHandle, force_check: bool) {
    let Ok(cfg) = storage::load_config() else {
        return;
    };
    let chat_mtime = if force_check { None } else { latest_chat_mtime_secs() };
    if !should_sync_for_config(&cfg, chat_mtime, force_check) {
        return;
    }
    if let Ok(synced) = quota::sync_cli_quota().await {
        if synced.matched_account {
            let _ = app.emit("state-changed", ());
        }
    }
}

/// Fast non-blocking check when the panel opens: only invokes CLI if chat activity
/// happened after the last recorded quota sync and the cooldown has elapsed.
pub fn maybe_sync_on_open(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        run_quiet_sync(&app, false).await;
    });
}

/// Zero-polling OS-level directory change watcher (`FindFirstChangeNotificationW` on Windows).
/// Sleeps inside the kernel at 0% CPU until Antigravity writes conversation files, then debounces
/// and syncs quotas quietly via the official CLI with a 3-minute cooldown.
#[cfg(windows)]
pub fn spawn_chat_watcher(app: AppHandle) {
    let dirs = watch_targets();
    if dirs.is_empty() {
        return;
    }

    let (tx, mut rx) = mpsc::channel::<()>(4);

    let _ = std::thread::Builder::new()
        .name("agy-chat-watch".into())
        .spawn(move || {
            use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
            use windows_sys::Win32::Storage::FileSystem::{
                FindCloseChangeNotification, FindFirstChangeNotificationW,
                FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME,
                FILE_NOTIFY_CHANGE_LAST_WRITE,
            };
            use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

            let mut handles: Vec<HANDLE> = Vec::new();
            for dir in dirs {
                let wide: Vec<u16> = dir
                    .as_os_str()
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let h = unsafe {
                    FindFirstChangeNotificationW(
                        wide.as_ptr(),
                        0, // non-recursive: only watch the conversations folder itself
                        FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                    )
                };
                if !h.is_null() && h != INVALID_HANDLE_VALUE {
                    handles.push(h);
                }
            }
            if handles.is_empty() {
                return;
            }

            loop {
                let res = unsafe {
                    WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE)
                };
                if res >= WAIT_OBJECT_0 && (res - WAIT_OBJECT_0) < handles.len() as u32 {
                    let idx = (res - WAIT_OBJECT_0) as usize;
                    if tx.try_send(()).is_err() && tx.is_closed() {
                        break;
                    }
                    let ok = unsafe { FindNextChangeNotification(handles[idx]) };
                    if ok == 0 {
                        let _ = unsafe { FindCloseChangeNotification(handles[idx]) };
                        handles.remove(idx);
                        if handles.is_empty() {
                            break;
                        }
                    }
                } else {
                    break;
                }
            }

            for h in handles {
                let _ = unsafe { FindCloseChangeNotification(h) };
            }
        });

    tauri::async_runtime::spawn(async move {
        while rx.recv().await.is_some() {
            // Wait until chat streaming settles for DEBOUNCE_SECS before spawning agy CLI.
            loop {
                tokio::select! {
                    maybe = rx.recv() => {
                        if maybe.is_none() {
                            return;
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(DEBOUNCE_SECS)) => {
                        break;
                    }
                }
            }
            run_quiet_sync(&app, true).await;
        }
    });
}

#[cfg(not(windows))]
pub fn spawn_chat_watcher(_app: AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{AccountEntry, QuotaData};

    fn sample_cfg(auto: bool, updated_at: Option<&str>) -> AppConfig {
        let mut cfg = AppConfig::default();
        cfg.settings.auto_refresh_on_chat = auto;
        cfg.accounts.push(AccountEntry {
            id: "a1".into(),
            email: "user@example.test".into(),
            bound: true,
            color: None,
            quota: QuotaData {
                updated_at: updated_at.map(str::to_owned),
                ..Default::default()
            },
        });
        cfg
    }

    #[test]
    fn skips_sync_when_disabled_or_no_newer_chat() {
        LAST_AUTO_OR_MANUAL_SYNC_SECS.store(0, Ordering::Relaxed);
        let disabled = sample_cfg(false, None);
        assert!(!should_sync_for_config(&disabled, Some(2000), false));

        let enabled = sample_cfg(true, Some("2026-12-07T10:00:00Z"));
        let before = DateTime::parse_from_rfc3339("2026-12-07T09:59:00Z").unwrap().timestamp();
        let after = DateTime::parse_from_rfc3339("2026-12-07T10:05:00Z").unwrap().timestamp();
        assert!(!should_sync_for_config(&enabled, Some(before), false));
        assert!(should_sync_for_config(&enabled, Some(after), false));
    }
}
