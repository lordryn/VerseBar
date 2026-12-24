//! Star Citizen regional server clock calculations (pure `chrono`, zero extra deps).
//!
//! Maps each selectable Star Citizen server region to its hosting hub timezone
//! (verified against local `logbackups` shard IDs + `ipinfo.io` GeoIP on live GCP IPs):
//! - **US**   (`pub_use1b_*`): Washington, DC -> `America/New_York` (EST `UTC-5` / EDT `UTC-4`)
//! - **EU**   (`pub_euw1b_*`): Brussels, BE   -> `Europe/Brussels` (CET `UTC+1` / CEST `UTC+2`)
//! - **ASIA** (`pub_ape1a_*`): Taipei, TW     -> `Asia/Taipei` (`UTC+8`, no DST)
//! - **AUS**  (`pub_apse2a_*`): Sydney, AU    -> `Australia/Sydney` (AEST `UTC+10` / AEDT `UTC+11`)

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc, Weekday};

static USE_24H: AtomicBool = AtomicBool::new(true);

pub fn use_24h() -> bool {
    USE_24H.load(Ordering::Relaxed)
}

pub fn set_use_24h(val: bool) {
    USE_24H.store(val, Ordering::Relaxed);
}

#[derive(Debug, Clone)]
pub struct ScServerClockEntry {
    pub short_code: &'static str,
    pub region_label: &'static str,
    pub tz_abbr: &'static str,
    pub offset_hours: i32,
    pub aws_detail: &'static str,
    pub local_dt: DateTime<FixedOffset>,
}

impl ScServerClockEntry {
    pub fn format_time_short(&self, use_24h: bool) -> String {
        if use_24h {
            self.local_dt.format("%H:%M").to_string()
        } else {
            self.local_dt.format("%-I:%M%P").to_string()
        }
    }

    pub fn format_offset_label(&self) -> String {
        if self.offset_hours >= 0 {
            format!("UTC+{}", self.offset_hours)
        } else {
            format!("UTC{}", self.offset_hours)
        }
    }
}

/// Returns the `n`-th occurrence (1-based) of `target` weekday in `(year, month)`.
fn nth_weekday_of_month(year: i32, month: u32, target: Weekday, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("valid first of month");
    let diff = (target.num_days_from_sunday() + 7 - first.weekday().num_days_from_sunday()) % 7;
    let day = 1 + diff + (n - 1) * 7;
    NaiveDate::from_ymd_opt(year, month, day).expect("valid nth weekday")
}

/// Returns the last occurrence of `target` weekday in `(year, month)`.
fn last_weekday_of_month(year: i32, month: u32, target: Weekday) -> NaiveDate {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let last_day = NaiveDate::from_ymd_opt(next_y, next_m, 1)
        .expect("valid next month start")
        .pred_opt()
        .expect("valid previous day");
    let diff = (last_day.weekday().num_days_from_sunday() + 7 - target.num_days_from_sunday()) % 7;
    NaiveDate::from_ymd_opt(year, month, last_day.day() - diff).expect("valid last weekday")
}

fn utc_naive(date: NaiveDate, hour: u32) -> NaiveDateTime {
    NaiveDateTime::new(date, NaiveTime::from_hms_opt(hour, 0, 0).expect("valid hour"))
}

/// `America/New_York` offset in hours (`-5` EST / `-4` EDT).
/// DST starts 2nd Sunday of March at 07:00 UTC (02:00 EST),
/// ends 1st Sunday of November at 06:00 UTC (02:00 EDT).
fn us_eastern_offset(utc: NaiveDateTime) -> (i32, &'static str) {
    let year = utc.year();
    let dst_start = utc_naive(nth_weekday_of_month(year, 3, Weekday::Sun, 2), 7);
    let dst_end = utc_naive(nth_weekday_of_month(year, 11, Weekday::Sun, 1), 6);
    if utc >= dst_start && utc < dst_end {
        (-4, "EDT")
    } else {
        (-5, "EST")
    }
}

