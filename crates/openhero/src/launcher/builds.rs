//! The builds the launcher can start: this copy of the program, and the ones
//! it downloaded from the project's GitHub releases.
//!
//! Each downloaded build has a folder of its own, named after its release
//! tag, so an update never writes over a build that works:
//!
//! ```text
//! OpenHero/builds/
//!   current.txt          # the tag Play starts; without it, this copy
//!   build-22/
//!     build.txt          # written last, by the launcher: the folder is whole
//!     openhero  data/  ...
//! ```
//!
//! Downloads go through the system's `curl`, so the program needs no HTTP
//! crate of its own.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const RELEASES: &str = "https://api.github.com/repos/OpenHeroDev/OpenHero/releases?per_page=20";
const COMMITS: &str = "https://api.github.com/repos/OpenHeroDev/OpenHero/commits?per_page=100&sha=";
const DOWNLOADS: &str = "https://github.com/OpenHeroDev/OpenHero/releases/download/";
const CURRENT: &str = "current.txt";
const MARKER: &str = "build.txt";
const STAGING: &str = ".staging-";

/// More than any build unpacks to; a zip that claims more is refused.
const MOST_UNPACKED: u64 = 4 << 30;

const PROGRAM: &str = if cfg!(windows) {
    "openhero.exe"
} else {
    "openhero"
};

/// The end of the release file's name for this system, or none when the
/// project publishes no build for it.
fn platform_suffix() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("-linux-x64.zip"),
        ("windows", "x86_64") => Some("-windows-x64.zip"),
        _ => None,
    }
}

/// A release that has a build for this system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Release {
    pub tag: String,
    /// When it was published, as GitHub writes it (`2026-12-27T23:36:16Z`).
    pub published: String,
    /// The commit it was built from.
    pub commit: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

impl Release {
    /// Whether a program built from the commit `hash` (as `git rev-parse
    /// --short` gives it) is this release.
    pub fn is_commit(&self, hash: &str) -> bool {
        is_commit(&self.commit, hash)
    }
}

/// Whether the short `hash` names the full `commit`.
pub(super) fn is_commit(commit: &str, hash: &str) -> bool {
    hash.len() >= 7 && commit.starts_with(hash)
}

/// What is new in one build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Changes {
    pub tag: String,
    /// The day it was published, such as `2026-12-27`.
    pub day: String,
    pub commit: String,
    pub lines: Vec<String>,
}

/// What a check for updates found.
pub(super) struct Found {
    pub release: Release,
    pub changes: Result<Vec<Changes>, String>,
}

/// The lines of a release's notes that a person wrote. The notes GitHub
/// writes by itself only name pull requests and their authors.
fn written_notes(body: &str) -> Vec<String> {
    body.lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with("**Full Changelog**")
                && !l.starts_with("## What's Changed")
                && !l.starts_with("## New Contributors")
                && !(l.starts_with("* ") && l.contains("https://github.com/"))
        })
        .map(|l| l.trim_start_matches(['#', '*', '-', '•', ' ']).to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The changes in each build, newest first: the notes someone wrote for its
/// release, else the titles of the commits since the build before. `commits`
/// is GitHub's list, newest first, starting at the newest build.
fn changelog(releases: &str, commits: &str) -> Result<Vec<Changes>, String> {
    let unread = |e: serde_json::Error| format!("The changelog could not be read: {e}");
    let releases: serde_json::Value = serde_json::from_str(releases).map_err(unread)?;
    let commits: serde_json::Value = serde_json::from_str(commits).map_err(unread)?;
    let commits = commits
        .as_array()
        .ok_or("The changelog could not be read: GitHub sent no list of commits.")?;
    let mut builds: Vec<Changes> = Vec::new();
    for commit in commits {
        let sha = commit["sha"].as_str().unwrap_or("");
        // Two builds can come from one commit. GitHub lists the newer first.
        let release = releases.as_array().into_iter().flatten().find(|r| {
            r["target_commitish"].as_str() == Some(sha) && r["draft"].as_bool() != Some(true)
        });
        if let Some(r) = release {
            let published = r["published_at"].as_str().unwrap_or("");
            builds.push(Changes {
                tag: r["tag_name"].as_str().unwrap_or("").to_string(),
                day: published.split('T').next().unwrap_or("").to_string(),
                commit: sha.to_string(),
                lines: Vec::new(),
            });
        }
        let title = commit["commit"]["message"]
            .as_str()
            .and_then(|m| m.lines().next())
            .unwrap_or("")
            .trim();
        // Merges repeat the commits they bring, and formatting changes nothing.
        let merge = commit["parents"].as_array().is_some_and(|p| p.len() > 1);
        if let Some(build) = builds.last_mut()
            && !merge
            && !title.is_empty()
            && !title.starts_with("Format ")
        {
            build.lines.push(title.to_string());
        }
    }
    for build in &mut builds {
        let body = releases
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["tag_name"].as_str() == Some(&build.tag))
            .and_then(|r| r["body"].as_str())
            .unwrap_or("");
        let written = written_notes(body);
        if !written.is_empty() {
            build.lines = written;
        }
    }
    builds.retain(|b| !b.lines.is_empty());
    Ok(builds)
}

