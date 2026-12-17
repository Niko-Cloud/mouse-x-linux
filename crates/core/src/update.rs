//! New releases: ask GitHub for the latest one, and replace a running
//! AppImage with it.
//!
//! The check sends one anonymous GET to the GitHub API, at most once a day
//! unless asked; `--offline` / MOUSEX_OFFLINE=1 turns it off. Only an
//! AppImage updates itself: a system package belongs to the package
//! manager, so for every other install the app opens the release page.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::state::write_atomic;

/// Check again after a day.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 3600);
const MAX_JSON: u64 = 1024 * 1024;
const MAX_SUMS: u64 = 64 * 1024;
const MAX_APPIMAGE: u64 = 512 * 1024 * 1024;

/// (major, minor, patch)
pub type Version = (u64, u64, u64);

/// "1.2.3" or "v1.2.3"; anything else (pre-releases included) is None.
pub fn parse_version(s: &str) -> Option<Version> {
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
    let mut next = || -> Option<u64> {
        let p = parts.next()?;
        (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    };
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// The version of this build.
pub fn current() -> Version {
    parse_version(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0, 0))
}

/// `owner/name` of the GitHub repository in Cargo.toml.
fn repo() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/')
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    /// The release page, for installs that cannot update themselves.
    pub page: String,
    /// The x86_64 AppImage and SHA256SUMS download links, when published.
    pub appimage: Option<String>,
    pub sums: Option<String>,
}

impl Release {
    pub fn tag(&self) -> String {
        let (a, b, c) = self.version;
        format!("{a}.{b}.{c}")
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    checked_at: u64,
    latest: Option<Release>,
}

fn cache_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("update.json")
}

/// The latest release if it is newer than `installed` (normally
/// current()). Uses the answer from the last day unless `force`; a failed
/// check is returned as an error and not cached, so the next launch tries
/// again.
pub fn check(cache_dir: &Path, installed: Version, force: bool) -> Result<Option<Release>> {
    let cached: Cache = crate::error::read_limited(&cache_path(cache_dir), MAX_JSON)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let fresh = now().saturating_sub(cached.checked_at) < MAX_AGE.as_secs();
    let latest = if fresh && !force {
        cached.latest
    } else {
        let latest = fetch_latest()?;
        let cache = Cache {
            checked_at: now(),
            latest: latest.clone(),
        };
        if let Ok(json) = serde_json::to_vec(&cache) {
            // Only an optimisation: a cache that cannot be written is fine.
            let _ = std::fs::create_dir_all(cache_dir);
            let _ = write_atomic(&cache_path(cache_dir), &json);
        }
        latest
    };
    Ok(latest.filter(|r| r.version > installed))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .user_agent("mousex-linux")
        .https_only(true)
        .build()
        .into()
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// None when the repository has no release (GitHub answers 404).
fn fetch_latest() -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo());
    let net = |e: ureq::Error| Error::Other(format!("GitHub: {e}"));
    let mut resp = match agent(10)
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(net(e)),
    };
    let body = resp
        .body_mut()
        .with_config()
        .limit(MAX_JSON)
        .read_to_string()
        .map_err(net)?;
    parse_release(&body)
}

fn parse_release(body: &str) -> Result<Option<Release>> {
    let gh: GhRelease = serde_json::from_str(body)
        .map_err(|e| Error::Other(format!("unexpected GitHub response: {e}")))?;
    let Some(version) = parse_version(&gh.tag_name) else {
        return Ok(None);
    };
    // Links are trusted only if they point into this repository's releases.
    let base = format!("https://github.com/{}/releases/", repo());
    let ours = |u: &str| u.starts_with(&base) && !u.contains("..");
    let asset = |pred: &dyn Fn(&str) -> bool| {
        gh.assets
            .iter()
            .find(|a| pred(&a.name) && ours(&a.browser_download_url))
            .map(|a| a.browser_download_url.clone())
    };
    Ok(Some(Release {
        version,
        page: if ours(&gh.html_url) {
            gh.html_url.clone()
        } else {
            format!("{base}latest")
        },
        appimage: asset(&|n| n.ends_with("-x86_64.AppImage")),
        sums: asset(&|n| n == "SHA256SUMS"),
    }))
}

/// The AppImage this process runs from, when it can replace itself: set
/// by the AppImage runtime, an existing file, on x86_64 (the only build).
pub fn running_appimage() -> Option<PathBuf> {
    if std::env::consts::ARCH != "x86_64" {
        return None;
    }
    let path = PathBuf::from(std::env::var_os("APPIMAGE")?);
    (path.is_absolute() && path.is_file()).then_some(path)
}