/// `Europe/Berlin` offset in hours (`+1` CET / `+2` CEST).
/// DST starts last Sunday of March at 01:00 UTC, ends last Sunday of October at 01:00 UTC.
fn eu_central_offset(utc: NaiveDateTime) -> (i32, &'static str) {
    let year = utc.year();
    let dst_start = utc_naive(last_weekday_of_month(year, 3, Weekday::Sun), 1);
    let dst_end = utc_naive(last_weekday_of_month(year, 10, Weekday::Sun), 1);
    if utc >= dst_start && utc < dst_end {
        (2, "CEST")
    } else {
        (1, "CET")
    }
}

/// `Australia/Sydney` offset in hours (`+10` AEST / `+11` AEDT).
/// Southern hemisphere DST:
/// - Ends 1st Sunday of April at 03:00 AEDT (= 16:00 UTC the previous day)
/// - Starts 1st Sunday of October at 02:00 AEST (= 16:00 UTC the previous day)
fn aus_sydney_offset(utc: NaiveDateTime) -> (i32, &'static str) {
    let year = utc.year();
    let apr_first_sun = nth_weekday_of_month(year, 4, Weekday::Sun, 1);
    let oct_first_sun = nth_weekday_of_month(year, 10, Weekday::Sun, 1);
    let dst_end = utc_naive(apr_first_sun.pred_opt().expect("valid day before apr"), 16);
    let dst_start = utc_naive(oct_first_sun.pred_opt().expect("valid day before oct"), 16);
    if utc < dst_end || utc >= dst_start {
        (11, "AEDT")
    } else {
        (10, "AEST")
    }
}

fn build_entry(
    now_utc: DateTime<Utc>,
    short_code: &'static str,
    region_label: &'static str,
    offset_hours: i32,
    tz_abbr: &'static str,
    aws_detail: &'static str,
) -> ScServerClockEntry {
    let offset = FixedOffset::east_opt(offset_hours * 3600).expect("valid fixed offset");
    let local_dt = now_utc.with_timezone(&offset);
    ScServerClockEntry {
        short_code,
        region_label,
        tz_abbr,
        offset_hours,
        aws_detail,
        local_dt,
    }
}

/// Computes current local times for all four selectable Star Citizen server regions.
pub fn compute_all(now_utc: DateTime<Utc>) -> [ScServerClockEntry; 4] {
    let naive = now_utc.naive_utc();
    let (us_off, us_abbr) = us_eastern_offset(naive);
    let (eu_off, eu_abbr) = eu_central_offset(naive);
    let (au_off, au_abbr) = aus_sydney_offset(naive);

    [
        build_entry(
            now_utc,
            "US",
            "US",
            us_off,
            us_abbr,
            "Washington, DC · use1b (America/New_York)",
        ),
        build_entry(
            now_utc,
            "EU",
            "EU",
            eu_off,
            eu_abbr,
            "Brussels, BE · euw1b (Europe/Brussels)",
        ),
        build_entry(
            now_utc,
            "AS",
            "ASIA",
            8,
            "CST",
            "Taipei, TW · ape1a (Asia/Taipei, no DST)",
        ),
        build_entry(
            now_utc,
            "AU",
            "AUS",
            au_off,
            au_abbr,
            "Sydney, AU · apse2a (Australia/Sydney)",
        ),
    ]
}

