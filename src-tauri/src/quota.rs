use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};

use crate::cred_win::{
    capture_live_credential, extract_oauth_tokens, load_encrypted_slot, load_oauth_secret,
    save_encrypted_slot, update_snapshot_access_token,
};
use crate::storage::{AppConfig, QuotaData};

const HOSTS: &[&str] = &[
    "https://daily-cloudcode-pa.googleapis.com",
    "https://cloudcode-pa.googleapis.com",
];
fn hub_user_agent() -> String {
    let ver = std::env::var("LOCALAPPDATA")
        .ok()
        .map(|p| {
            std::path::PathBuf::from(p)
                .join("Programs")
                .join("Antigravity")
                .join("version")
        })
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "2.38.0".to_string());
    format!("antigravity/hub/{ver} windows/amd64")
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct QuotaRefreshOutcome {
    pub updated: bool,
    pub quota: QuotaData,
    pub message: String,
}

pub async fn fetch_google_userinfo_email(access_token: &str) -> Option<String> {
    if access_token.trim().is_empty() {
        return None;
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .build()
        .ok()?;
    let resp = client
        .get("https://www.googleapis.com/oauth2/v2/userinfo")
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    val.get("email")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn resolve_access_token(cfg: &AppConfig, slot_id: &str) -> Result<String, String> {
    // "Marked current" does not guarantee the running AGY session changed accounts.
    let live = cfg.accounts.iter()
        .find(|account| account.id == slot_id && account.id == cfg.active_id)
        .and_then(|account| capture_live_credential().ok().filter(|snap| snap.matches_email(&account.email)));
    let mut snap = if let Some(live) = live {
        // Keep the matching slot in sync only if the live token is usable.
        if let Some(info) = extract_oauth_tokens(&live) {
            if let Some(token) = info.access_token.filter(|token| !token.is_empty()) {
                if info.expiry.as_deref().is_some_and(is_expiry_fresh) {
                    let _ = save_encrypted_slot(slot_id, &live);
                    return Ok(token);
                }
            }
        }
        load_encrypted_slot(slot_id).unwrap_or(live)
    } else {
        load_encrypted_slot(slot_id)?
    };

    let info = extract_oauth_tokens(&snap)
        .ok_or_else(|| "Credential does not contain readable OAuth token JSON".to_string())?;

    let token_valid = match (&info.access_token, &info.expiry) {
        (Some(tok), Some(exp)) if !tok.is_empty() => is_expiry_fresh(exp),
        (Some(tok), None) if !tok.is_empty() => true,
        _ => false,
    };

    if token_valid {
        if let Some(tok) = info.access_token {
            return Ok(tok);
        }
    }

    let client_id = cfg
        .settings
        .oauth_client_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("AGY_OAUTH_CLIENT_ID").ok())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Session expired. Re-login in Antigravity and sync the account.".to_string())?;

    let client_secret = load_oauth_secret()
        .or_else(|| std::env::var("AGY_OAUTH_CLIENT_SECRET").ok())
        .filter(|s| !s.trim().is_empty());

    let Some(refresh_token) = info.refresh_token.filter(|s| !s.is_empty()) else {
        return Err("Session expired and no refresh_token present; re-login once in Antigravity.".to_string());
    };

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut form = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token),
        ("client_id", client_id),
    ];
    if let Some(secret) = client_secret {
        form.push(("client_secret", secret));
    }

    let resp = client
        .post("https://oauth2.googleapis.com/token")
        .form(&form)
        .send()
        .await
        .map_err(|e| format!("OAuth refresh request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "OAuth refresh HTTP {}. Re-login once in Antigravity if access was revoked.",
            resp.status().as_u16()
        ));
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid OAuth response: {e}"))?;

    let fresh_token = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "OAuth refresh response missing access_token".to_string())?;

    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3500);

    // Persist the freshly minted access_token into the encrypted vault slot to avoid repeated token exchanges
    if update_snapshot_access_token(&mut snap, &fresh_token, expires_in) {
        let _ = save_encrypted_slot(slot_id, &snap);
    }

    Ok(fresh_token)
}

fn is_expiry_fresh(expiry: &str) -> bool {
    if let Ok(dt) = DateTime::parse_from_rfc3339(expiry) {
        return dt.with_timezone(&Utc) > Utc::now() + Duration::seconds(60);
    }
    false
}

