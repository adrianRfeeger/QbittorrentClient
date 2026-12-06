//! Reveal-in-file-manager logic, including SMB fallbacks for remote servers.
//!
//! Resolution order for a torrent's remote save path:
//! 1. The server's configured path mappings → a local path, if it exists.
//! 2. An already-mounted SMB share that contains the remote path (macOS).
//! 3. A fresh SMB connection (`smb://…`) built from the server config or the
//!    qBittorrent URL host, probed with `smbutil` when needed (macOS).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use cpui::Ui;

use crate::models::ServerConfig;

/// Platform-appropriate label for the "show torrent in file manager" action.
pub fn reveal_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Reveal in Finder"
    }
    #[cfg(target_os = "linux")]
    {
        "Reveal in Files"
    }
    #[cfg(target_os = "windows")]
    {
        "Open Folder"
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        "Reveal"
    }
}

/// Example local path used in path-mapping UI hints, matched to the platform.
pub fn example_local_path() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "/Volumes/downloads"
    }
    #[cfg(target_os = "linux")]
    {
        "/mnt/downloads"
    }
    #[cfg(target_os = "windows")]
    {
        "D:\\downloads"
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        "/downloads"
    }
}

/// Resolve the best local path to reveal for a torrent: the torrent's own
/// file/folder inside the (already translated) save directory when it exists
/// locally, otherwise the save directory itself.
pub fn resolve_reveal_target(save_path: &str, name: &str) -> String {
    if name.is_empty() {
        return save_path.to_string();
    }
    let joined = Path::new(save_path).join(name);
    if joined.exists() {
        joined.to_string_lossy().into_owned()
    } else {
        save_path.to_string()
    }
}

/// Open `path` in the platform file manager, selecting it when it is a file.
///
/// Returns `Err` with a user-facing message when the path does not exist
/// locally or the file manager could not be spawned.
pub fn reveal_in_file_manager(path: &str) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("This torrent has no local path yet".to_string());
    }
    let candidate = Path::new(path);
    if !candidate.exists() {
        return Err(format!("Path not found on this machine: {path}"));
    }
    let is_file = candidate.is_file();

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if is_file {
            cmd.arg("-R");
        }
        cmd.arg(path);
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not launch Finder: {e}"))
    }
    #[cfg(target_os = "linux")]
    {
        // xdg-open has no select/reveal mode; open the containing folder.
        let target = if is_file {
            candidate.parent().unwrap_or(candidate)
        } else {
            candidate
        };
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not launch file manager: {e}"))
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("explorer");
        if is_file {
            cmd.arg(format!("/select,{path}"));
        } else {
            cmd.arg(path);
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not launch Explorer: {e}"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (is_file, path);
        Err("Revealing files is not supported on this platform".to_string())
    }
}

/// What the UI should do for a reveal action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevealAction {
    /// Open this local path in the file manager (selecting it if it is a file).
    OpenLocal(String),
    /// Open this `smb://` URL in Finder, which connects/mounts the share.
    OpenSmbUrl(String),
}

/// Plan how to reveal `save_path` (a remote path from the qBittorrent server)
/// for a torrent named `name`.
///
/// Returns `Err` with a user-facing message when nothing local can reveal it.
pub fn plan_reveal(
    save_path: &str,
    name: &str,
    cfg: Option<&ServerConfig>,
) -> Result<RevealAction, String> {
    let translated = cfg
        .map(|s| s.translate_path(save_path))
        .unwrap_or_else(|| save_path.to_string());
    // An explicit SMB mapping owns the remote path even if an unrelated
    // directory with the same name exists on this Mac.
    #[cfg(target_os = "macos")]
    let explicit_smb = cfg.is_some_and(|server| explicit_share(save_path, server).is_some());
    #[cfg(not(target_os = "macos"))]
    let explicit_smb = false;
    let local = resolve_reveal_target(&translated, name);
    if (translated != save_path || !explicit_smb) && Path::new(&local).exists() {
        return Ok(RevealAction::OpenLocal(local));
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(cfg) = cfg
            && let Some(host) = smb_host(cfg)
            && let Some(action) = resolve_remote(
                save_path,
                name,
                cfg,
                &host,
                &list_smb_mounts(),
                list_remote_shares,
            )
        {
            return Ok(action);
        }
    }

    Err(format!(
        "No local path for “{save_path}”. Mount the SMB share, or add an SMB mapping in the server's connection settings."
    ))
}

