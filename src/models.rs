use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct PathMapping {
    pub remote_prefix: String,
    pub local_prefix: String,
}

/// Maps a remote save-path prefix to an SMB share name, used to build
/// `smb://host/share/...` URLs when revealing on remote servers.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SmbShareMapping {
    pub remote_prefix: String,
    pub share: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ServerConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    pub username: String,
    pub password: String,
    #[serde(default = "default_true")]
    pub auto_connect: bool,
    pub insecure_tls: bool,
    pub path_mappings: Vec<PathMapping>,
    /// SMB host override; when empty the host of `url` is used.
    #[serde(default)]
    pub smb_host: String,
    /// Remote-prefix → SMB share mappings for reveal via SMB.
    #[serde(default)]
    pub smb_shares: Vec<SmbShareMapping>,
}

impl ServerConfig {
    pub fn new_id() -> String {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{:016x}", n)
    }

    pub fn display_name(&self) -> String {
        if !self.name.trim().is_empty() {
            self.name.trim().to_string()
        } else if !self.url.trim().is_empty() {
            self.url.trim().to_string()
        } else {
            "New Server".to_string()
        }
    }

    pub fn translate_path(&self, remote: &str) -> String {
        for m in &self.path_mappings {
            let rp = m.remote_prefix.trim_end_matches('/');
            let lp = m.local_prefix.trim_end_matches('/');
            if !rp.is_empty()
                && (remote == rp || remote.strip_prefix(rp).is_some_and(|s| s.starts_with('/')))
            {
                return format!("{}{}", lp, &remote[rp.len()..]);
            }
        }
        remote.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedSettings {
    pub servers: Vec<ServerConfig>,
    pub active_server_id: Option<String>,
    pub sidebar_width: f32,
    pub inspector_height: f32,
    #[serde(default = "default_true")]
    pub show_inspector: bool,
    pub column_widths: Vec<f32>,
}

pub fn settings_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join(".config").join("qbittorrent-client"))
}

pub fn load_settings() -> SavedSettings {
    let dir = settings_dir();
    let mut out: Option<SavedSettings> = dir
        .as_ref()
        .and_then(|d| fs::read_to_string(d.join("settings.json")).ok())
        .and_then(|raw| serde_json::from_str::<SavedSettings>(&raw).ok());

    if out.is_none()
        && let Some(mut cfg) = dir
            .as_ref()
            .and_then(|d| fs::read_to_string(d.join("config.json")).ok())
            .and_then(|raw| serde_json::from_str::<ServerConfig>(&raw).ok())
    {
        if cfg.id.trim().is_empty() {
            cfg.id = ServerConfig::new_id();
        }
        if cfg.name.trim().is_empty() {
            cfg.name = "My qBittorrent".to_string();
        }
        cfg.auto_connect = true;
        let id = cfg.id.clone();
        out = Some(SavedSettings {
            servers: vec![cfg],
            active_server_id: Some(id),
            show_inspector: true,
            ..Default::default()
        });
    }

    let mut s = out.unwrap_or_else(|| SavedSettings {
        show_inspector: true,
        ..Default::default()
    });
    if s.sidebar_width < 140.0 {
        s.sidebar_width = 220.0;
    }
    if s.inspector_height < 120.0 {
        s.inspector_height = 250.0;
    }
    s
}

