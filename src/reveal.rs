//! Reveal-in-file-manager logic, including SMB fallbacks for remote servers.
//!
//! Resolution order for a torrent's remote save path:
//! 1. The server's configured path mappings → a local path, if it exists.
//! 2. An already-mounted SMB share that contains the remote path (macOS).
//! 3. A fresh SMB connection (`smb://…`) built from the server config or the
//!    qBittorrent URL host, probed with `smbutil` when needed (macOS).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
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
    let local = resolve_reveal_target(&translated, name);
    if Path::new(&local).exists() {
        return Ok(RevealAction::OpenLocal(local));
    }

    #[cfg(target_os = "macos")]
    {
        // Prefer the configured SMB host override, then the qBittorrent URL host.
        let prefer_host = cfg.and_then(|s| {
            if !s.smb_host.trim().is_empty() {
                Some(s.smb_host.trim().to_string())
            } else {
                smb_host_from_url(&s.url)
            }
        });

        // 2. An SMB share that is already mounted and contains the remote path.
        if let Some(mounted) = find_via_existing_mount(save_path, prefer_host.as_deref()) {
            let mounted = mounted.to_string_lossy().into_owned();
            let target = resolve_reveal_target(&mounted, name);
            return Ok(RevealAction::OpenLocal(target));
        }

        // 3. A fresh SMB connection via the server config / share probing.
        if let Some(url) = resolve_smb_url(save_path, cfg) {
            return Ok(RevealAction::OpenSmbUrl(url));
        }
    }

    Err(format!(
        "No local path for “{save_path}”. Mount the SMB share, or add an SMB mapping in the server's connection settings."
    ))
}

/// Run a reveal plan for a torrent, toasting the outcome.
pub fn reveal_torrent(save_path: &str, name: &str, cfg: Option<&ServerConfig>, ui: &mut Ui<'_>) {
    match plan_reveal(save_path, name, cfg) {
        Ok(RevealAction::OpenLocal(path)) => {
            if let Err(e) = reveal_in_file_manager(&path) {
                ui.toast(e).danger();
            }
        }
        Ok(RevealAction::OpenSmbUrl(url)) => {
            ui.toast(format!("Connecting via SMB: {url}")).success();
            if let Err(e) = open_smb_url(&url) {
                ui.toast(e).danger();
            }
        }
        Err(msg) => {
            ui.toast(msg).warning();
        }
    }
}

/// Open an `smb://` URL in the platform file manager (Finder on macOS).
pub fn open_smb_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not open SMB connection: {e}"))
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

/// Strip an optional `:port` suffix; IPv6 literals in brackets stay intact.
fn strip_port(hostport: &str) -> &str {
    if let Some(bracketed) = hostport.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("")
    } else {
        hostport.split(':').next().unwrap_or("")
    }
}

/// Parse one line of `mount` output into an SMB mount, if it is one.
///
/// Example lines:
/// `//user@192.168.1.50/downloads on /Volumes/downloads (smbfs, nodev, ...)`
/// `//user@host.tailnet.ts.net:1445/rclone on /Volumes/rclone (smbfs, ...)`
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
    let host = strip_port(parts.next()?).to_string();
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

/// Candidate subpaths of `remote_path` inside `mount`, most specific first.
///
/// An empty candidate means the share root itself; it is only offered when the
/// share name actually appears in the remote path, so unrelated mounts never
/// match by accident.
fn mount_candidates(remote_path: &str, mount: &SmbMount) -> Vec<String> {
    let comps: Vec<&str> = remote_path.split('/').filter(|c| !c.is_empty()).collect();
    let mut out: Vec<String> = Vec::new();

    // Share-name match: everything after the last component equal to the share.
    if let Some(idx) = comps
        .iter()
        .rposition(|c| c.eq_ignore_ascii_case(&mount.share))
    {
        out.push(comps[idx + 1..].join("/"));
    }
    // Suffix match: everything after each component, longest subpath first.
    for k in 0..comps.len() {
        let sub = comps[k + 1..].join("/");
        if !sub.is_empty() && !out.contains(&sub) {
            out.push(sub);
        }
    }
    // The share root itself is only a valid fallback when the share name
    // actually appears in the remote path.
    let share_hit = comps.iter().any(|c| c.eq_ignore_ascii_case(&mount.share));
    if share_hit && !out.iter().any(|s| s.is_empty()) {
        out.push(String::new());
    }
    out
}

/// Find an existing SMB mount whose contents cover `remote_path`.
///
/// Mounts whose host matches `prefer_host` are considered first.
pub fn find_via_existing_mount(remote_path: &str, prefer_host: Option<&str>) -> Option<PathBuf> {
    let mounts = list_smb_mounts();
    find_mount_for(remote_path, &mounts, prefer_host)
}