/// Run a reveal plan for a torrent, toasting the outcome.
pub fn reveal_torrent(save_path: &str, name: &str, cfg: Option<&ServerConfig>, ui: &mut Ui<'_>) {
    let (path, name, cfg) = (save_path.to_owned(), name.to_owned(), cfg.cloned());
    let waker = ui.waker();
    std::thread::spawn(move || {
        let result = plan_reveal(&path, &name, cfg.as_ref()).and_then(|action| match action {
            RevealAction::OpenLocal(path) => reveal_in_file_manager(&path),
            RevealAction::OpenSmbUrl(url) => open_smb_url(&url),
        });
        if let Err(message) = result {
            REVEAL_ERRORS.lock().unwrap().push(message);
            waker.wake();
        }
    });
}

static REVEAL_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn show_reveal_errors(ui: &mut Ui<'_>) {
    for message in REVEAL_ERRORS.lock().unwrap().drain(..) {
        ui.toast(message).warning();
    }
}

/// Open an `smb://` URL in the platform file manager (Finder on macOS).
pub fn open_smb_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url)
            .status()
            .map_err(|e| e.to_string())?
            .success()
            .then_some(())
            .ok_or_else(|| "Finder could not open the SMB location".into())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = url;
        Err("SMB reveal is only supported on macOS".to_string())
    }
}

// ---------------------------------------------------------------------------
// SMB support (macOS)
// ---------------------------------------------------------------------------

/// An active SMB mount parsed from `mount` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbMount {
    /// SMB server host (e.g. `192.168.1.50` or `nas.local`).
    pub host: String,
    /// Share name (e.g. `downloads`).
    pub share: String,
    /// Local mount point (e.g. `/Volumes/downloads`).
    pub mount_point: PathBuf,
}

/// Parse one line of `mount` output into an SMB mount, if it is one.
///
/// Example lines:
/// `//user@192.168.1.50/downloads on /Volumes/downloads (smbfs, nodev, ...)`
/// `//user@host.tailnet.ts.net:1445/archive on /Volumes/archive (smbfs, ...)`
pub fn parse_mount_line(line: &str) -> Option<SmbMount> {
    let (remote, rest) = line.split_once(" on ")?;
    let (mount_point, opts) = rest.split_once(" (")?;
    let fstype = opts.split([',', ')']).next()?.trim();
    if fstype != "smbfs" {
        return None;
    }
    let remote = remote.trim().trim_start_matches("//");
    let remote = remote.rsplit_once('@').map(|(_, h)| h).unwrap_or(remote);
    let mut parts = remote.split('/').filter(|p| !p.is_empty());
    let host = parts.next()?.to_string();
    let share = parts.next()?.to_string();
    if host.is_empty() || share.is_empty() {
        return None;
    }
    Some(SmbMount {
        host,
        share,
        mount_point: PathBuf::from(mount_point.trim()),
    })
}

/// List currently active SMB mounts (macOS). Empty on other platforms.
pub fn list_smb_mounts() -> Vec<SmbMount> {
    #[cfg(target_os = "macos")]
    {
        let Ok(out) = Command::new("mount").output() else {
            return Vec::new();
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(parse_mount_line)
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

fn smb_host(cfg: &ServerConfig) -> Option<String> {
    if !cfg.smb_host.trim().is_empty() {
        let host = cfg.smb_host.trim();
        return Some(if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
            format!("[{ip}]")
        } else {
            host.to_owned()
        });
    }
    let raw = cfg.url.trim();
    let with_scheme = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("http://{raw}")
    };
    reqwest::Url::parse(&with_scheme)
        .ok()?
        .host_str()
        .map(str::to_owned)
}

fn explicit_share<'a>(path: &str, cfg: &'a ServerConfig) -> Option<(usize, &'a str)> {
    let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty()).collect();
    cfg.smb_shares
        .iter()
        .filter_map(|mapping| {
            let prefix = mapping.remote_prefix.trim();
            let share = mapping.share.trim();
            let components: Vec<_> = prefix.split('/').filter(|p| !p.is_empty()).collect();
            (!prefix.is_empty() && !share.is_empty() && parts.starts_with(&components))
                .then_some((components.len(), share))
        })
        .max_by_key(|(length, _)| *length)
}