pub fn save_settings(s: &SavedSettings) {
    if let Some(dir) = settings_dir()
        && fs::create_dir_all(&dir).is_ok()
        && let Ok(json) = serde_json::to_string_pretty(s)
    {
        use std::io::Write;
        let result = (|| -> std::io::Result<()> {
            let mut file = tempfile::NamedTempFile::new_in(&dir)?;
            file.write_all(json.as_bytes())?;
            file.as_file().sync_all()?;
            file.persist(dir.join("settings.json"))?;
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("Could not save server settings: {error}");
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorrentInfo {
    pub hash: String,
    pub magnet_uri: String,
    pub name: String,
    pub size: u64,
    pub total_size: i64,
    pub progress: f64,
    pub dlspeed: u64,
    pub upspeed: u64,
    pub priority: i64,
    pub num_seeds: i64,
    pub num_complete: i64,
    pub num_leechs: i64,
    pub num_incomplete: i64,
    pub ratio: f64,
    pub eta: i64,
    pub state: String,
    pub seq_dl: bool,
    pub f_l_piece_prio: bool,
    pub category: String,
    pub tags: String,
    pub super_seeding: bool,
    pub force_start: bool,
    pub auto_tmm: bool,
    pub save_path: String,
    pub added_on: i64,
    pub completion_on: i64,
    pub seen_complete: i64,
    pub tracker: String,
    pub dl_limit: i64,
    pub up_limit: i64,
    pub downloaded: u64,
    pub uploaded: u64,
    pub amount_left: u64,
    pub time_active: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerState {
    pub dl_info_speed: u64,
    pub dl_info_data: u64,
    pub up_info_speed: u64,
    pub up_info_data: u64,
    pub dl_rate_limit: u64,
    pub up_rate_limit: u64,
    pub dht_nodes: u64,
    pub connection_status: String,
    pub free_space_on_disk: i64,
    pub use_alt_speed_limits: bool,
    pub alltime_dl: u64,
    pub alltime_ul: u64,
    pub global_ratio: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CategoryInfo {
    pub name: String,
    #[serde(rename = "savePath", default)]
    pub save_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MainDataResponse {
    pub server_state: ServerState,
    pub categories: BTreeMap<String, CategoryInfo>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorrentProperties {
    pub save_path: String,
    pub creation_date: i64,
    pub piece_size: i64,
    pub pieces_num: i64,
    pub pieces_have: i64,
    pub comment: String,
    pub total_wasted: u64,
    pub total_uploaded: u64,
    pub total_downloaded: u64,
    pub up_limit: i64,
    pub dl_limit: i64,
    pub time_elapsed: i64,
    pub seeding_time: i64,
    pub nb_connections: u64,
    pub nb_connections_limit: i64,
    pub share_ratio: f64,
    pub addition_date: i64,
    pub completion_date: i64,
    pub created_by: String,
    pub dl_speed_avg: u64,
    pub up_speed_avg: u64,
    pub eta: i64,
    pub peers: u64,
    pub peers_total: i64,
    pub seeds: u64,
    pub seeds_total: i64,
    pub reannounce: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorrentTracker {
    pub url: String,
    pub status: i32,
    pub tier: i32,
    pub num_peers: i32,
    pub num_seeds: i32,
    pub num_leeches: i32,
    pub num_downloaded: i32,
    pub msg: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorrentPeer {
    pub ip: String,
    pub port: u16,
    pub client: String,
    pub country: String,
    pub country_code: String,
    pub progress: f64,
    pub dl_speed: u64,
    pub up_speed: u64,
    pub downloaded: u64,
    pub uploaded: u64,
    pub flags: String,
    pub relevance: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorrentPeersResponse {
    pub peers: BTreeMap<String, TorrentPeer>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WebSeed {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorrentFile {
    pub index: usize,
    pub name: String,
    pub size: u64,
    pub progress: f64,
    pub priority: i32,
    pub availability: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AddTorrentParams {
    pub urls: String,
    pub files: Vec<PathBuf>,
    pub save_path: String,
    pub category: String,
    pub tags: String,
    pub stopped: bool,
    pub sequential: bool,
    pub first_last_piece: bool,
    pub skip_checking: bool,
    pub auto_tmm: bool,
}

pub fn format_optional_bytes(n: i64) -> String {
    u64::try_from(n).map(format_bytes).unwrap_or_else(|_| "—".into())
}

pub fn format_count(n: i64) -> String {
    if n < 0 { "—".into() } else { n.to_string() }
}

pub fn format_bytes(b: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if b == 0 {
        return "0 B".to_string();
    }
    let mut v = b as f64;
    let mut i = 0usize;
    while v >= 1024.0 && i + 1 < UNITS.len() {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", b)
    } else if v >= 100.0 {
        format!("{:.0} {}", v, UNITS[i])
    } else if v >= 10.0 {
        format!("{:.1} {}", v, UNITS[i])
    } else {
        format!("{:.2} {}", v, UNITS[i])
    }
}

pub fn format_speed(b: u64) -> String {
    format!("{}/s", format_bytes(b))
}

pub fn format_eta(s: i64) -> String {
    if !(0..8_640_000).contains(&s) {
        "∞".to_string()
    } else {
        format_duration(s)
    }
}

pub fn format_duration(total: i64) -> String {
    let t = total.max(0);
    let (d, h, m, s) = (t / 86_400, (t % 86_400) / 3_600, (t % 3_600) / 60, t % 60);
    if d > 0 {
        format!("{}d {}h", d, h)
    } else if h > 0 {
        format!("{}h {}m", h, m)
    } else if m > 0 {
        format!("{}m {}s", m, s)
    } else {
        format!("{}s", s)
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn format_timestamp(ts: i64) -> String {
    if ts <= 0 {
        return "—".to_string();
    }
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        y,
        m,
        d,
        secs / 3_600,
        (secs % 3_600) / 60
    )
}

pub fn friendly_state(s: &str) -> &str {
    match s {
        "stoppedDL" | "pausedDL" | "paused" => "Stopped",
        "stoppedUP" | "pausedUP" => "Completed",
        "uploading" => "Seeding",
        "stalledUP" => "Seeding (idle)",
        "forcedUP" => "Seeding [F]",
        "downloading" => "Downloading",
        "forcedDL" => "Downloading [F]",
        "stalledDL" => "Stalled",
        "metaDL" | "forcedMetaDL" | "stalledMeta" => "Metadata",
        "checkingDL" | "checkingUP" | "checkingResumeData" => "Checking",
        "queuedDL" | "queuedUP" => "Queued",
        "allocating" => "Allocating",
        "moving" => "Moving",
        "error" => "Error",
        "missingFiles" => "Missing Files",
        "" | "unknown" => "Unknown",
        other => other,
    }
}

pub fn tracker_host(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('[') || trimmed.starts_with('*') {
        return String::new();
    }
    let after_scheme = trimmed.split_once("://").map(|(_, r)| r).unwrap_or(trimmed);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host_no_port = if host.starts_with('[') {
        host
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host_no_port.trim().to_lowercase()
}

pub fn priority_label(p: i32) -> &'static str {
    match p {
        0 => "Do not download",
        1 => "Normal",
        6 => "High",
        7 => "Maximum",
        _ => "Mixed",
    }
}

pub fn tracker_status_label(s: i32) -> &'static str {
    match s {
        0 => "Disabled",
        1 => "Not contacted",
        2 => "Working",
        3 => "Updating",
        4 => "Not working",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_unknown_swarm_counts() {
        let t: TorrentInfo = serde_json::from_str(r#"{"total_size":-1,"num_seeds":0,"num_complete":-1,"num_leechs":2,"num_incomplete":-1}"#).unwrap();
        assert_eq!(t.num_complete, -1);
        assert_eq!(format_optional_bytes(t.total_size), "—");
        assert_eq!(t.num_incomplete, -1);
        assert_eq!(format_count(t.num_complete), "—");
        assert_eq!(format_count(t.num_seeds), "0");
        let p: TorrentProperties = serde_json::from_str(r#"{"seeds_total":-1,"peers_total":-1}"#).unwrap();
        assert_eq!(p.seeds_total, -1);
        let st: ServerState = serde_json::from_str(r#"{"free_space_on_disk":-1}"#).unwrap();
        assert_eq!(st.free_space_on_disk, -1);
    }

    #[test]
    fn formats_bytes_and_speed() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.50 KiB");
        assert_eq!(format_speed(1_048_576), "1.00 MiB/s");
    }

    #[test]
    fn formats_eta_and_timestamps() {
        assert_eq!(format_eta(-1), "∞");
        assert_eq!(format_eta(8_640_000), "∞");
        assert_eq!(format_eta(3661), "1h 1m");
        assert_eq!(format_timestamp(0), "—");
        assert_eq!(format_timestamp(1_700_000_000), "2023-11-14 22:13");
    }

    #[test]
    fn translates_paths_and_tracker_hosts() {
        let cfg = ServerConfig {
            path_mappings: vec![PathMapping {
                remote_prefix: "/downloads".into(),
                local_prefix: "/Volumes/NAS/downloads".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            cfg.translate_path("/downloads/movies/film.mkv"),
            "/Volumes/NAS/downloads/movies/film.mkv"
        );
        assert_eq!(
            cfg.translate_path("/downloads-old/file"),
            "/downloads-old/file"
        );
        assert_eq!(
            tracker_host("udp://tracker.opentrackr.org:1337/announce"),
            "tracker.opentrackr.org"
        );
        assert_eq!(tracker_host("** [DHT] **"), "");
    }
}
