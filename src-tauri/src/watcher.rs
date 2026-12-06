use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

use crate::process_win::is_antigravity_running;
use crate::quota::fetch_quota_for_slot;
use crate::storage::{load_config, save_quota_updates};

const DEBOUNCE_SECS: u64 = 15;
const COOLDOWN_SECS: u64 = 120;

fn antigravity_state_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let base = PathBuf::from(home).join(".gemini").join("antigravity");
        if base.exists() {
            dirs.push(base.clone());
        }
        let conv = base.join("conversations");
        if conv.exists() {
            dirs.push(conv);
        }
    }
    dirs
}

fn is_chat_activity_event(ev: &Event) -> bool {
    match ev.kind {
        EventKind::Modify(_) | EventKind::Create(_) => {}
        _ => return false,
    }
    ev.paths.iter().any(|p| {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let parent = p
            .parent()
            .and_then(|d| d.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");
        parent.eq_ignore_ascii_case("conversations")
            || name.eq_ignore_ascii_case("conversation_summaries.db-wal")
            || name.eq_ignore_ascii_case("conversation_summaries.db")
    })
}

/// Zero-polling OS-level file watcher (ReadDirectoryChangesW on Windows).
/// The native watcher signals the async task; no sleeping helper thread is needed.
pub fn spawn_chat_activity_watcher(app: AppHandle) {
    let watch_dirs = antigravity_state_dirs();
    if watch_dirs.is_empty() {
        return;
    }

    let (tx, mut rx) = mpsc::channel::<()>(8);

    tauri::async_runtime::spawn(async move {
        let Ok(mut watcher) = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(ev) = res {
                    if is_chat_activity_event(&ev) {
                        let _ = tx.try_send(());
                    }
                }
            },
            notify::Config::default(),
        ) else {
            return;
        };

        let mut watching = false;
        for dir in &watch_dirs {
            watching |= watcher.watch(dir, RecursiveMode::NonRecursive).is_ok();
        }
        if !watching {
            return;
        }
        let mut last_refresh: Option<Instant> = None;

        while rx.recv().await.is_some() {
            // Debounce bursty streaming writes until chat settles for DEBOUNCE_SECS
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

            if let Some(prev) = last_refresh {
                if prev.elapsed() < Duration::from_secs(COOLDOWN_SECS) {
                    continue;
                }
            }

            if !is_antigravity_running() {
                continue;
            }

            let Ok(cfg) = load_config() else {
                continue;
            };
            if !cfg.settings.auto_refresh_on_chat {
                continue;
            }

            let active_id = cfg.active_id.clone();
            let Some(acc) = cfg.accounts.iter().find(|a| a.id == active_id).cloned() else {
                continue;
            };
            if !acc.bound {
                continue;
            }

            if let Ok(outcome) = fetch_quota_for_slot(&cfg, &active_id, &acc.quota).await {
                let _ = save_quota_updates([(active_id, acc.email, outcome.quota)]);
                last_refresh = Some(Instant::now());
                let _ = app.emit("state-changed", ());
            }
        }
    });
}