pub async fn fetch_quota_for_slot(
    cfg: &AppConfig,
    slot_id: &str,
    existing: &QuotaData,
) -> Result<QuotaRefreshOutcome, String> {
    let token = resolve_access_token(cfg, slot_id).await?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut min_five: Option<(u8, Option<String>)> = None;
    let mut min_week: Option<(u8, Option<String>)> = None;
    let mut last_err: Option<String> = None;

    let ua = hub_user_agent();

    // Query daily (primary for Hub Gemini summary) with production fallback
    for host in HOSTS {
        let project = fetch_project(&client, host, &token, &ua).await;

        if let Ok((sf_pct, sf_rst, sw_pct, sw_rst)) =
            fetch_quota_summary(&client, host, &token, project.as_deref(), &ua).await
        {
            merge_min(&mut min_five, sf_pct, sf_rst);
            merge_min(&mut min_week, sw_pct, sw_rst);
        }

        if min_five.is_none() || min_week.is_none() {
            match fetch_available_models(&client, host, &token, project.as_deref(), &ua).await {
                Ok((f_pct, f_rst, w_pct, w_rst)) => {
                    if min_five.is_none() {
                        merge_min(&mut min_five, f_pct, f_rst);
                    }
                    if min_week.is_none() {
                        merge_min(&mut min_week, w_pct, w_rst);
                    }
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        if min_five.is_some() && min_week.is_some() {
            break;
        }
    }

    if min_five.is_none() && min_week.is_none() {
        return Err(last_err.unwrap_or_else(|| "Quota endpoint returned no buckets".to_string()));
    }

    let mut result = existing.clone();
    if let Some((pct, rst)) = min_five {
        apply_quota_window(&mut result.five_pct, &mut result.five_reset_at, pct, rst);
    }
    if let Some((pct, rst)) = min_week {
        apply_quota_window(&mut result.week_pct, &mut result.week_reset_at, pct, rst);
    }
    result.updated_at = Some(Utc::now().to_rfc3339());
    result.source = Some("auto".to_string());

    Ok(QuotaRefreshOutcome {
        updated: true,
        quota: result,
        message: "Quota synced".to_string(),
    })
}

fn apply_quota_window(pct: &mut Option<u8>, reset: &mut Option<String>, new_pct: u8, new_reset: Option<String>) {
    if new_pct == 100 {
        *reset = None;
    } else if new_reset.is_some() || *pct == Some(100) {
        *reset = new_reset;
    }
    *pct = Some(new_pct);
}

fn quota_percent(raw: f64) -> u8 {
    let clamped = raw.clamp(0.0, 100.0);
    if clamped == 100.0 { 100 } else { (clamped.round() as u8).min(99) }
}

fn merge_min(
    slot: &mut Option<(u8, Option<String>)>,
    pct: Option<u8>,
    reset: Option<String>,
) {
    let Some(p) = pct else {
        return;
    };
    // A full bucket can advertise a rolling placeholder, not a used bucket's reset.
    let reset = if p == 100 { None } else { reset };
    match slot {
        None => *slot = Some((p, reset)),
        Some((cur_p, cur_rst)) => {
            if p < *cur_p {
                *slot = Some((p, reset.or_else(|| cur_rst.clone())));
            } else if p == *cur_p && cur_rst.is_none() && reset.is_some() {
                *cur_rst = reset;
            }
        }
    }
}

async fn fetch_project(
    client: &reqwest::Client,
    host: &str,
    token: &str,
    ua: &str,
) -> Option<String> {
    let url = format!("{host}/v1internal:loadCodeAssist");
    let resp = client
        .post(&url)
        .bearer_auth(token)
        .header("User-Agent", ua)
        .json(&json!({ "metadata": { "ideType": "ANTIGRAVITY" } }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    val.get("cloudaicompanionProject")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
}

async fn fetch_available_models(
    client: &reqwest::Client,
    host: &str,
    token: &str,
    project: Option<&str>,
    ua: &str,
) -> Result<(Option<u8>, Option<String>, Option<u8>, Option<String>), String> {
    let url = format!("{host}/v1internal:fetchAvailableModels");
    let effective_proj = project.filter(|p| *p != "aicode-consumers");

    let mut val_opt: Option<Value> = None;
    let mut last_status = 0u16;

    let candidates: Vec<Value> = match effective_proj {
        Some(p) => vec![json!({ "project": p }), json!({})],
        None => vec![json!({})],
    };

    for body in candidates {
        let resp = client
            .post(&url)
            .bearer_auth(token)
            .header("User-Agent", ua)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("fetchAvailableModels failed: {e}"))?;
        last_status = resp.status().as_u16();
        if resp.status().is_success() {
            val_opt = Some(
                resp.json()
                    .await
                    .map_err(|e| format!("fetchAvailableModels JSON error: {e}"))?,
            );
            break;
        }
    }

    let Some(val) = val_opt else {
        return Err(format!("fetchAvailableModels HTTP {last_status}"));
    };

    let mut min_five: Option<(u8, Option<String>)> = None;
    let mut min_week: Option<(u8, Option<String>)> = None;

    if let Some(models) = val.get("models").and_then(|v| v.as_object()) {
        for (name, m) in models {
            // Skip lightweight autocomplete tab models that never reflect chat quota
            if name.starts_with("tab_") || name.contains("observer") {
                continue;
            }
            let Some(qi) = m.get("quotaInfo") else {
                continue;
            };
            let Some(frac) = qi.get("remainingFraction").and_then(|v| v.as_f64()) else {
                continue;
            };
            let pct = quota_percent(frac * 100.0);
            let reset = qi
                .get("resetTime")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let lower = name.to_ascii_lowercase();
            let is_weekly = lower.contains("week") || lower.contains("7d");
            if is_weekly {
                merge_min(&mut min_week, Some(pct), reset);
            } else {
                merge_min(&mut min_five, Some(pct), reset);
            }
        }
    }

    Ok((
        min_five.as_ref().map(|(p, _)| *p),
        min_five.and_then(|(_, r)| r),
        min_week.as_ref().map(|(p, _)| *p),
        min_week.and_then(|(_, r)| r),
    ))
}

async fn fetch_quota_summary(
    client: &reqwest::Client,
    host: &str,
    token: &str,
    project: Option<&str>,
    ua: &str,
) -> Result<(Option<u8>, Option<String>, Option<u8>, Option<String>), String> {
    let url = format!("{host}/v1internal:retrieveUserQuotaSummary");
    let effective_proj = project.filter(|p| *p != "aicode-consumers");

    let mut val_opt: Option<Value> = None;
    let mut last_status = 0u16;

    let candidates: Vec<Value> = match effective_proj {
        Some(p) => vec![json!({ "project": p }), json!({})],
        None => vec![json!({})],
    };

    for body in candidates {
        let resp = client
            .post(&url)
            .bearer_auth(token)
            .header("User-Agent", ua)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("retrieveUserQuotaSummary failed: {e}"))?;
        last_status = resp.status().as_u16();
        if resp.status().is_success() {
            val_opt = Some(
                resp.json()
                    .await
                    .map_err(|e| format!("retrieveUserQuotaSummary JSON error: {e}"))?,
            );
            break;
        }
    }

    let Some(val) = val_opt else {
        return Err(format!("retrieveUserQuotaSummary HTTP {last_status}"));
    };

    let mut gemini_five: Option<(u8, Option<String>)> = None;
    let mut gemini_week: Option<(u8, Option<String>)> = None;
    let mut fallback_five: Option<(u8, Option<String>)> = None;
    let mut fallback_week: Option<(u8, Option<String>)> = None;

    // Prefer Gemini primary groups over 3P-only groups if present, otherwise take tightest across all groups
    if let Some(groups) = val.get("groups").and_then(|v| v.as_array()) {
        for grp in groups {
            let gname = grp
                .get("displayName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_gemini = gname.contains("gemini");
            if is_gemini {
                collect_buckets(grp, &mut gemini_five, &mut gemini_week);
            }
            collect_buckets(grp, &mut fallback_five, &mut fallback_week);
        }
    } else {
        collect_buckets(&val, &mut fallback_five, &mut fallback_week);
    }

    let final_five = gemini_five.or(fallback_five);
    let final_week = gemini_week.or(fallback_week);

    Ok((
        final_five.as_ref().map(|(p, _)| *p),
        final_five.and_then(|(_, r)| r),
        final_week.as_ref().map(|(p, _)| *p),
        final_week.and_then(|(_, r)| r),
    ))
}

fn collect_buckets(
    node: &Value,
    min_five: &mut Option<(u8, Option<String>)>,
    min_week: &mut Option<(u8, Option<String>)>,
) {
    match node {
        Value::Array(arr) => {
            for item in arr {
                collect_buckets(item, min_five, min_week);
            }
        }
        Value::Object(map) => {
            let pct_opt = map
                .get("remainingFraction")
                .and_then(|v| v.as_f64())
                .map(|f| quota_percent(f * 100.0))
                .or_else(|| {
                    map.get("remainingPercentage")
                        .and_then(|v| v.as_f64())
                        .map(quota_percent)
                });

            if let Some(pct) = pct_opt {
                let id_str = [
                    map.get("window").and_then(|v| v.as_str()).unwrap_or(""),
                    map.get("bucketId").and_then(|v| v.as_str()).unwrap_or(""),
                    map.get("bucket_id").and_then(|v| v.as_str()).unwrap_or(""),
                    map.get("windowType").and_then(|v| v.as_str()).unwrap_or(""),
                    map.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                ]
                .join(" ")
                .to_ascii_lowercase();

                let reset = map
                    .get("resetTime")
                    .or_else(|| map.get("reset_time"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                if id_str.contains("week") || id_str.contains("7d") {
                    merge_min(min_week, Some(pct), reset);
                } else if id_str.contains("5h")
                    || id_str.contains("five")
                    || id_str.contains("rolling")
                    || id_str.contains("hour")
                {
                    merge_min(min_five, Some(pct), reset);
                }
            }

            for v in map.values() {
                if v.is_object() || v.is_array() {
                    collect_buckets(v, min_five, min_week);
                }
            }
        }
        _ => {}
    }
}
