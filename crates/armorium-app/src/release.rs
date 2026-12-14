//! Updates (Settings → Updates): looks for the latest Armorium release on
//! GitHub. On Windows it downloads the release's installer, checks it
//! against the release's `SHA256SUMS.txt` and runs it with
//! `/update <pid>`: Armorium quits, the installer replaces the files
//! (switching the sound engine over too) and starts Armorium again.
//! Elsewhere it only says that there is a new version and opens the
//! release page.
//!
//! Releases are made by `.github/workflows/release.yml` from a `v*` tag.
//! GitHub only shows releases of a private repository to its members, so
//! while the repository is private the check reports "no access".

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

/// The repository the releases come from (`owner/name`).
const REPO: &str = "M0npet/Armorium";

/// The list of releases on GitHub (opened in the browser).
pub fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

/// A release newer than this Armorium.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// `0.2.0` (without the `v` of the tag).
    pub version: String,
    /// The release on GitHub.
    pub page: String,
    /// The Windows installer: file name and download address.
    pub setup: Option<(String, String)>,
    /// `SHA256SUMS.txt` of the release.
    pub sums: Option<String>,
}

/// `1.2.3` (or `v1.2.3`, `1.2`, `1.2.3-beta`) as numbers; pre-release
/// suffixes are ignored.
pub fn version_parts(s: &str) -> Option<[u64; 3]> {
    let core = s.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next()?;
    let mut out = [0; 3];
    let mut n = 0;
    for (i, part) in core.split('.').enumerate() {
        if i >= 3 {
            return None;
        }
        out[i] = part.parse().ok()?;
        n += 1;
    }
    (n > 0).then_some(out)
}

/// Whether `candidate` is a newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (version_parts(candidate), version_parts(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Reads GitHub's "latest release" answer.
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let tag = v["tag_name"]
        .as_str()
        .ok_or("the release has no tag")?
        .to_string();
    let mut r = Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page: v["html_url"].as_str().unwrap_or_default().to_string(),
        setup: None,
        sums: None,
    };
    for a in v["assets"].as_array().into_iter().flatten() {
        let (Some(name), Some(url)) = (a["name"].as_str(), a["browser_download_url"].as_str())
        else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower == "sha256sums.txt" {
            r.sums = Some(url.to_string());
        } else if lower.starts_with("armorium-setup-") && lower.ends_with(".exe") {
            r.setup = Some((name.to_string(), url.to_string()));
        }
    }
    Ok(r)
}

