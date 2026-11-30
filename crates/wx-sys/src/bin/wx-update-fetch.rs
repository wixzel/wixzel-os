//! `wx-update-fetch`: looks for a newer update bundle for this system and
//! downloads it (ADR-0026). Runs as `wixzel-update-fetch.service`, as the
//! `wx-update` user, with no rights beyond its own folder: whatever it
//! downloads is checked again, as root, by `wx-sys update stage`, which is
//! the check that counts. It checks the signature too, so that it neither
//! downloads nor offers an update that would be refused.
//!
//! Source: `/usr/share/wixzel/update/source`, `github OWNER/REPO`. Releases
//! are tagged `TARGET-CHANNEL-BUILD` and carry the bundle's files as
//! assets. The releases are public, so no token is needed; a private fork
//! can give a read-only one through systemd (`ImportCredential=`, from
//! `/etc/credstore/wixzel-update-token`). It's never logged or saved.
//!
//! Writes `latest.json` (what it found) and, for a newer build, the bundle
//! in `bundle/`, in `$STATE_DIRECTORY` (or the folder given).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wx_sys::Result;
use wx_sys::update::{self, Entry};

const UA: &str = "wixzel-os-update";
const MAX_LIST: u64 = 4 << 20;

fn main() -> ExitCode {
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("STATE_DIRECTORY").map(PathBuf::from));
    let Some(out) = out else {
        eprintln!("usage: wx-update-fetch DIR (or run it as wixzel-update-fetch.service)");
        return ExitCode::FAILURE;
    };
    let result = run(Path::new("/"), &out);
    let report = match &result {
        Ok(v) => v.clone(),
        Err(e) => json!({ "state": "error", "error": e }),
    };
    let _ = std::fs::write(out.join("latest.json"), report.to_string());
    println!("{report}");
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn token() -> Option<String> {
    let dir = std::env::var_os("CREDENTIALS_DIRECTORY")?;
    let t = std::fs::read_to_string(Path::new(&dir).join("wixzel-update-token")).ok()?;
    let t = t.trim().to_owned();
    // A token is one printable word; anything else isn't sent.
    (!t.is_empty() && t.len() < 512 && t.chars().all(|c| c.is_ascii_graphic())).then_some(t)
}

fn repo(root: &Path) -> Result<String> {
    let text = std::fs::read_to_string(root.join(update::INFO).join("source"))
        .map_err(|_| "this system has no update source".to_owned())?;
    let mut words = text.split_whitespace();
    match (words.next(), words.next()) {
        (Some("github"), Some(r))
            if r.split('/').count() == 2
                && r.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.')) =>
        {
            Ok(r.to_owned())
        }
        _ => Err("the update source isn't `github OWNER/REPO`".into()),
    }
}

struct Http {
    agent: ureq::Agent,
    token: Option<String>,
}

impl Http {
    /// GETs `url`. Redirects aren't followed with the token: GitHub sends
    /// asset downloads to a storage host, which gets no credentials.
    fn get(&self, url: &str, accept: &str) -> Result<Box<dyn Read + Send + Sync>> {
        let resp = self.call(url, accept, None)?;
        if (300..400).contains(&resp.status()) {
            let to = resp
                .header("location")
                .filter(|l| l.starts_with("https://"))
                .ok_or("a redirect without an https location")?
                .to_owned();
            let r = self
                .agent
                .get(&to)
                .set("User-Agent", UA)
                .call()
                .map_err(|e| format!("download: {e}"))?;
            return Ok(r.into_reader());
        }
        Ok(resp.into_reader())
    }