fn resolve_remote(
    path: &str,
    name: &str,
    cfg: &ServerConfig,
    host: &str,
    mounts: &[SmbMount],
    probe: impl FnOnce(&str) -> Vec<String>,
) -> Option<RevealAction> {
    let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| matches!(*p, "." | "..")) {
        return None;
    }
    let explicit = explicit_share(path, cfg);
    let matching_host = |m: &&SmbMount| m.host.eq_ignore_ascii_case(host);
    let inferred = |shares: &[String]| {
        parts.iter().enumerate().find_map(|(i, part)| {
            shares
                .iter()
                .find(|share| share.eq_ignore_ascii_case(part))
                .map(|share| (i + 1, share.clone()))
        })
    };
    let (offset, share) = explicit.map(|(i, s)| (i, s.to_owned())).or_else(|| {
        let mounted = mounts
            .iter()
            .filter(matching_host)
            .map(|m| m.share.clone())
            .collect::<Vec<_>>();
        inferred(&mounted).or_else(|| inferred(&probe(host)))
    })?;
    let tail = &parts[offset..];
    for m in mounts
        .iter()
        .filter(matching_host)
        .filter(|m| m.share.eq_ignore_ascii_case(&share))
    {
        let local = tail.iter().fold(m.mount_point.clone(), |p, s| p.join(s));
        if local.exists() {
            return Some(RevealAction::OpenLocal(resolve_reveal_target(
                &local.to_string_lossy(),
                name,
            )));
        }
    }
    let mut url = reqwest::Url::parse(&format!("smb://{host}/")).ok()?;
    url.path_segments_mut()
        .ok()?
        .clear()
        .push(&share)
        .extend(tail);
    Some(RevealAction::OpenSmbUrl(url.into()))
}

fn parse_shares(output: &str) -> Vec<String> {
    let mut lines = output.lines();
    let Some(header) = lines.find(|line| line.starts_with("Share")) else {
        return Vec::new();
    };
    let Some(column) = header.find("Type") else {
        return Vec::new();
    };
    lines
        .filter_map(|line| {
            // smbutil pads short share names to the Type column and lets long names overflow.
            let line = line.trim_end();
            let mut fields = line
                .match_indices("Disk")
                .filter(|(i, _)| *i >= column && line[..*i].ends_with(char::is_whitespace));
            let (i, _) = fields.find(|(i, _)| {
                line[*i + 4..].is_empty() || line[*i + 4..].starts_with(char::is_whitespace)
            })?;
            let name = line[..i].trim_end();
            (!name.is_empty()).then(|| name.to_owned())
        })
        .collect()
}

fn list_remote_shares(host: &str) -> Vec<String> {
    probe_shares(host).unwrap_or_default()
}

fn probe_shares(host: &str) -> Option<Vec<String>> {
    run_probe(
        Command::new("/usr/bin/smbutil").args(["view", "-N", &format!("//{host}")]),
        Duration::from_secs(3),
    )
}