/// Resolves a Star Citizen shard ID or name (e.g. `pub_use1b_13459838_190`, `pub_euw1b_...`,
/// `pub_ape1a_...`, `pub_apse2a_...`, `ptu_euc1a_...`) to its regional server clock.
pub fn resolve_for_shard(shard: &str, now_utc: DateTime<Utc>) -> Option<ScServerClockEntry> {
    let s = shard.trim().to_ascii_lowercase();
    if s.is_empty() || s == "local_shard" {
        return None;
    }
    let all = compute_all(now_utc);
    let tokens: Vec<&str> = s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    if s.contains("apse2")
        || s.contains("aps2")
        || s.contains("sydney")
        || tokens.iter().any(|t| *t == "aus" || *t == "au")
    {
        return Some(all[3].clone());
    }
    if s.contains("ape1")
        || s.contains("aps1")
        || s.contains("taipei")
        || tokens.iter().any(|t| *t == "asia" || *t == "ap")
    {
        return Some(all[2].clone());
    }
    if s.contains("apne") || s.contains("tokyo") {
        return Some(build_entry(
            now_utc,
            "JP",
            "ASIA",
            9,
            "JST",
            "Tokyo · apne (Asia/Tokyo, no DST)",
        ));
    }
    if s.contains("euw1")
        || s.contains("euc1")
        || s.contains("eu-west")
        || s.contains("eu-central")
        || s.contains("brussels")
        || s.contains("frankfurt")
        || tokens.iter().any(|t| *t == "eu")
    {
        return Some(all[1].clone());
    }
    if s.contains("use1")
        || s.contains("use4")
        || s.contains("us-east")
        || s.contains("usw")
        || s.contains("us-west")
        || tokens.iter().any(|t| *t == "us" || *t == "usa")
    {
        return Some(all[0].clone());
    }
    None
}

/// Formats `shard` with its current server time appended (e.g. `pub_use1b_13459838_190 · 07:30 EST`).
pub fn format_shard_with_time(shard: &str, now_utc: DateTime<Utc>, use_24h: bool) -> String {
    if let Some(entry) = resolve_for_shard(shard, now_utc) {
        format!(
            "{} · {} {}",
            shard,
            entry.format_time_short(use_24h),
            entry.tz_abbr
        )
    } else {
        shard.to_string()
    }
}