    /// One request, with the token if there is one and `If-None-Match` for
    /// an `etag`. A redirect or 304 comes back as it is; other refusals are
    /// errors, the hourly limit said plainly ([`limited`]).
    fn call(&self, url: &str, accept: &str, etag: Option<&str>) -> Result<ureq::Response> {
        let mut req = self
            .agent
            .get(url)
            .set("User-Agent", UA)
            .set("Accept", accept);
        if let Some(t) = &self.token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        if let Some(e) = etag {
            req = req.set("If-None-Match", e);
        }
        match req.call() {
            Ok(r) => Ok(r),
            Err(ureq::Error::Status(code, r)) if (300..400).contains(&code) => Ok(r),
            Err(ureq::Error::Status(code, r)) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                Err(limited(code, &r, now).unwrap_or_else(|| format!("{url}: HTTP {code}")))
            }
            Err(e) => Err(format!("{url}: {e}")),
        }
    }

    fn small(&self, url: &str, accept: &str) -> Result<Vec<u8>> {
        read_small(url, self.get(url, accept)?)
    }

    /// The release list, kept with its ETag in `dir`, so a check that finds
    /// nothing new is a 304 and doesn't use up GitHub's hourly allowance
    /// (60 an hour for each internet connection, without an account).
    fn releases(&self, url: &str, dir: &Path) -> Result<Vec<u8>> {
        let accept = "application/vnd.github+json";
        let (tag, body) = (dir.join("releases.etag"), dir.join("releases.json"));
        let etag = std::fs::read_to_string(&tag)
            .ok()
            .filter(|_| body.exists())
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty() && t.len() < 256 && t.chars().all(|c| c.is_ascii_graphic()));
        let resp = self.call(url, accept, etag.as_deref())?;
        if resp.status() == 304 && etag.is_some() {
            return std::fs::read(&body).map_err(|e| e.to_string());
        }
        if resp.status() != 200 {
            return Err(format!("{url}: HTTP {}", resp.status()));
        }
        let new_tag = resp.header("etag").map(str::to_owned);
        let bytes = read_small(url, resp.into_reader())?;
        // Kept only once the list is whole, and never one without the other.
        let _ = std::fs::remove_file(&tag);
        if let Some(t) = new_tag
            && std::fs::write(&body, &bytes).is_ok()
        {
            let _ = std::fs::write(&tag, t);
        }
        Ok(bytes)
    }
}

fn read_small(url: &str, from: Box<dyn Read + Send + Sync>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    from.take(MAX_LIST + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_LIST {
        return Err(format!("{url}: too big"));
    }
    Ok(bytes)
}

/// Why GitHub refused, when it's the hourly limit for requests without an
/// account (403 or 429 with no requests left): said plainly, with when it
/// lifts, instead of a bare status.
fn limited(code: u16, r: &ureq::Response, now: u64) -> Option<String> {
    limit_message(
        code,
        r.header("x-ratelimit-remaining"),
        r.header("x-ratelimit-reset"),
        now,
    )
}

fn limit_message(
    code: u16,
    remaining: Option<&str>,
    reset: Option<&str>,
    now: u64,
) -> Option<String> {
    if !matches!(code, 403 | 429) || remaining != Some("0") {
        return None;
    }
    let mins = reset
        .and_then(|r| r.parse::<u64>().ok())
        .map(|r| r.saturating_sub(now).div_ceil(60).max(1));
    Some(match mins {
        Some(1) => "GitHub's limit on update checks from this internet connection was reached. Try again in a minute.".to_owned(),
        Some(m) => format!("GitHub's limit on update checks from this internet connection was reached. Try again in {m} minutes."),
        None => "GitHub's limit on update checks from this internet connection was reached. Try again in an hour.".to_owned(),
    })
}

/// The newest release for this target and channel: (build, its assets).
fn newest(releases: &Value, prefix: &str) -> Option<(u64, Vec<Value>)> {
    releases
        .as_array()?
        .iter()
        .filter_map(|r| {
            let build: u64 = r["tag_name"].as_str()?.strip_prefix(prefix)?.parse().ok()?;
            Some((build, r["assets"].as_array()?.clone()))
        })
        .max_by_key(|(b, _)| *b)
}

/// Where to download a release's file. Without a token, the release's own
/// download link on github.com: those aren't counted against the API's
/// hourly limit, which a check and its downloads used to run out of
/// (Pi build 135). With one (a private fork), the API's asset link, which
/// takes the token.
fn asset_url<'a>(assets: &'a [Value], name: &str, api: bool) -> Result<&'a str> {
    let (key, host) = if api {
        ("url", "https://api.github.com/")
    } else {
        ("browser_download_url", "https://github.com/")
    };
    assets
        .iter()
        .find(|a| a["name"] == name)
        .and_then(|a| a[key].as_str())
        .filter(|u| u.starts_with(host))
        .ok_or_else(|| format!("the release has no {name}"))
}

fn download(
    http: &Http,
    url: &str,
    dir: &Path,
    e: &Entry,
    progress: &mut update::Progress,
) -> Result<()> {
    let mut from = http.get(url, "application/octet-stream")?.take(e.size + 1);
    let path = dir.join(&e.name);
    let mut to = std::fs::File::create(&path).map_err(|err| err.to_string())?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = from
            .read(&mut buf)
            .map_err(|err| format!("{}: {err}", e.name))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        to.write_all(&buf[..n]).map_err(|err| err.to_string())?;
        size += n as u64;
        progress.add(n as u64);
    }
    if size != e.size || update::hex(&hash.finalize()) != e.sha256 {
        return Err(format!("{} didn't match the signed manifest", e.name));
    }
    Ok(())
}