/// Whether `tag` is safe to use as a folder name.
fn plain_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && !tag.starts_with('.')
        && !tag.ends_with('.')
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The newest release in GitHub's list with a finished build for `suffix`.
/// Numbered builds are pre-releases, which GitHub's own "latest" leaves out.
fn newest(json: &str, suffix: &str) -> Result<Release, String> {
    let list: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| format!("GitHub's answer could not be read: {e}"))?;
    let list = list
        .as_array()
        .ok_or("GitHub's answer is not a list of releases.")?;
    list.iter()
        .filter(|r| r["draft"].as_bool() != Some(true))
        .filter_map(|r| {
            let tag = r["tag_name"].as_str().filter(|t| plain_tag(t))?;
            let asset = r["assets"].as_array()?.iter().find(|a| {
                a["name"].as_str().is_some_and(|n| n.ends_with(suffix))
                    && a["state"].as_str() == Some("uploaded")
            })?;
            let url = asset["browser_download_url"]
                .as_str()
                .filter(|u| u.starts_with(DOWNLOADS))?;
            let sha256 = asset["digest"]
                .as_str()?
                .strip_prefix("sha256:")
                .filter(|d| d.len() == 64)?;
            Some(Release {
                tag: tag.to_string(),
                published: r["published_at"].as_str()?.to_string(),
                commit: r["target_commitish"].as_str().unwrap_or("").to_string(),
                url: url.to_string(),
                size: asset["size"].as_u64()?,
                sha256: sha256.to_ascii_lowercase(),
            })
        })
        .max_by(|a, b| a.published.cmp(&b.published))
        .ok_or_else(|| "GitHub lists no build for this system.".to_string())
}

/// Whether `program` was built inside a checkout of the source. Such a copy is
/// its developer's own build, so the launcher never updates it.
pub(super) fn from_source(program: &Path) -> bool {
    program
        .ancestors()
        .skip(1)
        // `.git` is a file in a worktree and a folder in a clone.
        .any(|dir| dir.join("Cargo.toml").is_file() && dir.join(".git").exists())
}