/// Matching core of [`find_via_existing_mount`], split out for testing.
fn find_mount_for(
    remote_path: &str,
    mounts: &[SmbMount],
    prefer_host: Option<&str>,
) -> Option<PathBuf> {
    let mut ordered: Vec<&SmbMount> = mounts.iter().collect();
    if let Some(h) = prefer_host {
        ordered.sort_by_key(|m| !m.host.eq_ignore_ascii_case(h));
    }
    for m in ordered {
        for cand in mount_candidates(remote_path, m) {
            let candidate = if cand.is_empty() {
                m.mount_point.clone()
            } else {
                m.mount_point.join(&cand)
            };
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Extract the host from an http(s) URL, ignoring userinfo, port, and path.
pub fn smb_host_from_url(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(hostport);
    let host = strip_port(hostport);
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// Ask the server which SMB shares it exposes (`smbutil view`, macOS).
///
/// Returns `None` when the probe fails, times out, or needs interactive auth.
pub fn list_remote_shares(host: &str) -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = mpsc::channel();
        let target = format!("//{host}");
        std::thread::spawn(move || {
            let _ = tx.send(Command::new("smbutil").arg(&target).output());
        });
        let Ok(Ok(out)) = rx.recv_timeout(Duration::from_secs(3)) else {
            return None;
        };
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut shares = Vec::new();
        for line in text.lines().skip(2) {
            let Some(name) = line.split_whitespace().next() else {
                continue;
            };
            if name.is_empty()
                || name.starts_with('-')
                || name.eq_ignore_ascii_case("IPC$")
                || name.eq_ignore_ascii_case("ADMIN$")
            {
                continue;
            }
            shares.push(name.to_string());
        }
        if shares.is_empty() {
            None
        } else {
            Some(shares)
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = host;
        None
    }
}

/// Build an `smb://host/share/subpath` URL for a remote path.
///
/// Uses the server's explicit `smb_host` / `smb_shares` config first, then
/// probes the server for share names and matches path components.
pub fn resolve_smb_url(remote_path: &str, cfg: Option<&ServerConfig>) -> Option<String> {
    let cfg = cfg?;
    let host = if !cfg.smb_host.trim().is_empty() {
        cfg.smb_host.trim().to_string()
    } else {
        smb_host_from_url(&cfg.url)?
    };

    let comps: Vec<&str> = remote_path.split('/').filter(|c| !c.is_empty()).collect();

    // 1. Explicit remote-prefix → share mappings (longest prefix wins).
    let mut best: Option<(usize, &str)> = None;
    for m in &cfg.smb_shares {
        let rp = m.remote_prefix.trim();
        let share = m.share.trim();
        if rp.is_empty() || share.is_empty() {
            continue;
        }
        let rp_comps: Vec<&str> = rp.split('/').filter(|c| !c.is_empty()).collect();
        if comps.len() >= rp_comps.len()
            && comps
                .iter()
                .zip(rp_comps.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
            && best.is_none_or(|(n, _)| rp_comps.len() > n)
        {
            best = Some((rp_comps.len(), share));
        }
    }
    if let Some((n, share)) = best {
        return Some(smb_url(&host, share, &comps[n..].join("/")));
    }

    // 2. Probe the server for share names and match path components.
    if let Some(shares) = list_remote_shares(&host) {
        for (i, comp) in comps.iter().enumerate() {
            if let Some(share) = shares.iter().find(|s| s.eq_ignore_ascii_case(comp)) {
                return Some(smb_url(&host, share, &comps[i + 1..].join("/")));
            }
        }
    }

    None
}

fn smb_url(host: &str, share: &str, subpath: &str) -> String {
    if subpath.is_empty() {
        format!("smb://{host}/{share}")
    } else {
        format!("smb://{host}/{share}/{subpath}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{PathMapping, SmbShareMapping};

    #[test]
    fn parses_smb_mount_lines() {
        let m = parse_mount_line(
            "//user@192.168.1.50/downloads on /Volumes/downloads (smbfs, nodev, nosuid, mounted by adrian)",
        )
        .unwrap();
        assert_eq!(m.host, "192.168.1.50");
        assert_eq!(m.share, "downloads");
        assert_eq!(m.mount_point, PathBuf::from("/Volumes/downloads"));

        // No user, bare host.
        let m = parse_mount_line("//nas.local/media on /Volumes/media (smbfs, ...)").unwrap();
        assert_eq!(m.host, "nas.local");
        assert_eq!(m.share, "media");

        // Port in the mount spec is stripped from the host.
        let m = parse_mount_line(
            "//rclone-smb@pve.tail4d474d.ts.net:1445/rclone on /Volumes/rclone (smbfs, nodev, nosuid, mounted by adrianfeeger)",
        )
        .unwrap();
        assert_eq!(m.host, "pve.tail4d474d.ts.net");
        assert_eq!(m.share, "rclone");
        assert_eq!(m.mount_point, PathBuf::from("/Volumes/rclone"));

        // Non-SMB filesystems are ignored.
        assert!(parse_mount_line("/dev/disk3s1s1 on / (apfs, sealed, local)").is_none());
        assert!(parse_mount_line("garbage").is_none());
    }

    #[test]
    fn extracts_host_from_urls() {
        assert_eq!(
            smb_host_from_url("http://192.168.1.50:8080"),
            Some("192.168.1.50".into())
        );
        assert_eq!(
            smb_host_from_url("https://user:pass@nas.local:8080/"),
            Some("nas.local".into())
        );
        assert_eq!(smb_host_from_url("http://[::1]:8080"), Some("::1".into()));
        assert_eq!(smb_host_from_url(""), None);
        assert_eq!(smb_host_from_url("http://"), None);
    }

    #[test]
    fn mount_candidates_order_and_share_root_rule() {
        let mount = SmbMount {
            host: "h".into(),
            share: "downloads".into(),
            mount_point: PathBuf::from("/Volumes/downloads"),
        };
        // Share-name match comes first, then longer suffixes.
        let cands = mount_candidates("/srv/downloads/movies/file.mkv", &mount);
        assert_eq!(cands[0], "movies/file.mkv");
        assert!(cands.contains(&"file.mkv".to_string()));

        // Save path is the share root itself.
        let cands = mount_candidates("/srv/downloads", &mount);
        assert!(cands.iter().any(|c| c.is_empty()));

        // Unrelated mount: no share-name hit, and the share root is NOT a
        // candidate (otherwise every mount would match every path).
        let cands = mount_candidates("/srv/other/thing", &mount);
        assert!(!cands.iter().any(|c| c.is_empty()));
    }

    #[test]
    fn finds_mounted_path_and_prefers_host() {
        let dir = std::env::temp_dir().join("qbittorrent-client-reveal-smb-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("movies")).unwrap();
        std::fs::write(dir.join("movies/file.mkv"), b"x").unwrap();
        let mount_point = dir.to_str().unwrap().to_string();

        let mounts = vec![
            SmbMount {
                host: "other.host".into(),
                share: "downloads".into(),
                mount_point: PathBuf::from("/Volumes/elsewhere"),
            },
            SmbMount {
                host: "192.168.1.50".into(),
                share: "downloads".into(),
                mount_point: PathBuf::from(&mount_point),
            },
        ];
        // Prefers the mount whose host matches the qBittorrent server.
        let found = find_mount_for(
            "/srv/downloads/movies/file.mkv",
            &mounts,
            Some("192.168.1.50"),
        );
        assert_eq!(
            found,
            Some(PathBuf::from(&mount_point).join("movies/file.mkv"))
        );
        // No host preference still finds it.
        let found = find_mount_for("/srv/downloads/movies/file.mkv", &mounts, None);
        assert_eq!(
            found,
            Some(PathBuf::from(&mount_point).join("movies/file.mkv"))
        );
        // Unrelated remote path matches nothing.
        assert_eq!(find_mount_for("/srv/other/thing", &mounts, None), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_smb_url_uses_explicit_config() {
        let cfg = ServerConfig {
            url: "http://192.168.1.50:8080".into(),
            smb_shares: vec![SmbShareMapping {
                remote_prefix: "/srv/downloads".into(),
                share: "downloads".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            resolve_smb_url("/srv/downloads/movies/file.mkv", Some(&cfg)),
            Some("smb://192.168.1.50/downloads/movies/file.mkv".into())
        );
        // Share root itself.
        assert_eq!(
            resolve_smb_url("/srv/downloads", Some(&cfg)),
            Some("smb://192.168.1.50/downloads".into())
        );
        // smb_host override wins over the URL host.
        let cfg2 = ServerConfig {
            url: "http://192.168.1.50:8080".into(),
            smb_host: "nas.backend".into(),
            smb_shares: vec![SmbShareMapping {
                remote_prefix: "/srv/downloads".into(),
                share: "downloads".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            resolve_smb_url("/srv/downloads/x", Some(&cfg2)),
            Some("smb://nas.backend/downloads/x".into())
        );
        // No config, no URL → None (no probing attempted without a host).
        assert_eq!(resolve_smb_url("/srv/downloads/x", None), None);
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
