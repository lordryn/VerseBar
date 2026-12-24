//! RSI Citizen Dossier & Spectrum Autocomplete Resolver (`RsiDossierResolver`).

use std::sync::LazyLock;
use std::time::Duration;

use chrono::{NaiveDate, Utc};
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

static RE_HANDLE_VALID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_\-]{2,25}$").unwrap());
static RE_HTML_TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_ORG_BADGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/orgs/([A-Za-z0-9_\-]+)").unwrap());

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RsiOrgSummary {
    pub sid: String,
    pub name: String,
    pub rank: String,
    pub members: i32,
    pub redacted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RsiDossierProfile {
    pub ok: bool,
    pub handle: String,
    pub display_name: String,
    pub uee_record: String,
    pub enlisted: String,
    pub account_age: String,
    pub account_age_days: i32,
    pub is_new_account: bool,
    pub main_org: Option<RsiOrgSummary>,
    pub affiliated_orgs: Vec<RsiOrgSummary>,
    pub orgs_summary: String,
    pub profile_url: String,
    pub resolved_via: String,
    pub error: Option<String>,
}

pub struct RsiDossierResolver {
    http: Client,
}

impl Default for RsiDossierResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl RsiDossierResolver {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(8))
            .user_agent(concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) VerseBar/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Self { http }
    }

    pub async fn resolve_handle(&self, query: &str) -> RsiDossierProfile {
        let q = query.trim().trim_start_matches('@');
        if !RE_HANDLE_VALID.is_match(q) {
            return RsiDossierProfile {
                ok: false,
                handle: q.to_string(),
                error: Some("Invalid RSI handle format".to_string()),
                ..Default::default()
            };
        }

        let url = format!("https://robertsspaceindustries.com/en/citizens/{}", q);
        if let Ok(resp) = self.http.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(html) = resp.text().await {
                    let handle = extract_dossier_field(&html, r"Handle\s*name")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| q.to_string());
                    let uee = extract_dossier_field(&html, r"UEE\s*Citizen\s*Record")
                        .unwrap_or_default();
                    let enlisted = extract_dossier_field(&html, r"Enlisted").unwrap_or_default();
                    let (age_days, mut age_str) = compute_account_age(&enlisted);
                    let is_new = age_days > 0 && age_days < 120;
                    if is_new && !age_str.contains("(NEW)") {
                        age_str.push_str(" (NEW)");
                    }

                    let sid = extract_dossier_field(&html, r"Spectrum\s*Identification\s*\(SID\)")
                        .unwrap_or_default();
                    let rank = extract_dossier_field(&html, r"Organization\s*rank")
                        .unwrap_or_default();

                    let (main_org, orgs_summary) = if !sid.is_empty() {
                        let org = RsiOrgSummary {
                            sid: sid.clone(),
                            name: sid.clone(),
                            rank: rank.clone(),
                            members: 0,
                            redacted: false,
                        };
                        let sum = if rank.is_empty() {
                            format!("[{}]", sid)
                        } else {
                            format!("[{}] ({})", sid, rank)
                        };
                        (Some(org), sum)
                    } else if html.to_ascii_lowercase().contains("redacted") {
                        (
                            Some(RsiOrgSummary {
                                sid: "REDACTED".to_string(),
                                name: "REDACTED".to_string(),
                                rank: String::new(),
                                members: 0,
                                redacted: true,
                            }),
                            "[REDACTED]".to_string(),
                        )
                    } else {
                        (None, "No Org (Freelancer)".to_string())
                    };

                    return RsiDossierProfile {
                        ok: true,
                        handle: handle.clone(),
                        display_name: handle,
                        uee_record: uee,
                        enlisted,
                        account_age: age_str,
                        account_age_days: age_days,
                        is_new_account: is_new,
                        main_org,
                        affiliated_orgs: Vec::new(),
                        orgs_summary,
                        profile_url: url,
                        resolved_via: "rsi_dossier".to_string(),
                        error: None,
                    };
                }
            }
        }

        // Spectrum autocomplete fallback
        if let Ok(resp) = self
            .http
            .post("https://robertsspaceindustries.com/api/spectrum/search/member/autocomplete")
            .json(&json!({
                "community_id": null,
                "text": q,
                "ignore_self": false
            }))
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                if let Some(member) = val
                    .get("data")
                    .and_then(|d| d.get("members"))
                    .and_then(Value::as_array)
                    .and_then(|arr| {
                        arr.iter()
                            .find(|m| {
                                m.get("nickname")
                                    .and_then(Value::as_str)
                                    .map(|n| n.eq_ignore_ascii_case(q))
                                    .unwrap_or(false)
                            })
                            .or_else(|| arr.first())
                    })
                {
                    let nick = member
                        .get("nickname")
                        .and_then(Value::as_str)
                        .unwrap_or(q)
                        .to_string();
                    let disp = member
                        .get("displayname")
                        .and_then(Value::as_str)
                        .unwrap_or(&nick)
                        .to_string();
                    let mut main_org = None;
                    let mut orgs_summary = "Spectrum Contact".to_string();
                    if let Some(badges) = member
                        .get("meta")
                        .and_then(|m| m.get("badges"))
                        .and_then(Value::as_array)
                    {
                        for b in badges {
                            let s = b.to_string();
                            if let Some(caps) = RE_ORG_BADGE.captures(&s) {
                                let sid = caps[1].to_ascii_uppercase();
                                orgs_summary = format!("[{}]", sid);
                                main_org = Some(RsiOrgSummary {
                                    sid,
                                    name: String::new(),
                                    rank: String::new(),
                                    members: 0,
                                    redacted: false,
                                });
                                break;
                            }
                        }
                    }
                    return RsiDossierProfile {
                        ok: true,
                        handle: nick.clone(),
                        display_name: disp,
                        profile_url: format!("https://robertsspaceindustries.com/en/citizens/{}", nick),
                        main_org,
                        orgs_summary,
                        resolved_via: "spectrum_autocomplete".to_string(),
                        ..Default::default()
                    };
                }
            }
        }

        RsiDossierProfile {
            ok: false,
            handle: q.to_string(),
            error: Some("Citizen dossier not found".to_string()),
            ..Default::default()
        }
    }
}

fn extract_dossier_field(html: &str, label_pattern: &str) -> Option<String> {
    let pat = format!(
        r#"(?is)<span[^>]*class="[^"]*label[^"]*"[^>]*>\s*{}\s*</span>[\s\S]{{0,180}}?<strong[^>]*class="[^"]*value[^"]*"[^>]*>([\s\S]*?)</strong>"#,
        label_pattern
    );
    let re = Regex::new(&pat).ok()?;
    let caps = re.captures(html)?;
    let raw = &caps[1];
    let stripped = RE_HTML_TAGS.replace_all(raw, "");
    Some(stripped.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn compute_account_age(enlisted: &str) -> (i32, String) {
    let cleaned = enlisted.replace(',', " ");
    let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    for fmt in ["%b %d %Y", "%B %d %Y", "%Y-%m-%d"] {
        if let Ok(date) = NaiveDate::parse_from_str(&normalized, fmt) {
            let days = (Utc::now().date_naive() - date).num_days().max(0) as i32;
            let years = days / 365;
            let months = (days % 365) / 30;
            let label = if years > 0 {
                format!("{}y {}m", years, months)
            } else if months > 0 {
                format!("{}m", months)
            } else {
                format!("{}d", days)
            };
            return (days, label);
        }
    }
    (0, String::new())
}
