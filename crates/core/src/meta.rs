//! Workshop titles from the Steam Web API, with a local cache.
//!
//! It sends nothing but the numeric Workshop ids: no API key, no Steam id,
//! no other user data. `--offline` turns it off completely. (The app's
//! update check in update.rs is the only other network request.)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::state::write_atomic;

const URL: &str = "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
const MAX_RESPONSE: u64 = 1024 * 1024;
const MAX_TITLE: usize = 120;
/// Refresh cached titles after a day.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cache {
    /// Unix seconds of the last successful fetch.
    pub fetched_at: u64,
    pub items: BTreeMap<u64, ItemMeta>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemMeta {
    pub title: String,
    pub time_updated: u64,
}

impl Cache {
    pub fn path(cache_dir: &Path) -> PathBuf {
        cache_dir.join("workshop.json")
    }

    /// A missing or unreadable cache is just empty: it is only an optimisation.
    pub fn load(cache_dir: &Path) -> Self {
        crate::error::read_limited(&Self::path(cache_dir), MAX_RESPONSE)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, cache_dir: &Path) -> Result<()> {
        let json = serde_json::to_vec(self).map_err(|e| Error::Other(e.to_string()))?;
        write_atomic(&Self::path(cache_dir), &json)
    }

    /// True when some id is unknown or the cache is older than MAX_AGE.
    pub fn needs_refresh(&self, ids: &[u64]) -> bool {
        let age = now().saturating_sub(self.fetched_at);
        age > MAX_AGE.as_secs() || ids.iter().any(|id| !self.items.contains_key(id))
    }

    pub fn title(&self, id: u64) -> Option<&str> {
        self.items
            .get(&id)
            .map(|m| m.title.as_str())
            .filter(|t| !t.is_empty())
    }

    /// Fetch titles for `ids` and merge them in. Network errors leave the
    /// cache as it was and are returned for the caller to report.
    pub fn refresh(&mut self, ids: &[u64]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let body = fetch(ids)?;
        self.items.extend(parse_response(&body)?);
        self.fetched_at = now();
        Ok(())
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fetch(ids: &[u64]) -> Result<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("mousex-linux")
        .https_only(true)
        .build()
        .into();
    let mut form: Vec<(String, String)> = vec![("itemcount".into(), ids.len().to_string())];
    for (i, id) in ids.iter().enumerate() {
        form.push((format!("publishedfileids[{i}]"), id.to_string()));
    }
    let mut resp = agent
        .post(URL)
        .send_form(form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .map_err(|e| Error::Other(format!("Steam Web API: {e}")))?;
    resp.body_mut()
        .with_config()
        .limit(MAX_RESPONSE)
        .read_to_string()
        .map_err(|e| Error::Other(format!("Steam Web API: {e}")))
}

#[derive(Deserialize)]
struct Response {
    response: Details,
}

#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    publishedfiledetails: Vec<Detail>,
}

#[derive(Deserialize)]
struct Detail {
    publishedfileid: String,
    #[serde(default)]
    result: i32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    time_updated: u64,
}

fn parse_response(body: &str) -> Result<BTreeMap<u64, ItemMeta>> {
    let r: Response = serde_json::from_str(body)
        .map_err(|e| Error::Other(format!("unexpected Steam Web API response: {e}")))?;
    Ok(r.response
        .publishedfiledetails
        .into_iter()
        .filter(|d| d.result == 1)
        .filter_map(|d| {
            Some((
                d.publishedfileid.parse().ok()?,
                ItemMeta {
                    title: clean_title(&d.title),
                    time_updated: d.time_updated,
                },
            ))
        })
        .collect())
}

/// Titles are shown in the terminal and written into index.theme: drop
/// control characters (no terminal escape sequences) and cap the length.
fn clean_title(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"response":{"result":1,"resultcount":3,"publishedfiledetails":[
        {"publishedfileid":"3744248196","result":1,"creator":"x","title":"Hatsune Miku good","time_updated":1764000000,"tags":[{"tag":"AVIF"}]},
        {"publishedfileid":"42","result":9},
        {"publishedfileid":"7","result":1,"title":"\u001b[31mRed\u0007 skin","time_updated":1}
    ]}}"#;

    #[test]
    fn parses_titles_and_skips_failures() {
        let items = parse_response(SAMPLE).expect("parse");
        assert_eq!(items.len(), 2);
        assert_eq!(items[&3744248196].title, "Hatsune Miku good");
        assert_eq!(
            items[&7].title, "[31mRed skin",
            "control characters removed"
        );
        assert!(parse_response("<html>").is_err());
    }

    #[test]
    fn refresh_rules_and_cache_file() {
        let mut c = Cache::default();
        assert!(c.needs_refresh(&[1]));
        c.items = parse_response(SAMPLE).expect("parse");
        c.fetched_at = now();
        assert!(!c.needs_refresh(&[3744248196, 7]));
        assert!(c.needs_refresh(&[3744248196, 99]), "unknown id");
        c.fetched_at = now() - MAX_AGE.as_secs() - 1;
        assert!(c.needs_refresh(&[7]), "stale");

        let dir = tempfile::tempdir().expect("tmp");
        c.save(dir.path()).expect("save");
        assert_eq!(Cache::load(dir.path()).title(7), Some("[31mRed skin"));
        std::fs::write(Cache::path(dir.path()), "garbage").expect("write");
        assert!(
            Cache::load(dir.path()).items.is_empty(),
            "bad cache is ignored"
        );
    }
}
