//! RSI Citizen Dossier, Organization & Spectrum Autocomplete Resolver (`RsiDossierResolver`).

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{NaiveDate, Utc};
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::task::JoinSet;
use url::Url;

static RE_HANDLE_VALID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_\-]{2,25}$").unwrap());
static RE_QUERY_VALID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9\[\(][A-Za-z0-9_\-\.\[\]\(\) ]{1,35}$").unwrap());
static RE_HTML_TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_ORG_BADGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/orgs/([A-Za-z0-9_\-]+)").unwrap());
static RE_ORG_LINK_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<a[^>]*href\s*=\s*["'][^"']*/orgs/([A-Za-z0-9_\-]+)["'][^>]*>([\s\S]*?)</a>"#)
        .unwrap()
});
static RE_ORG_MEMBERS_SPAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<span[^>]*class="[^"]*\b(?:members|count)\b[^"]*"[^>]*>\s*([\d,]+)\s*members?\s*</span>"#)
        .unwrap()
});
static RE_ORG_MEMBERS_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d[\d,]*)\s+members?\b").unwrap());
static RE_ORG_PAGE_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<h1[^>]*>([\s\S]*?)\s*/\s*<span[^>]*class="[^"]*\bsymbol\b[^"]*"[^>]*>([A-Za-z0-9_\-]+)</span>"#)
        .unwrap()
});
static RE_PROFILE_MONIKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<div[^>]*class="[^"]*\bprofile\b[^"]*"[^>]*>[\s\S]{0,1600}?<div[^>]*class="[^"]*\binfo\b[^"]*"[^>]*>[\s\S]{0,300}?<strong[^>]*class="[^"]*\bvalue\b[^"]*"[^>]*>([\s\S]*?)</strong>"#)
        .unwrap()
});
static RE_MAIN_ORG_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<div[^>]*class="[^"]*\bmain-org\b([^"]*)"[^>]*>([\s\S]*?)(?:<span[^>]*class="[^"]*\bdeco-separator\b|<div[^>]*class="[^"]*\bleft-col\b)"#)
        .unwrap()
});
static RE_ORG_BOX_SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<div[^>]*class="([^"]*\bbox-content\s+org\b[^"]*)"[^>]*>"#).unwrap()
});
static RE_NUMERIC_ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&#(x[0-9A-Fa-f]+|\d+);").unwrap());

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RsiOrgSummary {
    pub sid: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rank: String,
    #[serde(default)]
    pub members: i32,
    #[serde(default)]
    pub redacted: bool,
    #[serde(default)]
    pub url: String,
}

impl RsiOrgSummary {
    pub fn effective_url(&self) -> Option<String> {
        if self.redacted {
            return None;
        }
        if !self.url.trim().is_empty() {
            return Some(self.url.clone());
        }
        let u = org_profile_url(&self.sid);
        if u.is_empty() {
            None
        } else {
            Some(u)
        }
    }

    /// Compact inline badge suitable for sightings, kill logs & HUD rows (e.g. `[ACTIVEE · 841]`).
    pub fn compact_chip_label(&self) -> String {
        if self.redacted {
            return "[REDACTED]".to_string();
        }
        let sid = self.sid.trim();
        if sid.is_empty() {
            return String::new();
        }
        if self.members > 0 {
            format!("[{} · {}]", sid, format_member_count(self.members))
        } else {
            format!("[{}]", sid)
        }
    }