/// The SHA-256 that `sums` (lines `<hash>  <file>`) gives for `name`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn expected_hash(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim().trim_start_matches('*');
        (file.eq_ignore_ascii_case(name) && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// Whether two hex SHA-256 strings are the same hash: `sha256_hex` writes
/// upper case, `SHA256SUMS.txt` lower case.
fn same_hash(a: &str, b: &str) -> bool {
    a.len() == 64 && a.eq_ignore_ascii_case(b)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .user_agent(concat!("Armorium/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn http_error(e: ureq::Error) -> String {
    match e {
        // Also what GitHub says for a private repository.
        ureq::Error::Status(404, _) => "no releases found (or the repository is private)".into(),
        ureq::Error::Status(403 | 429, _) => {
            "GitHub's limit for checks was reached, try later".into()
        }
        ureq::Error::Status(code, _) => format!("GitHub answered {code}"),
        ureq::Error::Transport(t) => t.to_string(),
    }
}

/// Looks for a newer release: `Ok(None)` when this one is the latest.
pub fn check() -> Result<Option<Release>, String> {
    let body = agent()
        .get(&format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(http_error)?
        .into_string()
        .map_err(|e| e.to_string())?;
    let r = parse_release(&body)?;
    Ok(is_newer(&r.version, env!("CARGO_PKG_VERSION")).then_some(r))
}

/// Downloads the release's installer into the temp folder and checks its
/// SHA-256; `progress(done, total)` is called as it comes in.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn download(r: &Release, mut progress: impl FnMut(u64, u64)) -> Result<PathBuf, String> {
    let (name, url) = r
        .setup
        .clone()
        .ok_or("the release has no Windows installer")?;
    let sums_url = r.sums.clone().ok_or("the release has no SHA256SUMS.txt")?;
    let agent = agent();
    let sums = agent
        .get(&sums_url)
        .call()
        .map_err(http_error)?
        .into_string()
        .map_err(|e| e.to_string())?;
    let want = expected_hash(&sums, &name).ok_or("SHA256SUMS.txt doesn't list the installer")?;

    let resp = agent.get(&url).call().map_err(http_error)?;
    let total = resp
        .header("Content-Length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let mut reader = resp.into_reader().take(200 * 1024 * 1024);
    let mut bytes = Vec::with_capacity(total as usize);
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        progress(bytes.len() as u64, total);
    }
    let got = armorium_setup::sha256_hex(&bytes);
    if !same_hash(&got, &want) {
        return Err(format!(
            "the download is damaged (SHA-256 {got}, expected {want})"
        ));
    }
    let dir = std::env::temp_dir().join("Armorium-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Only a plain file name from the release goes into the path.
    let file = std::path::Path::new(&name)
        .file_name()
        .ok_or("bad installer name")?;
    let path = dir.join(file);
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Starts the downloaded installer, which waits for this Armorium to quit.
/// Windows asks for permission first unless Armorium already runs as
/// Administrator.
#[cfg(windows)]
pub fn run_installer(path: &std::path::Path) -> Result<(), String> {
    if crate::elevate::run_as_admin(path, &format!("/update {}", std::process::id())) {
        Ok(())
    } else {
        Err("the installer did not start".into())
    }
}

/// Opens `url` in the browser.
pub fn open_page(url: &str) {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("explorer.exe");
        c.arg(url);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let _ = cmd.spawn();
}

/// Seconds since 1970 (for "checked once a day").
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether an automatic check is due (at most one a day).
pub fn due(last: u64, now: u64) -> bool {
    now.saturating_sub(last) >= 20 * 3600 || last > now
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_compare_without_case() {
        let lower = "c889034ed1567a958ea4065479e197109aceb5dd1d5a3be4cd22e09c7be254db";
        let sums = format!("{lower}  Armorium-Setup-0.0.2-x64.exe\n");
        let want = expected_hash(&sums, "Armorium-Setup-0.0.2-x64.exe").unwrap();
        assert!(same_hash(&lower.to_ascii_uppercase(), &want));
        assert!(!same_hash(&"0".repeat(64), &want));
        assert!(!same_hash("", ""));
    }

    #[test]
    fn versions() {
        assert_eq!(version_parts("v1.2.3"), Some([1, 2, 3]));
        assert_eq!(version_parts("0.2"), Some([0, 2, 0]));
        assert_eq!(version_parts("1.0.0-beta.2"), Some([1, 0, 0]));
        assert_eq!(version_parts("1.2.3.4"), None);
        assert_eq!(version_parts("latest"), None);
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn reads_a_github_release() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/M0npet/Armorium/releases/tag/v0.2.0",
            "assets": [
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://x/SHA256SUMS.txt"},
                {"name": "Armorium-Setup-0.2.0-x64.exe", "browser_download_url": "https://x/setup.exe"},
                {"name": "notes.md", "browser_download_url": "https://x/notes.md"}
            ]
        }"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(
            r.setup,
            Some((
                "Armorium-Setup-0.2.0-x64.exe".into(),
                "https://x/setup.exe".into()
            ))
        );
        assert_eq!(r.sums.as_deref(), Some("https://x/SHA256SUMS.txt"));
        assert!(parse_release("{}").is_err());
        assert!(parse_release("not json").is_err());
        let bare = parse_release(r#"{"tag_name":"v1.0.0"}"#).unwrap();
        assert_eq!((bare.setup, bare.sums), (None, None));
    }

    #[test]
    fn reads_sha256sums() {
        let h = "a".repeat(64);
        let sums = format!(
            "{h}  Armorium-Setup-0.2.0-x64.exe\n{}  other.zip\n",
            "b".repeat(64)
        );
        assert_eq!(
            expected_hash(&sums, "Armorium-Setup-0.2.0-x64.exe"),
            Some(h.clone())
        );
        // `sha256sum -b` marks binary files with '*'; upper case is fine.
        let star = format!("{}  *Armorium-Setup-0.2.0-x64.exe", h.to_uppercase());
        assert_eq!(
            expected_hash(&star, "Armorium-Setup-0.2.0-x64.exe"),
            Some(h)
        );
        assert_eq!(expected_hash(&sums, "missing.exe"), None);
        assert_eq!(
            expected_hash(
                "short  Armorium-Setup-0.2.0-x64.exe",
                "Armorium-Setup-0.2.0-x64.exe"
            ),
            None
        );
    }

    #[test]
    fn checks_once_a_day() {
        assert!(due(0, 1_000_000));
        assert!(!due(1_000_000, 1_000_000 + 3600));
        assert!(due(1_000_000, 1_000_000 + 21 * 3600));
        // A clock that went back doesn't block checks.
        assert!(due(2_000_000, 1_000_000));
    }
}
