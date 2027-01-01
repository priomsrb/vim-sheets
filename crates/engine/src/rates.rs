//! Daily exchange rates from open.er-api.com (free, no key). See the README for attribution.

use crate::units::Rates;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const URL: &str = "https://open.er-api.com/v6/latest/USD";

pub struct Fetched {
    pub rates: Rates,
    /// Unix times of the provider's last and next update.
    pub updated: u64,
    pub next: u64,
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn fetch() -> Result<Fetched, String> {
    let fail = |e: &dyn std::fmt::Display| format!("Could not download exchange rates: {e}");
    let body: serde_json::Value = ureq::get(URL)
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .call()
        .map_err(|e| fail(&e))?
        .body_mut()
        .read_json()
        .map_err(|e| fail(&e))?;
    let rates: Rates = body["rates"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_f64().filter(|n| *n > 0.0)?)))
        .collect();
    if body["result"] != "success" || rates.len() < 10 {
        return Err(fail(&"the service sent an unexpected reply"));
    }
    let time = |k: &str| body[k].as_u64();
    let updated = time("time_last_update_unix").unwrap_or_else(unix_now);
    // Never ask again within the hour, even if the provider says it is due.
    let next = time("time_next_update_unix").unwrap_or(updated + 86400).max(unix_now() + 3600);
    Ok(Fetched { rates, updated, next })
}