    /// Detailed summary line for dossier cards.
    pub fn detail_label(&self) -> String {
        if self.redacted {
            return "[REDACTED]".to_string();
        }
        let sid = self.sid.trim();
        let name = self.name.trim();
        let mut head = if !sid.is_empty() && !name.is_empty() && !name.eq_ignore_ascii_case(sid) {
            format!("[{}] {}", sid, name)
        } else if !sid.is_empty() {
            format!("[{}]", sid)
        } else {
            name.to_string()
        };
        let mut meta = Vec::new();
        if !self.rank.trim().is_empty() {
            meta.push(self.rank.trim().to_string());
        }
        if self.members > 0 {
            meta.push(format!("{} members", format_member_count(self.members)));
        }
        if !meta.is_empty() {
            head.push_str(&format!(" ({})", meta.join(" · ")));
        }
        head
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RsiSuggestion {
    pub handle: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub org_sid: String,
    #[serde(default)]
    pub org_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RsiDossierProfile {
    pub ok: bool,
    pub handle: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub uee_record: String,
    #[serde(default)]
    pub enlisted: String,
    #[serde(default)]
    pub account_age: String,
    #[serde(default)]
    pub account_age_days: i32,
    #[serde(default)]
    pub is_new_account: bool,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub fluency: String,
    #[serde(default)]
    pub main_org: Option<RsiOrgSummary>,
    #[serde(default)]
    pub affiliated_orgs: Vec<RsiOrgSummary>,
    #[serde(default)]
    pub orgs_summary: String,
    #[serde(default)]
    pub profile_url: String,
    #[serde(default)]
    pub resolved_via: String,
    #[serde(default)]
    pub orgs_incomplete: bool,
    #[serde(default)]
    pub suggestions: Vec<RsiSuggestion>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SpectrumMemberHint {
    pub handle: String,
    pub display_name: String,
    pub spectrum_id: String,
    pub org_sid: String,
    pub org_name: String,
    pub backer_badge: String,
}

pub fn is_valid_handle_str(raw: &str) -> bool {
    let clean = raw.trim().trim_start_matches('@');
    RE_HANDLE_VALID.is_match(clean)
}

fn build_rsi_path_url(segments: &[&str]) -> String {
    let Ok(mut url) = Url::parse("https://robertsspaceindustries.com") else {
        return String::new();
    };
    if let Ok(mut segs) = url.path_segments_mut() {
        segs.clear();
        for s in segments {
            segs.push(s);
        }
    }
    url.to_string()
}

pub fn citizen_profile_url(handle: &str) -> String {
    let clean = handle.trim().trim_start_matches('@');
    if clean.is_empty() || !RE_HANDLE_VALID.is_match(clean) {
        return String::new();
    }
    build_rsi_path_url(&["en", "citizens", clean])
}

pub fn org_profile_url(sid: &str) -> String {
    let clean = sid.trim().trim_matches(|c| c == '[' || c == ']');
    if clean.is_empty()
        || clean.eq_ignore_ascii_case("REDACTED")
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return String::new();
    }
    build_rsi_path_url(&["en", "orgs", &clean.to_ascii_uppercase()])
}

pub fn format_member_count(members: i32) -> String {
    if members <= 0 {
        return "0".to_string();
    }
    let s = members.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

pub fn format_orgs_summary(
    main_org: Option<&RsiOrgSummary>,
    affiliated_orgs: &[RsiOrgSummary],
) -> String {
    let mut parts = Vec::new();
    if let Some(m) = main_org {
        let label = m.detail_label();
        if !label.is_empty() {
            parts.push(label);
        }
    }
    if !affiliated_orgs.is_empty() {
        let aff: Vec<String> = affiliated_orgs
            .iter()
            .take(4)
            .map(RsiOrgSummary::detail_label)
            .filter(|s| !s.is_empty())
            .collect();
        if !aff.is_empty() {
            let mut line = format!("Affil: {}", aff.join(", "));
            if affiliated_orgs.len() > 4 {
                line.push_str(&format!(" (+{})", affiliated_orgs.len() - 4));
            }
            parts.push(line);
        }
    }
    if parts.is_empty() {
        "No Org (Freelancer)".to_string()
    } else {
        parts.join(" · ")
    }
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
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_default();
        Self { http }
    }

    pub async fn resolve_handle(&self, query: &str) -> RsiDossierProfile {
        let q = query
            .trim()
            .trim_start_matches('@')
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if q.is_empty() || !RE_QUERY_VALID.is_match(&q) {
            return RsiDossierProfile {
                ok: false,
                handle: q,
                error: Some("Invalid RSI handle or moniker format".to_string()),
                ..Default::default()
            };
        }

        let looks_like_handle = RE_HANDLE_VALID.is_match(&q);
        let (spec_cands, direct_pages) = tokio::join!(
            self.query_spectrum_autocomplete(&q),
            async {
                if looks_like_handle {
                    Some(self.fetch_citizen_pages(&q).await)
                } else {
                    None
                }
            }
        );

        let matched_spec = select_exact_spectrum_match(&q, &spec_cands);
        let suggestions = build_suggestions(&spec_cands);

        // Prefer the direct citizen page when it returned 200; otherwise if Spectrum mapped
        // a Community Moniker (or differing casing) to a canonical nickname, fetch its pages.
        let mut target_handle = q.clone();
        let mut html_main: Option<String> = None;
        let mut html_orgs: Option<String> = None;
        let mut page_status: Option<u16> = None;

        if let Some((st_m, body_m, body_o)) = direct_pages {
            page_status = Some(st_m);
            if st_m == 200 {
                html_main = body_m;
                html_orgs = body_o;
            }
        }

        if html_main.is_none() {
            if let Some(ref spec) = matched_spec {
                if !spec.handle.is_empty() && !spec.handle.eq_ignore_ascii_case(&q) {
                    target_handle = spec.handle.clone();
                    let (st_m, body_m, body_o) = self.fetch_citizen_pages(&target_handle).await;
                    page_status = Some(st_m);
                    if st_m == 200 {
                        html_main = body_m;
                        html_orgs = body_o;
                    }
                }
            }
        }

        if let Some(main_html) = html_main {
            let mut profile = parse_citizen_and_orgs_html(
                &target_handle,
                &main_html,
                html_orgs.as_deref(),
                matched_spec.as_ref(),
            );
            self.enrich_missing_org_members(&mut profile).await;
            return profile;
        }

        // Spectrum-backed fallback when `/en/citizens/<handle>` 404s or rate-limits.
        if let Some(spec) = matched_spec {
            let mut profile = build_spectrum_only_profile(&spec, page_status != Some(404));
            self.enrich_missing_org_members(&mut profile).await;
            return profile;
        }

        let err_msg = if !suggestions.is_empty() {
            format!("No exact match for '{}' — see Spectrum suggestions", q)
        } else if let Some(st) = page_status {
            if st == 404 {
                "Citizen dossier not found".to_string()
            } else {
                format!("RSI lookup failed (HTTP {})", st)
            }
        } else {
            "Citizen dossier not found".to_string()
        };

        RsiDossierProfile {
            ok: false,
            handle: q,
            suggestions,
            error: Some(err_msg),
            ..Default::default()
        }
    }

    async fn fetch_citizen_pages(&self, handle: &str) -> (u16, Option<String>, Option<String>) {
        let url_main = build_rsi_path_url(&["en", "citizens", handle]);
        let url_orgs = build_rsi_path_url(&["en", "citizens", handle, "organizations"]);
        let (r_main, r_orgs) = tokio::join!(self.http.get(&url_main).send(), self.http.get(&url_orgs).send());
        let (status_main, body_main) = match r_main {
            Ok(resp) => {
                let st = resp.status().as_u16();
                if resp.status().is_success() {
                    (st, resp.text().await.ok())
                } else {
                    (st, None)
                }
            }
            Err(_) => (0, None),
        };
        let body_orgs = match r_orgs {
            Ok(resp) if resp.status().is_success() => resp.text().await.ok(),
            _ => None,
        };
        (status_main, body_main, body_orgs)
    }

    async fn query_spectrum_autocomplete(&self, query: &str) -> Vec<SpectrumMemberHint> {
        let Ok(resp) = self
            .http
            .post("https://robertsspaceindustries.com/api/spectrum/search/member/autocomplete")
            .json(&json!({
                "community_id": null,
                "text": query,
                "ignore_self": false
            }))
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(val) = resp.json::<Value>().await else {
            return Vec::new();
        };
        val.get("data")
            .and_then(|d| d.get("members"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_spectrum_member_hint).collect())
            .unwrap_or_default()
    }

    pub async fn enrich_missing_org_members(&self, profile: &mut RsiDossierProfile) {
        let mut sids_to_fetch: Vec<String> = Vec::new();
        if let Some(ref m) = profile.main_org {
            if !m.redacted && !m.sid.is_empty() && m.members <= 0 {
                sids_to_fetch.push(m.sid.clone());
            }
        }
        for a in &profile.affiliated_orgs {
            if !a.redacted
                && !a.sid.is_empty()
                && a.members <= 0
                && !sids_to_fetch.iter().any(|s| s.eq_ignore_ascii_case(&a.sid))
            {
                sids_to_fetch.push(a.sid.clone());
            }
        }
        if sids_to_fetch.is_empty() {
            return;
        }
        sids_to_fetch.truncate(4);

        let mut join_set = JoinSet::new();
        for sid in sids_to_fetch {
            let http = self.http.clone();
            join_set.spawn(async move {
                let info = fetch_org_page_summary(&http, &sid).await;
                (sid, info)
            });
        }

        let mut updated = false;
        while let Some(res) = join_set.join_next().await {
            let Ok((sid, Some((members, name_opt)))) = res else {
                continue;
            };
            if let Some(ref mut m) = profile.main_org {
                if m.sid.eq_ignore_ascii_case(&sid) {
                    if members > 0 && m.members <= 0 {
                        m.members = members;
                        updated = true;
                    }
                    if let Some(ref n) = name_opt {
                        if m.name.is_empty() || m.name.eq_ignore_ascii_case(&m.sid) {
                            m.name = n.clone();
                            updated = true;
                        }
                    }
                }
            }
            for a in &mut profile.affiliated_orgs {
                if a.sid.eq_ignore_ascii_case(&sid) {
                    if members > 0 && a.members <= 0 {
                        a.members = members;
                        updated = true;
                    }
                    if let Some(ref n) = name_opt {
                        if a.name.is_empty() || a.name.eq_ignore_ascii_case(&a.sid) {
                            a.name = n.clone();
                            updated = true;
                        }
                    }
                }
            }
        }
        if updated {
            profile.orgs_summary =
                format_orgs_summary(profile.main_org.as_ref(), &profile.affiliated_orgs);
        }
    }
}

async fn fetch_org_page_summary(http: &Client, sid: &str) -> Option<(i32, Option<String>)> {
    let url = org_profile_url(sid);
    if url.is_empty() {
        return None;
    }
    let resp = http.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let html = resp.text().await.ok()?;
    Some(parse_org_page_summary_html(&html))
}

pub fn parse_org_page_summary_html(html: &str) -> (i32, Option<String>) {
    let members = RE_ORG_MEMBERS_SPAN
        .captures(html)
        .or_else(|| RE_ORG_MEMBERS_TEXT.captures(html))
        .and_then(|c| c[1].replace(',', "").parse::<i32>().ok())
        .unwrap_or(0);
    let name = RE_ORG_PAGE_TITLE
        .captures(html)
        .map(|c| clean_html_text(&c[1]))
        .filter(|s| !s.is_empty());
    (members, name)
}

pub fn parse_citizen_and_orgs_html(
    query_handle: &str,
    html_main: &str,
    html_orgs: Option<&str>,
    spectrum_hint: Option<&SpectrumMemberHint>,
) -> RsiDossierProfile {
    let handle = extract_dossier_field(html_main, r"Handle\s*name")
        .filter(|s| !s.is_empty())
        .or_else(|| spectrum_hint.map(|s| s.handle.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| query_handle.to_string());

    let display_name = RE_PROFILE_MONIKER
        .captures(html_main)
        .map(|c| clean_html_text(&c[1]))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            spectrum_hint
                .map(|s| s.display_name.clone())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| handle.clone());

    let uee = extract_dossier_field(html_main, r"UEE\s*Citizen\s*Record").unwrap_or_default();
    let enlisted = extract_dossier_field(html_main, r"Enlisted").unwrap_or_default();
    let location = extract_dossier_field(html_main, r"Location").unwrap_or_default();
    let fluency = extract_dossier_field(html_main, r"Fluency").unwrap_or_default();

    let (age_days, mut age_str, parsed_age) = compute_account_age(&enlisted);
    let is_new = parsed_age && (0..120).contains(&age_days);
    if is_new && !age_str.contains("(NEW)") {
        age_str.push_str(" (NEW)");
    }

    let (mut main_org, mut affiliated_orgs) = if let Some(orgs_html) = html_orgs {
        parse_organizations_page_html(orgs_html)
    } else {
        (None, Vec::new())
    };

    if main_org.is_none() {
        main_org = parse_main_org_from_citizen_html(html_main);
    }

    // Spectrum badge enrichment if org is missing or uncovered.
    if let Some(spec) = spectrum_hint {
        if !spec.org_sid.is_empty() {
            let sid_up = spec.org_sid.to_ascii_uppercase();
            let already_known = main_org
                .as_ref()
                .map(|m| m.sid.eq_ignore_ascii_case(&sid_up))
                .unwrap_or(false)
                || affiliated_orgs
                    .iter()
                    .any(|a| a.sid.eq_ignore_ascii_case(&sid_up));
            if !already_known {
                let org = RsiOrgSummary {
                    sid: sid_up.clone(),
                    name: if spec.org_name.is_empty() {
                        sid_up.clone()
                    } else {
                        spec.org_name.clone()
                    },
                    rank: String::new(),
                    members: 0,
                    redacted: false,
                    url: org_profile_url(&sid_up),
                };
                if main_org.is_none() {
                    main_org = Some(org);
                } else {
                    affiliated_orgs.push(org);
                }
            }
        }
    }

    let orgs_summary = format_orgs_summary(main_org.as_ref(), &affiliated_orgs);
    let profile_url = citizen_profile_url(&handle);

    RsiDossierProfile {
        ok: true,
        handle,
        display_name,
        uee_record: uee,
        enlisted,
        account_age: age_str,
        account_age_days: age_days,
        is_new_account: is_new,
        location,
        fluency,
        main_org,
        affiliated_orgs,
        orgs_summary,
        profile_url,
        resolved_via: if spectrum_hint.is_some() {
            "spectrum+dossier".to_string()
        } else {
            "rsi_dossier".to_string()
        },
        orgs_incomplete: html_orgs.is_none(),
        suggestions: Vec::new(),
        error: None,
    }
}

fn parse_main_org_from_citizen_html(html_main: &str) -> Option<RsiOrgSummary> {
    if let Some(caps) = RE_MAIN_ORG_BLOCK.captures(html_main) {
        let cls = caps[1].to_ascii_lowercase();
        let block = &caps[2];
        if cls.contains("visibility-r") || block.to_ascii_lowercase().contains("restriction-r") {
            return Some(RsiOrgSummary {
                sid: "REDACTED".to_string(),
                name: "[REDACTED]".to_string(),
                rank: "Classified".to_string(),
                members: 0,
                redacted: true,
                url: String::new(),
            });
        }
        if block
            .to_ascii_uppercase()
            .contains("NO MAIN ORG FOUND IN PUBLIC RECORDS")
        {
            return None;
        }
        return parse_org_block(block, false);
    }
    None
}

fn parse_organizations_page_html(html_orgs: &str) -> (Option<RsiOrgSummary>, Vec<RsiOrgSummary>) {
    let mut main_org: Option<RsiOrgSummary> = None;
    let mut affiliated: Vec<RsiOrgSummary> = Vec::new();
    let matches: Vec<_> = RE_ORG_BOX_SPLIT.captures_iter(html_orgs).collect();

    for (idx, cap) in matches.iter().enumerate() {
        let full_m = cap.get(0).unwrap();
        let start = full_m.end();
        let end = matches
            .get(idx + 1)
            .and_then(|next| next.get(0))
            .map(|m| m.start())
            .unwrap_or(html_orgs.len());
        let block = &html_orgs[start..end];
        let cls = cap[1].to_ascii_lowercase();
        let is_affil = cls.contains("affiliation")
            || block
                .trim_start()
                .to_ascii_lowercase()
                .contains(">affiliation");
        let is_redacted = cls.contains("visibility-r")
            || cls.contains("redacted")
            || block.to_ascii_lowercase().contains("restriction-r");

        if let Some(org) = parse_org_block(block, is_redacted) {
            if is_affil {
                affiliated.push(org);
            } else if main_org.is_none() {
                main_org = Some(org);
            } else {
                affiliated.push(org);
            }
        }
    }

    (main_org, affiliated)
}

fn parse_org_block(block: &str, is_redacted: bool) -> Option<RsiOrgSummary> {
    if is_redacted {
        return Some(RsiOrgSummary {
            sid: "REDACTED".to_string(),
            name: "[REDACTED]".to_string(),
            rank: "Classified".to_string(),
            members: 0,
            redacted: true,
            url: String::new(),
        });
    }

    let mut href_sid = String::new();
    let mut org_name = String::new();
    for cap in RE_ORG_LINK_TEXT.captures_iter(block) {
        let s = cap[1].trim().to_string();
        if href_sid.is_empty() && !s.is_empty() {
            href_sid = s;
        }
        let txt = clean_html_text(&cap[2]);
        if org_name.is_empty() && !txt.is_empty() {
            org_name = txt;
        }
    }

    let field_sid = extract_dossier_field(block, r"Spectrum\s*Identification\s*\(SID\)")
        .unwrap_or_default();
    let sid = if !field_sid.is_empty() {
        field_sid
    } else {
        href_sid
    };

    if sid.is_empty() && org_name.is_empty() {
        return None;
    }

    let rank = extract_dossier_field(block, r"Organization\s*rank").unwrap_or_default();
    let members = RE_ORG_MEMBERS_SPAN
        .captures(block)
        .or_else(|| RE_ORG_MEMBERS_TEXT.captures(block))
        .and_then(|c| c[1].replace(',', "").parse::<i32>().ok())
        .unwrap_or(0);

    let final_name = if org_name.is_empty() {
        sid.clone()
    } else {
        org_name
    };
    let url = org_profile_url(&sid);

    Some(RsiOrgSummary {
        sid,
        name: final_name,
        rank,
        members,
        redacted: false,
        url,
    })
}

fn build_spectrum_only_profile(
    spec: &SpectrumMemberHint,
    orgs_incomplete: bool,
) -> RsiDossierProfile {
    let main_org = if !spec.org_sid.is_empty() {
        Some(RsiOrgSummary {
            sid: spec.org_sid.clone(),
            name: if spec.org_name.is_empty() {
                spec.org_sid.clone()
            } else {
                spec.org_name.clone()
            },
            rank: String::new(),
            members: 0,
            redacted: false,
            url: org_profile_url(&spec.org_sid),
        })
    } else {
        None
    };
    let orgs_summary = if main_org.is_some() {
        format_orgs_summary(main_org.as_ref(), &[])
    } else {
        "Spectrum Contact".to_string()
    };
    RsiDossierProfile {
        ok: true,
        handle: spec.handle.clone(),
        display_name: if spec.display_name.is_empty() {
            spec.handle.clone()
        } else {
            spec.display_name.clone()
        },
        uee_record: if spec.spectrum_id.is_empty() {
            String::new()
        } else {
            format!("Spectrum #{}", spec.spectrum_id)
        },
        enlisted: if spec.backer_badge.is_empty() {
            "Spectrum Verified".to_string()
        } else {
            spec.backer_badge.clone()
        },
        account_age: "Spectrum".to_string(),
        main_org,
        orgs_summary,
        profile_url: citizen_profile_url(&spec.handle),
        resolved_via: "spectrum_autocomplete".to_string(),
        orgs_incomplete,
        ..Default::default()
    }
}

fn parse_spectrum_member_hint(m: &Value) -> Option<SpectrumMemberHint> {
    let handle = m
        .get("nickname")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let display_name = m
        .get("displayname")
        .and_then(Value::as_str)
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| handle.clone());
    let spectrum_id = m
        .get("id")
        .and_then(|v| {
            v.as_str()
                .map(String::from)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_default();

    let mut org_sid = String::new();
    let mut org_name = String::new();
    let mut backer_badge = String::new();

    if let Some(badges) = m
        .get("meta")
        .and_then(|mt| mt.get("badges"))
        .and_then(Value::as_array)
    {
        for b in badges {
            let b_name = b
                .get("name")
                .and_then(Value::as_str)
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let b_url = b.get("url").and_then(Value::as_str).unwrap_or_default();
            let b_raw = b.to_string();
            let caps_opt = RE_ORG_BADGE
                .captures(b_url)
                .or_else(|| RE_ORG_BADGE.captures(&b_raw));
            if let Some(caps) = caps_opt {
                if org_sid.is_empty() {
                    org_sid = caps[1].to_ascii_uppercase();
                    org_name = if b_name.is_empty() {
                        org_sid.clone()
                    } else {
                        b_name
                    };
                }
            } else if backer_badge.is_empty() && !b_name.is_empty() {
                backer_badge = b_name;
            }
        }
    }

    Some(SpectrumMemberHint {
        handle,
        display_name,
        spectrum_id,
        org_sid,
        org_name,
        backer_badge,
    })
}

fn select_exact_spectrum_match(
    query: &str,
    cands: &[SpectrumMemberHint],
) -> Option<SpectrumMemberHint> {
    if let Some(exact_handle) = cands
        .iter()
        .find(|m| m.handle.eq_ignore_ascii_case(query))
    {
        return Some(exact_handle.clone());
    }
    cands
        .iter()
        .find(|m| m.display_name.eq_ignore_ascii_case(query))
        .cloned()
}

fn build_suggestions(cands: &[SpectrumMemberHint]) -> Vec<RsiSuggestion> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for m in cands {
        if !seen.insert(m.handle.to_ascii_lowercase()) {
            continue;
        }
        out.push(RsiSuggestion {
            handle: m.handle.clone(),
            display_name: m.display_name.clone(),
            org_sid: m.org_sid.clone(),
            org_name: m.org_name.clone(),
        });
        if out.len() >= 5 {
            break;
        }
    }
    out
}

fn extract_dossier_field(html: &str, label_pattern: &str) -> Option<String> {
    let pat = format!(
        r#"(?is)<span[^>]*class="[^"]*\blabel\b[^"]*"[^>]*>\s*{}\s*</span>[\s\S]{{0,280}}?<strong[^>]*class="[^"]*\bvalue\b[^"]*"[^>]*>([\s\S]*?)</strong>"#,
        label_pattern
    );
    let re = Regex::new(&pat).ok()?;
    let caps = re.captures(html)?;
    let text = clean_html_text(&caps[1]);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn clean_html_text(raw: &str) -> String {
    let stripped = RE_HTML_TAGS.replace_all(raw, " ");
    let decoded = decode_html_entities(&stripped);
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" , ", ", ")
}

fn decode_html_entities(s: &str) -> String {
    let out = s
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");
    RE_NUMERIC_ENTITY
        .replace_all(&out, |caps: &regex::Captures<'_>| {
            let code = &caps[1];
            let ch_u32 = if let Some(hex) = code.strip_prefix('x').or_else(|| code.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()
            } else {
                code.parse::<u32>().ok()
            };
            ch_u32
                .and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_default()
        })
        .into_owned()
}

fn compute_account_age(enlisted: &str) -> (i32, String, bool) {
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
            return (days, label, true);
        }
    }
    (0, String::new(), false)
}

pub fn parse_rsi_org_json(v: &Value) -> Option<RsiOrgSummary> {
    if v.is_null() {
        return None;
    }
    let redacted = v.get("redacted").and_then(Value::as_bool).unwrap_or(false);
    let sid = v
        .get("sid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if sid.is_empty() && !redacted {
        return None;
    }
    let final_sid = if sid.is_empty() {
        "REDACTED".to_string()
    } else {
        sid
    };
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let rank = v
        .get("rank")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let members = v.get("members").and_then(Value::as_i64).unwrap_or(0) as i32;
    let url = if redacted {
        String::new()
    } else {
        v.get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| org_profile_url(&final_sid))
    };
    Some(RsiOrgSummary {
        sid: final_sid.clone(),
        name: if redacted {
            "[REDACTED]".to_string()
        } else if name.is_empty() {
            final_sid
        } else {
            name
        },
        rank,
        members,
        redacted,
        url,
    })
}