/// Blocking: download the release's AppImage next to `target`, check it
/// against SHA256SUMS, make it executable and move it over `target`.
/// Nothing is replaced unless every step worked.
pub fn update_appimage(release: &Release, target: &Path) -> Result<()> {
    let (Some(url), Some(sums_url)) = (&release.appimage, &release.sums) else {
        return Err(Error::Other(
            "this release has no AppImage to update to".into(),
        ));
    };
    let name = url.rsplit('/').next().unwrap_or_default();
    let net = |e: ureq::Error| Error::Other(format!("download: {e}"));
    let agent = agent(600);

    let sums = agent
        .get(sums_url)
        .call()
        .map_err(net)?
        .body_mut()
        .with_config()
        .limit(MAX_SUMS)
        .read_to_string()
        .map_err(net)?;
    let want = sums
        .lines()
        .find_map(|l| {
            let (hash, file) = l.split_once(char::is_whitespace)?;
            (file.trim().trim_start_matches('*') == name).then(|| hash.to_ascii_lowercase())
        })
        .ok_or_else(|| Error::Other(format!("SHA256SUMS does not list {name}")))?;

    let dir = target
        .parent()
        .ok_or_else(|| Error::Other("the AppImage has no folder".into()))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".mousex-linux-update-")
        .tempfile_in(dir)
        .map_err(|e| Error::io(dir, e))?;
    let mut body = agent
        .get(url)
        .call()
        .map_err(net)?
        .into_body()
        .into_with_config()
        .limit(MAX_APPIMAGE)
        .reader();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = body
            .read(&mut buf)
            .map_err(|e| Error::Other(format!("download: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        tmp.write_all(&buf[..n])
            .map_err(|e| Error::io(tmp.path(), e))?;
    }
    let got: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if got != want {
        return Err(Error::Other(
            "the download does not match SHA256SUMS; nothing was changed".into(),
        ));
    }
    use std::os::unix::fs::PermissionsExt;
    let file = tmp.as_file();
    file.sync_all().map_err(|e| Error::io(tmp.path(), e))?;
    file.set_permissions(std::fs::Permissions::from_mode(0o755))
        .map_err(|e| Error::io(tmp.path(), e))?;
    tmp.persist(target)
        .map_err(|e| Error::io(target, e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.2.10"), Some((0, 2, 10)));
        assert_eq!(parse_version("1.0.0"), Some((1, 0, 0)));
        for bad in [
            "v1.0",
            "1.0.0-rc1",
            "1.0.0.0",
            "v",
            "x1.0.0",
            "1..0",
            "+1.0.0",
        ] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!((0, 10, 0) > (0, 9, 9));
    }

    #[test]
    fn release_links_must_be_ours() {
        let base = format!("https://github.com/{}/releases", repo());
        let body = serde_json::json!({
            "tag_name": "v9.0.0",
            "html_url": format!("{base}/tag/v9.0.0"),
            "assets": [
                {"name": "mousex-linux-9.0.0-x86_64.AppImage",
                 "browser_download_url": "https://evil.example/mousex-linux-9.0.0-x86_64.AppImage"},
                {"name": "SHA256SUMS",
                 "browser_download_url": format!("{base}/download/v9.0.0/SHA256SUMS")},
            ]
        })
        .to_string();
        let r = parse_release(&body).expect("parse").expect("release");
        assert_eq!(r.version, (9, 0, 0));
        assert_eq!(r.tag(), "9.0.0");
        assert_eq!(r.page, format!("{base}/tag/v9.0.0"));
        assert_eq!(r.appimage, None, "a link outside the repository is dropped");
        assert!(r.sums.is_some());

        let pre = body.replace("v9.0.0\"", "v9.0.0-rc1\"");
        assert_eq!(parse_release(&pre).expect("parse"), None);
    }

    /// Talks to GitHub and downloads the real AppImage (about 40 MB):
    /// `cargo test -p mousex-core -- --ignored live_update`.
    #[test]
    #[ignore]
    fn live_update() {
        let tmp = tempfile::tempdir().expect("tmp");
        let rel = check(tmp.path(), (0, 0, 0), true)
            .expect("check")
            .expect("a release exists");
        let target = tmp.path().join("app.AppImage");
        std::fs::write(&target, b"old").expect("old");
        update_appimage(&rel, &target).expect("update");
        let meta = std::fs::metadata(&target).expect("meta");
        use std::os::unix::fs::PermissionsExt;
        assert!(meta.len() > 1_000_000 && meta.permissions().mode() & 0o111 != 0);
        assert_eq!(
            std::fs::read_dir(tmp.path()).expect("dir").count(),
            2,
            "no temp file left"
        );

        let mut bad = rel.clone();
        bad.sums = bad.sums.map(|u| u.replace("SHA256SUMS", "PKGBUILD"));
        std::fs::write(&target, b"old").expect("old");
        assert!(update_appimage(&bad, &target).is_err());
        assert_eq!(
            std::fs::read(&target).expect("read"),
            b"old",
            "untouched on failure"
        );
    }

    #[test]
    fn a_fresh_cache_answers_without_the_network() {
        let tmp = tempfile::tempdir().expect("tmp");
        let newer = Release {
            version: (999, 0, 0),
            page: "p".into(),
            appimage: None,
            sums: None,
        };
        let mut cache = Cache {
            checked_at: now(),
            latest: Some(newer.clone()),
        };
        let write = |c: &Cache| {
            std::fs::write(cache_path(tmp.path()), serde_json::to_vec(c).expect("json"))
                .expect("write")
        };
        write(&cache);
        assert_eq!(
            check(tmp.path(), current(), false).expect("check"),
            Some(newer)
        );
        cache.latest = Some(Release {
            version: current(),
            ..cache.latest.take().expect("some")
        });
        write(&cache);
        assert_eq!(
            check(tmp.path(), current(), false).expect("check"),
            None,
            "same version"
        );
    }
}