fn run_probe(command: &mut Command, timeout: Duration) -> Option<Vec<String>> {
    use std::io::{Read, Seek};
    use std::process::Stdio;
    let mut output = tempfile::tempfile().ok()?;
    let mut child = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(output.try_clone().ok()?)
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(30))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    output.rewind().ok()?;
    let mut text = String::new();
    output.read_to_string(&mut text).ok()?;
    Some(parse_shares(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{PathMapping, SmbShareMapping};

    #[test]
    fn parses_smb_mount_lines() {
        let m = parse_mount_line(
            "//user@192.168.1.50/downloads on /Volumes/downloads (smbfs, nodev, nosuid, mounted by tester)",
        )
        .unwrap();
        assert_eq!(m.host, "192.168.1.50");
        assert_eq!(m.share, "downloads");
        assert_eq!(m.mount_point, PathBuf::from("/Volumes/downloads"));

        // No user, bare host.
        let m = parse_mount_line("//nas.local/media on /Volumes/media (smbfs, ...)").unwrap();
        assert_eq!(m.host, "nas.local");
        assert_eq!(m.share, "media");

        // A non-default port identifies a different SMB endpoint.
        let m = parse_mount_line(
            "//test-user@nas.example.test:1445/archive on /Volumes/archive (smbfs, nodev, nosuid, mounted by tester)",
        )
        .unwrap();
        assert_eq!(m.host, "nas.example.test:1445");
        assert_eq!(m.share, "archive");
        assert_eq!(m.mount_point, PathBuf::from("/Volumes/archive"));

        // Non-SMB filesystems are ignored.
        assert!(parse_mount_line("/dev/disk3s1s1 on / (apfs, sealed, local)").is_none());
        assert!(parse_mount_line("garbage").is_none());
    }

    #[test]
    fn explicit_mapping_cannot_be_shadowed() {
        let tmp = tempfile::tempdir().unwrap();
        let mounts = [
            SmbMount {
                host: "wrong.test".into(),
                share: "Media".into(),
                mount_point: tmp.path().into(),
            },
            SmbMount {
                host: "[::1]".into(),
                share: "downloads".into(),
                mount_point: tmp.path().into(),
            },
        ];
        let cfg = ServerConfig {
            url: "http://[::1]:8080".into(),
            smb_shares: vec![SmbShareMapping {
                remote_prefix: "/srv/downloads".into(),
                share: "Media".into(),
            }],
            ..Default::default()
        };
        let host = smb_host(&cfg).unwrap();
        assert_eq!(
            resolve_remote("/srv/downloads", "", &cfg, &host, &mounts, |_| panic!()),
            Some(RevealAction::OpenSmbUrl("smb://[::1]/Media".into()))
        );
        assert_eq!(
            resolve_remote(
                "/srv/downloads/a #?%",
                "",
                &cfg,
                &host,
                &mounts,
                |_| panic!()
            ),
            Some(RevealAction::OpenSmbUrl(
                "smb://[::1]/Media/a%20%23%3F%25".into()
            ))
        );
    }

    #[test]
    fn discovery_preserves_share_names_and_excludes_other_hosts() {
        let cfg = ServerConfig::default();
        let mounts = [SmbMount {
            host: "wrong.test".into(),
            share: "Movies".into(),
            mount_point: std::env::temp_dir(),
        }];
        let shares = parse_shares(
            "Share           Type    Comments\n-------------   ----\nMy Media        Disk    Archive\nIPC$            IPC     IPC\n2 shares listed",
        );
        assert_eq!(shares, ["My Media"]);
        assert_eq!(
            resolve_remote(
                "/srv/My Media/Movies",
                "",
                &cfg,
                "nas.test",
                &mounts,
                |_| shares
            ),
            Some(RevealAction::OpenSmbUrl(
                "smb://nas.test/My%20Media/Movies".into()
            ))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn slow_probe_is_terminated_and_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", r#"echo $$ > "$1"; exec /bin/sleep 30"#, "probe"])
            .arg(&pidfile);
        assert_eq!(run_probe(&mut command, Duration::from_millis(300)), None);
        let pid = std::fs::read_to_string(pidfile).unwrap();
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        // Signal zero checks whether the PID still exists without sending a signal.
        assert_eq!(unsafe { kill(pid.trim().parse().unwrap(), 0) }, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(3)); // ESRCH on macOS
    }

    #[test]
    fn mounted_exact_share_and_host_reveals_torrent() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("item"), []).unwrap();
        let mounts = [SmbMount {
            host: "nas.test:1445".into(),
            share: "downloads".into(),
            mount_point: dir.path().into(),
        }];
        let found = resolve_remote(
            "/srv/downloads",
            "item",
            &ServerConfig::default(),
            "nas.test:1445",
            &mounts,
            |_| panic!(),
        );
        assert_eq!(
            found,
            Some(RevealAction::OpenLocal(
                dir.path().join("item").to_string_lossy().into_owned()
            ))
        );
    }

    #[test]
    fn plan_reveal_prefers_existing_local_path() {
        let dir = std::env::temp_dir().join("qbittorrent-client-reveal-plan-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("movie.mkv");
        std::fs::write(&file, b"x").unwrap();

        // Local translated path exists → OpenLocal, no SMB needed.
        let cfg = ServerConfig {
            path_mappings: vec![PathMapping {
                remote_prefix: "/remote".into(),
                local_prefix: dir.to_str().unwrap().into(),
            }],
            ..Default::default()
        };
        let action = plan_reveal("/remote/movie.mkv", "movie.mkv", Some(&cfg)).unwrap();
        assert_eq!(
            action,
            RevealAction::OpenLocal(file.to_str().unwrap().into())
        );

        // Unknown remote path with no mounts/mappings → helpful error.
        let err = plan_reveal("/definitely/not/here", "", None).unwrap_err();
        assert!(err.contains("/definitely/not/here"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_smb_mounts_parses_real_mount_output() {
        // Smoke test: must not panic on any host; entries parsed from real
        // `mount` output should have plausible fields.
        let mounts = list_smb_mounts();
        for m in mounts {
            assert!(!m.host.is_empty());
            assert!(!m.share.is_empty());
            assert!(m.mount_point.is_absolute());
            assert!(!m.share.contains('/'));
        }
    }

    #[test]
    fn resolve_reveal_target_prefers_existing_torrent_path() {
        let dir = std::env::temp_dir().join("qbittorrent-client-reveal-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("movie.mkv");
        std::fs::write(&file, b"x").unwrap();

        // Existing torrent file inside the save dir → reveal the file itself.
        assert_eq!(
            resolve_reveal_target(dir.to_str().unwrap(), "movie.mkv"),
            file.to_str().unwrap()
        );
        // Missing torrent → fall back to the save directory.
        assert_eq!(
            resolve_reveal_target(dir.to_str().unwrap(), "missing.mkv"),
            dir.to_str().unwrap()
        );
        // Empty name → save directory.
        assert_eq!(
            resolve_reveal_target(dir.to_str().unwrap(), ""),
            dir.to_str().unwrap()
        );

        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn reveal_in_file_manager_rejects_missing_paths() {
        // Error paths must not spawn anything.
        assert!(reveal_in_file_manager("").is_err());
        assert!(reveal_in_file_manager("/definitely/does/not/exist").is_err());
    }
}