/// The running `curl`, so closing the launcher can end it.
static CURL: Mutex<Option<Child>> = Mutex::new(None);
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Ends a download that is still running. Called as the launcher closes.
pub(super) fn stop() {
    STOPPED.store(true, Ordering::Release);
    if let Ok(mut slot) = CURL.lock()
        && let Some(child) = slot.as_mut()
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn curl() -> Command {
    let mut command = Command::new("curl");
    command
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", "=https", "--connect-timeout", "20"])
        .args(["--user-agent", "openhero-launcher"])
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn curl_missing(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "The launcher needs the curl program to check for updates, and it is not installed.".into()
    } else {
        format!("curl could not be started: {e}")
    }
}

fn curl_failed(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().next().unwrap_or("").trim();
    let line = line.strip_prefix("curl: ").unwrap_or(line);
    format!("GitHub could not be reached: {line}")
}

/// Asks GitHub for the newest build and the changelog. Blocks; call it on a
/// worker thread.
pub(super) fn check() -> Result<Found, String> {
    let suffix = platform_suffix().ok_or("OpenHero publishes no builds for this system.")?;
    let releases = ask(RELEASES)?;
    let release = newest(&releases, suffix)?;
    let changes = ask(&format!("{COMMITS}{}", release.tag))
        .and_then(|commits| changelog(&releases, &commits));
    Ok(Found { release, changes })
}

/// What GitHub's API answers at `url`.
fn ask(url: &str) -> Result<String, String> {
    let out = curl()
        .args(["--max-time", "30"])
        .args(["--header", "Accept: application/vnd.github+json"])
        .arg(url)
        .output()
        .map_err(curl_missing)?;
    if !out.status.success() {
        return Err(curl_failed(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// How far an install has come, for the progress bar.
#[derive(Default)]
pub(super) struct Progress {
    pub bytes: AtomicU64,
    pub unpacking: AtomicBool,
}

/// The folder of downloaded builds.
#[derive(Debug, Clone)]
pub(super) struct Builds {
    dir: PathBuf,
}

impl Builds {
    /// `OPENHERO_BUILDS`, else `builds` beside OpenHero's settings folder.
    pub fn open() -> Option<Self> {
        let dir = match std::env::var_os("OPENHERO_BUILDS") {
            Some(dir) => PathBuf::from(dir),
            None => input::settings_dir()?.parent()?.join("builds"),
        };
        Some(Self { dir })
    }

    /// Whole builds, newest first, as `(published, tag)`.
    fn listed(&self) -> Vec<(String, String)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found: Vec<(String, String)> = entries
            .flatten()
            .filter_map(|e| {
                let tag = e.file_name().to_str()?.to_string();
                if !plain_tag(&tag) || !e.path().join(PROGRAM).is_file() {
                    return None;
                }
                let published = std::fs::read_to_string(e.path().join(MARKER)).ok()?;
                Some((published.trim().to_string(), tag))
            })
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        found
    }

    /// The tags of the downloaded builds, newest first.
    pub fn tags(&self) -> Vec<String> {
        self.listed().into_iter().map(|(_, tag)| tag).collect()
    }

    /// The downloaded build Play starts, or none for this copy.
    pub fn current(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.dir.join(CURRENT)).ok()?;
        let tag = text.trim();
        self.tags().into_iter().find(|t| t == tag)
    }

    /// Makes Play start `tag`, or this copy for none.
    pub fn choose(&self, tag: Option<&str>) -> std::io::Result<()> {
        store::write_atomically(
            &self.dir.join(CURRENT),
            format!("{}\n", tag.unwrap_or("")).as_bytes(),
        )
    }

    /// The program of the downloaded build `tag`.
    pub fn program(&self, tag: &str) -> PathBuf {
        self.dir.join(tag).join(PROGRAM)
    }

    /// Downloads, checks and unpacks `release`, then makes Play start it. The
    /// build that was chosen before is kept, and older downloads are removed.
    /// Blocks; call it on a worker thread.
    pub fn install(&self, release: &Release, progress: &Progress) -> Result<(), String> {
        let before = self.current();
        self.clear_old_staging();
        if !self.tags().contains(&release.tag) {
            let staging = self.dir.join(format!("{STAGING}{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&staging);
            std::fs::create_dir_all(&staging)
                .map_err(|e| format!("{} could not be made: {e}", staging.display()))?;
            let done = self.fetch_into(&staging, release, progress);
            let _ = std::fs::remove_dir_all(&staging);
            done?;
        }
        self.choose(Some(&release.tag))
            .map_err(|e| format!("The new build could not be chosen: {e}"))?;
        self.prune(&release.tag, before.as_deref());
        Ok(())
    }

    /// Removes what a launcher that crashed left half done. A day is long
    /// enough that no running launcher still uses it.
    fn clear_old_staging(&self) {
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 60 * 60));
            if old && entry.file_name().to_string_lossy().starts_with(STAGING) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    fn fetch_into(
        &self,
        staging: &Path,
        release: &Release,
        progress: &Progress,
    ) -> Result<(), String> {
        let zip = staging.join("download.zip");
        download(release, &zip, progress)?;
        progress.unpacking.store(true, Ordering::Release);
        let file = std::fs::File::open(&zip).map_err(|e| format!("The download is gone: {e}"))?;
        let sum = super::sha256::hex_of(file)
            .map_err(|e| format!("The download could not be read: {e}"))?;
        if sum != release.sha256 {
            return Err(
                "The download does not match GitHub's checksum, so it was thrown away.".into(),
            );
        }
        let unpacked = staging.join("build");
        unpack(&zip, &unpacked)?;
        if !unpacked.join(PROGRAM).is_file() {
            return Err(format!("The download has no {PROGRAM} in it."));
        }
        std::fs::write(unpacked.join(MARKER), format!("{}\n", release.published))
            .map_err(|e| format!("The new build could not be written: {e}"))?;
        if STOPPED.load(Ordering::Acquire) {
            return Err("The update was stopped.".into());
        }
        std::fs::rename(&unpacked, self.dir.join(&release.tag))
            .map_err(|e| format!("The new build could not be moved into place: {e}"))
    }

    /// Removes the builds the launcher downloaded, except `keep` and `before`.
    /// Only a folder with the launcher's own marker is touched. With no build
    /// chosen before, the newest other download is kept instead.
    fn prune(&self, keep: &str, before: Option<&str>) {
        let others: Vec<String> = self.tags().into_iter().filter(|t| t != keep).collect();
        let spare = before
            .filter(|b| *b != keep)
            .map(str::to_string)
            .or_else(|| others.first().cloned());
        for tag in others {
            if Some(&tag) != spare.as_ref()
                && let Err(e) = std::fs::remove_dir_all(self.dir.join(&tag))
            {
                eprintln!("launcher: the old build {tag} could not be removed: {e}");
            }
        }
    }
}

fn download(release: &Release, to: &Path, progress: &Progress) -> Result<(), String> {
    if STOPPED.load(Ordering::Acquire) {
        return Err("The update was stopped.".into());
    }
    let child = curl()
        // Give up when almost nothing has come for a minute.
        .args(["--speed-limit", "1024", "--speed-time", "60"])
        .arg("--output")
        .arg(to)
        .arg(&release.url)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(curl_missing)?;
    *CURL.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
    if STOPPED.load(Ordering::Acquire) {
        stop();
    }
    let status = loop {
        let state = {
            let mut slot = CURL.lock().unwrap_or_else(|e| e.into_inner());
            slot.as_mut().map(Child::try_wait)
        };
        match state {
            Some(Ok(None)) => {}
            Some(Ok(Some(status))) => break status,
            Some(Err(e)) => return Err(format!("curl was lost: {e}")),
            None => return Err("The update was stopped.".into()),
        }
        if let Ok(meta) = std::fs::metadata(to) {
            progress.bytes.store(meta.len(), Ordering::Relaxed);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let child = CURL.lock().unwrap_or_else(|e| e.into_inner()).take();
    if STOPPED.load(Ordering::Acquire) {
        return Err("The update was stopped.".into());
    }
    if !status.success() {
        let mut text = Vec::new();
        if let Some(mut err) = child.and_then(|c| c.stderr) {
            let _ = std::io::Read::read_to_end(&mut err, &mut text);
        }
        return Err(curl_failed(&text));
    }
    let got = std::fs::metadata(to).map_or(0, |m| m.len());
    if got != release.size {
        return Err(format!(
            "The download is {got} bytes and should be {}.",
            release.size
        ));
    }
    Ok(())
}

/// Unpacks `zip` into `to`, without the single folder a release wraps its
/// files in.
fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    let entries = tor_vfs::smm_zip::read_central_directory(zip)?;
    let total: u64 = entries.iter().map(|e| e.uncompressed_size).sum();
    if total > MOST_UNPACKED {
        return Err(format!("The download would unpack to {total} bytes."));
    }
    for entry in &entries {
        if STOPPED.load(Ordering::Acquire) {
            return Err("The update was stopped.".into());
        }
        let Some((_, inner)) = entry.member.split_once('/') else {
            return Err(format!(
                "The download has {} outside its folder.",
                entry.member
            ));
        };
        let path = to.join(inner);
        let bytes = tor_vfs::smm_zip::read_entry(entry)
            .map_err(|e| format!("The download could not be unpacked: {e:?}"))?;
        if bytes.len() as u64 != entry.uncompressed_size {
            return Err(format!("{inner} did not unpack whole."));
        }
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, &bytes))
            .map_err(|e| format!("{} could not be written: {e}", path.display()))?;
        #[cfg(unix)]
        if [PROGRAM, "openhero-launcher", "tor"].contains(&inner) {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{} could not be made runnable: {e}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, published: &str, asset: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":true,"published_at":"{published}",
            "target_commitish":"f4d5137a8f9f5955d09ef6a33f70dc27a4178fac",
            "assets":[{{"name":"{asset}","state":"uploaded","size":7,
            "digest":"sha256:{}",
            "browser_download_url":"{DOWNLOADS}{tag}/{asset}"}}]}}"#,
            "ab".repeat(32)
        )
    }

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openhero-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(builds: &Builds, tag: &str, published: &str) {
        let dir = builds.dir.join(tag);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(PROGRAM), "x").unwrap();
        std::fs::write(dir.join(MARKER), published).unwrap();
    }

    #[test]
    fn the_newest_release_with_this_systems_build_wins() {
        let suffix = "-linux-x64.zip";
        let json = format!(
            "[{},{},{}]",
            release("v0.2.1", "2026-12-20T00:00:00Z", "a-linux-x64.zip"),
            release("build-9", "2026-12-27T00:00:00Z", "b-linux-x64.zip"),
            release("build-10", "2026-12-28T00:00:00Z", "c-windows-x64.zip"),
        );
        let found = newest(&json, suffix).unwrap();
        assert_eq!(found.tag, "build-9");
        assert!(found.is_commit("f4d5137"));
        assert!(!found.is_commit("6092a1c") && !found.is_commit("") && !found.is_commit("unknown"));
    }

    #[test]
    fn the_changelog_puts_commits_under_the_build_they_came_in() {
        let releases = r###"[
            {"tag_name":"build-3","published_at":"2026-12-03T01:00:00Z","target_commitish":"ccc","body":"**Full Changelog**: https://github.com/x"},
            {"tag_name":"build-2","published_at":"2026-12-02T01:00:00Z","target_commitish":"aaa","body":"## What's Changed\r\n* A by @b in https://github.com/x\r\n\r\n• New windows"},
            {"tag_name":"build-1","published_at":"2026-12-01T01:00:00Z","target_commitish":"aaa","body":""}]"###;
        let commit = |sha: &str, title: &str, parents: &str| {
            format!(
                r#"{{"sha":"{sha}","parents":[{parents}],"commit":{{"message":"{title}\n\nMore."}}}}"#
            )
        };
        let commits = format!(
            "[{},{},{},{},{}]",
            commit("ccc", "Merge branch 'x'", "{},{}"),
            commit("bbb", "Elevators", "{}"),
            commit("bb2", "Format the code", "{}"),
            commit("aaa", "Old commit", "{}"),
            commit("999", "Older commit", "{}"),
        );
        let builds = changelog(releases, &commits).unwrap();
        assert_eq!(builds.len(), 2);
        assert_eq!(
            (&*builds[0].tag, &*builds[0].day),
            ("build-3", "2026-12-03")
        );
        assert_eq!(builds[0].lines, ["Elevators"]);
        assert_eq!(builds[1].tag, "build-2");
        assert_eq!(builds[1].lines, ["New windows"]);
        assert!(changelog(releases, r#"{"message":"rate limit"}"#).is_err());
    }

    #[test]
    fn unsafe_releases_are_passed_over() {
        let suffix = "-linux-x64.zip";
        let good = release("b", "2026-12-20T00:00:00Z", "a-linux-x64.zip");
        for bad in [
            good.replace("\"b\"", "\"../b\""),
            good.replace(DOWNLOADS, "https://example.com/"),
            good.replace("sha256:", "md5:"),
            good.replace("uploaded", "starter"),
            good.replace("\"draft\":false", "\"draft\":true"),
        ] {
            assert!(newest(&format!("[{bad}]"), suffix).is_err(), "{bad}");
        }
        assert!(newest(&format!("[{good}]"), suffix).is_ok());
        assert!(newest(r#"{"message":"rate limit"}"#, suffix).is_err());
    }

    #[test]
    fn a_source_checkout_is_told_from_a_release_folder() {
        let dir = folder("source");
        let built = dir.join("target/release").join(PROGRAM);
        assert!(!from_source(&built));
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert!(!from_source(&built));
        std::fs::write(dir.join(".git"), "gitdir: elsewhere").unwrap();
        assert!(from_source(&built));
        assert!(from_source(&std::env::current_exe().unwrap()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn choosing_and_pruning_keep_the_build_from_before() {
        let builds = Builds {
            dir: folder("prune"),
        };
        assert_eq!(builds.current(), None);
        put(&builds, "build-1", "2026-12-01");
        put(&builds, "build-2", "2026-12-02");
        put(&builds, "build-10", "2026-12-10");
        std::fs::create_dir_all(builds.dir.join("mine")).unwrap();
        assert_eq!(builds.tags(), ["build-10", "build-2", "build-1"]);
        builds.choose(Some("build-1")).unwrap();
        assert_eq!(builds.current().as_deref(), Some("build-1"));
        builds.prune("build-10", Some("build-1"));
        assert_eq!(builds.tags(), ["build-10", "build-1"]);
        assert!(builds.dir.join("mine").is_dir());
        builds.choose(None).unwrap();
        assert_eq!(builds.current(), None);
        builds.choose(Some("gone")).unwrap();
        assert_eq!(builds.current(), None);
        let _ = std::fs::remove_dir_all(&builds.dir);
    }

    /// Downloads the newest real build into a temporary folder:
    /// `cargo test ... launcher -- --ignored`.
    #[test]
    #[ignore = "downloads about 160 MB from GitHub"]
    fn a_real_build_installs() {
        let builds = Builds {
            dir: folder("real"),
        };
        let found = check().unwrap();
        let changes = found.changes.unwrap();
        assert_eq!(changes[0].tag, found.release.tag);
        for build in &changes {
            println!("{} {} {:#?}", build.tag, build.day, build.lines);
        }
        let release = found.release;
        builds.install(&release, &Progress::default()).unwrap();
        assert_eq!(builds.current().as_deref(), Some(release.tag.as_str()));
        let program = builds.program(&release.tag);
        assert!(program.metadata().unwrap().len() > 50 << 20);
        assert!(program.with_file_name("data").join("tuning").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                program.metadata().unwrap().permissions().mode() & 0o111,
                0o111
            );
        }
        let left = std::fs::read_dir(&builds.dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(STAGING))
            .count();
        assert_eq!(left, 0);
        println!("installed {} from {}", release.tag, release.commit);
        let _ = std::fs::remove_dir_all(&builds.dir);
    }
}