/// Rich multi-line hover tooltip for the top bar SC server clocks pill.
pub fn format_tooltip(entries: &[ScServerClockEntry; 4], use_24h: bool) -> String {
    let mut out = String::from("Star Citizen Server Region Times\n");
    for e in entries {
        let time_str = if use_24h {
            e.local_dt.format("%a %H:%M:%S")
        } else {
            e.local_dt.format("%a %-I:%M:%S %p")
        };
        out.push_str(&format!(
            "\n{:<4}  {}  {} ({})  ·  {}",
            e.region_label,
            time_str,
            e.tz_abbr,
            e.format_offset_label(),
            e.aws_detail
        ));
    }
    out.push_str("\n\nUTC: ");
    let utc_now = entries[0].local_dt.with_timezone(&Utc);
    let utc_str = if use_24h {
        utc_now.format("%H:%M:%S")
    } else {
        utc_now.format("%-I:%M:%S %p")
    };
    out.push_str(&format!("{}   ·   Click pill to toggle 24h / 12h", utc_str));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        let date = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let time = NaiveTime::from_hms_opt(h, min, 0).unwrap();
        DateTime::from_naive_utc_and_offset(NaiveDateTime::new(date, time), Utc)
    }

    #[test]
    fn winter_northern_summer_southern_offsets() {
        let entries = compute_all(utc(2026, 12, 23, 11, 14));
        assert_eq!(entries[0].offset_hours, -5);
        assert_eq!(entries[0].tz_abbr, "EST");
        assert_eq!(entries[0].format_time_short(true), "06:14");

        assert_eq!(entries[1].offset_hours, 1);
        assert_eq!(entries[1].tz_abbr, "CET");
        assert_eq!(entries[1].format_time_short(true), "12:14");

        assert_eq!(entries[2].offset_hours, 8);
        assert_eq!(entries[2].format_time_short(true), "19:14");

        assert_eq!(entries[3].offset_hours, 11);
        assert_eq!(entries[3].tz_abbr, "AEDT");
        assert_eq!(entries[3].format_time_short(true), "22:14");
    }

    #[test]
    fn summer_northern_winter_southern_offsets() {
        let entries = compute_all(utc(2026, 7, 1, 12, 0));
        assert_eq!(entries[0].offset_hours, -4);
        assert_eq!(entries[0].tz_abbr, "EDT");
        assert_eq!(entries[1].offset_hours, 2);
        assert_eq!(entries[1].tz_abbr, "CEST");
        assert_eq!(entries[2].offset_hours, 8);
        assert_eq!(entries[3].offset_hours, 10);
        assert_eq!(entries[3].tz_abbr, "AEST");
    }

    #[test]
    fn dst_transition_boundaries() {
        // US 2026: 2nd Sunday of March is March 8; DST starts 07:00 UTC.
        assert_eq!(us_eastern_offset(utc(2026, 3, 8, 6, 59).naive_utc()).0, -5);
        assert_eq!(us_eastern_offset(utc(2026, 3, 8, 7, 0).naive_utc()).0, -4);
        // US 2026: 1st Sunday of November is Nov 1; DST ends 06:00 UTC.
        assert_eq!(us_eastern_offset(utc(2026, 11, 1, 5, 59).naive_utc()).0, -4);
        assert_eq!(us_eastern_offset(utc(2026, 11, 1, 6, 0).naive_utc()).0, -5);

        // EU 2026: last Sunday of March is March 29; last Sunday of Oct is Oct 25.
        assert_eq!(eu_central_offset(utc(2026, 3, 29, 0, 59).naive_utc()).0, 1);
        assert_eq!(eu_central_offset(utc(2026, 3, 29, 1, 0).naive_utc()).0, 2);
        assert_eq!(eu_central_offset(utc(2026, 10, 25, 0, 59).naive_utc()).0, 2);
        assert_eq!(eu_central_offset(utc(2026, 10, 25, 1, 0).naive_utc()).0, 1);

        // AUS 2026: 1st Sunday of April is April 5 (ends Apr 4 16:00 UTC).
        assert_eq!(aus_sydney_offset(utc(2026, 4, 4, 15, 59).naive_utc()).0, 11);
        assert_eq!(aus_sydney_offset(utc(2026, 4, 4, 16, 0).naive_utc()).0, 10);
        // AUS 2026: 1st Sunday of October is Oct 4 (starts Oct 3 16:00 UTC).
        assert_eq!(aus_sydney_offset(utc(2026, 10, 3, 15, 59).naive_utc()).0, 10);
        assert_eq!(aus_sydney_offset(utc(2026, 10, 3, 16, 0).naive_utc()).0, 11);
    }

    #[test]
    fn resolves_real_logback_shard_formats() {
        let now = utc(2026, 12, 23, 12, 30);

        let us = resolve_for_shard("pub_use1b_13459838_190", now).unwrap();
        assert_eq!(us.short_code, "US");
        assert_eq!(us.format_time_short(true), "07:30");

        let eu = resolve_for_shard("pub_euw1b_13459838_250", now).unwrap();
        assert_eq!(eu.short_code, "EU");
        assert_eq!(eu.format_time_short(true), "13:30");

        let eu_legacy = resolve_for_shard("pub_euc1a_999_010", now).unwrap();
        assert_eq!(eu_legacy.short_code, "EU");

        let asia = resolve_for_shard("pub_ape1a_sc_alpha_500_13459838_glow_120", now).unwrap();
        assert_eq!(asia.short_code, "AS");
        assert_eq!(asia.format_time_short(true), "20:30");

        let aus = resolve_for_shard("pub_apse2a_13165946_020", now).unwrap();
        assert_eq!(aus.short_code, "AU");
        assert_eq!(aus.format_time_short(true), "23:30");

        assert!(resolve_for_shard("local_shard", now).is_none());
        assert!(resolve_for_shard("", now).is_none());
        assert_eq!(
            format_shard_with_time("pub_use1b_13459838_190", now, true),
            "pub_use1b_13459838_190 · 07:30 EST"
        );
    }
}