fn run(root: &Path, out: &Path) -> Result<Value> {
    let dev = update::read_device(root)?;
    let mut progress = update::Progress::new(out);
    progress.step("Looking for a newer build…");
    let repo = repo(root)?;
    let http = Http {
        agent: ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(120))
            .build(),
        token: token(),
    };
    let list = http.releases(
        &format!("https://api.github.com/repos/{repo}/releases?per_page=30"),
        out,
    )?;
    let releases: Value = serde_json::from_slice(&list).map_err(|e| e.to_string())?;
    let prefix = format!("{}-{}-", dev.target, dev.channel);
    let Some((build, assets)) = newest(&releases, &prefix) else {
        return Ok(json!({ "state": "up-to-date", "build": dev.build }));
    };
    if build <= dev.build {
        return Ok(json!({ "state": "up-to-date", "build": dev.build }));
    }
    let octet = "application/octet-stream";
    let api = http.token.is_some();
    let manifest = http.small(asset_url(&assets, "manifest.json", api)?, octet)?;
    let sig = http.small(asset_url(&assets, "manifest.json.sig", api)?, octet)?;
    let m = update::check(&manifest, &sig, &dev)?;
    if m.build != build {
        return Err(format!("release {build} carries build {}", m.build));
    }
    // Already downloaded?
    let bundle = out.join("bundle");
    if std::fs::read(bundle.join("manifest.json")).ok().as_deref() == Some(&manifest[..]) {
        return Ok(ready(&m, &bundle));
    }
    let new = out.join("bundle.new");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    let total = m.files.iter().map(|f| f.size).sum();
    progress.bytes(&format!("Downloading build {build}"), total);
    for e in &m.files {
        download(
            &http,
            asset_url(&assets, &e.name, api)?,
            &new,
            e,
            &mut progress,
        )?;
    }
    std::fs::write(new.join("manifest.json"), &manifest).map_err(|e| e.to_string())?;
    std::fs::write(new.join("manifest.json.sig"), &sig).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&bundle);
    std::fs::rename(&new, &bundle).map_err(|e| e.to_string())?;
    Ok(ready(&m, &bundle))
}

fn ready(m: &update::Manifest, dir: &Path) -> Value {
    json!({
        "state": "ready",
        "build": m.build,
        "version": m.version,
        "built": m.built,
        "notes": m.notes,
        "dir": dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_release_for_this_system() {
        let r = json!([
            { "tag_name": "arm64-rpi5-dev-40", "assets": [] },
            { "tag_name": "arm64-rpi5-dev-42", "assets": [{ "name": "manifest.json" }] },
            { "tag_name": "arm64-rpi5-beta-99", "assets": [] },
            { "tag_name": "x86-64-dev-100", "assets": [] },
            { "tag_name": "arm64-rpi5-dev-x", "assets": [] },
        ]);
        let (build, assets) = newest(&r, "arm64-rpi5-dev-").unwrap();
        assert_eq!((build, assets.len()), (42, 1));
        assert!(newest(&r, "arm64-rpi5-stable-").is_none());
        let a = [json!({ "name": "x.rpm", "url": "https://evil.example/x.rpm" })];
        assert!(asset_url(&a, "x.rpm", true).is_err(), "only GitHub's API");
        let a = [json!({ "name": "x.rpm",
                         "url": "https://api.github.com/repos/o/r/releases/assets/1",
                         "browser_download_url": "https://github.com/o/r/releases/download/t/x.rpm" })];
        assert_eq!(
            asset_url(&a, "x.rpm", false).unwrap(),
            "https://github.com/o/r/releases/download/t/x.rpm",
            "without a token, the download link the API's limit doesn't count"
        );
        assert!(
            asset_url(&a, "x.rpm", true)
                .unwrap()
                .starts_with("https://api.github.com/")
        );
        let a = [json!({ "name": "x.rpm", "browser_download_url": "https://evil.example/x.rpm" })];
        assert!(asset_url(&a, "x.rpm", false).is_err(), "only github.com");
    }

    #[test]
    fn the_hourly_limit_is_said_plainly() {
        let m = limit_message(403, Some("0"), Some("1000"), 1000 - 600).unwrap();
        assert!(m.contains("Try again in 10 minutes"), "{m}");
        assert!(
            limit_message(429, Some("0"), Some("1030"), 1000)
                .unwrap()
                .contains("in a minute")
        );
        assert!(
            limit_message(403, Some("0"), None, 0)
                .unwrap()
                .contains("in an hour")
        );
        assert_eq!(
            limit_message(403, Some("12"), Some("1"), 0),
            None,
            "a 403 that isn't the limit"
        );
        assert_eq!(limit_message(404, Some("0"), Some("1"), 0), None);
    }
}
