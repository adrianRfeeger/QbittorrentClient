use std::fs;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::{Client, multipart};
use serde::de::DeserializeOwned;

use crate::models::*;

#[derive(Debug, Clone)]
pub struct QbitClient {
    http: Client,
    base_url: String,
    username: String,
    password: String,
}

impl QbitClient {
    pub fn new(config: &ServerConfig) -> Result<Self, String> {
        let mut url = config.url.trim().to_string();
        if url.is_empty() {
            return Err("Server URL cannot be empty".into());
        }
        if !url.contains("://") {
            url = format!("http://{}", url);
        }
        while url.ends_with('/') {
            url.pop();
        }
        let http = Client::builder()
            .cookie_store(true)
            .danger_accept_invalid_certs(config.insecure_tls)
            .user_agent("qbit-cpui/0.2")
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| format!("HTTP client error: {e}"))?;
        Ok(Self {
            http,
            base_url: url,
            username: config.username.clone(),
            password: config.password.clone(),
        })
    }

    fn get_text(&self, path: &str, query: Option<&[(&str, &str)]>) -> Result<String, String> {
        for attempt in 0..2 {
            let mut req = self
                .http
                .get(format!("{}{}", self.base_url, path))
                .header("Referer", &self.base_url)
                .header("Origin", &self.base_url);
            if let Some(q) = query {
                req = req.query(q);
            }
            let resp = req.send().map_err(|e| format!("GET {path}: {e}"))?;
            let status = resp.status();
            if status == StatusCode::FORBIDDEN && attempt == 0 && self.login().is_ok() {
                continue;
            }
            let body = resp.text().map_err(|e| e.to_string())?;
            if !status.is_success() {
                return Err(format!("GET {path} -> HTTP {status}: {}", body.trim()));
            }
            return Ok(body);
        }
        Err(format!("GET {path} unauthorized"))
    }

    fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: Option<&[(&str, &str)]>,
    ) -> Result<T, String> {
        let body = self.get_text(path, query)?;
        serde_json::from_str::<T>(&body).map_err(|e| format!("JSON {path}: {e}"))
    }

    fn post_form(&self, path: &str, fields: &[(&str, &str)]) -> Result<StatusCode, String> {
        for attempt in 0..2 {
            let resp = self
                .http
                .post(format!("{}{}", self.base_url, path))
                .header("Referer", &self.base_url)
                .header("Origin", &self.base_url)
                .form(fields)
                .send()
                .map_err(|e| format!("POST {path}: {e}"))?;
            let status = resp.status();
            if status == StatusCode::FORBIDDEN && attempt == 0 && self.login().is_ok() {
                continue;
            }
            return Ok(status);
        }
        Ok(StatusCode::FORBIDDEN)
    }

    fn post_ok(&self, path: &str, fields: &[(&str, &str)]) -> Result<(), String> {
        let status = self.post_form(path, fields)?;
        if status.is_success() {
            Ok(())
        } else {
            Err(format!("{path} failed with HTTP {status}"))
        }
    }

    pub fn login(&self) -> Result<(), String> {
        let resp = self
            .http
            .post(format!("{}/api/v2/auth/login", self.base_url))
            .header("Referer", &self.base_url)
            .header("Origin", &self.base_url)
            .form(&[
                ("username", self.username.as_str()),
                ("password", self.password.as_str()),
            ])
            .send()
            .map_err(|e| format!("Connection failed: {e}"))?;
        let status = resp.status();
        let body = resp.text().map_err(|e| e.to_string())?;
        let trimmed = body.trim();
        if status == StatusCode::NO_CONTENT || (status.is_success() && trimmed == "Ok.") {
            Ok(())
        } else if trimmed == "Fails." {
            Err("Invalid username or password".to_string())
        } else {
            Err(format!("Login failed: HTTP {status} ({trimmed})"))
        }
    }

    pub fn version(&self) -> Result<String, String> {
        Ok(self
            .get_text("/api/v2/app/version", None)?
            .trim()
            .to_string())
    }

    pub fn torrents(&self) -> Result<Vec<TorrentInfo>, String> {
        self.get_json("/api/v2/torrents/info", None)
    }

    pub fn maindata(&self) -> Result<MainDataResponse, String> {
        self.get_json("/api/v2/sync/maindata", None)
    }

    pub fn properties(&self, hash: &str) -> Result<TorrentProperties, String> {
        self.get_json("/api/v2/torrents/properties", Some(&[("hash", hash)]))
    }

    pub fn piece_states(&self, hash: &str) -> Result<Vec<u8>, String> {
        self.get_json("/api/v2/torrents/pieceStates", Some(&[("hash", hash)]))
    }

    pub fn trackers(&self, hash: &str) -> Result<Vec<TorrentTracker>, String> {
        self.get_json("/api/v2/torrents/trackers", Some(&[("hash", hash)]))
    }

    pub fn peers(&self, hash: &str) -> Result<Vec<TorrentPeer>, String> {
        let resp: TorrentPeersResponse =
            self.get_json("/api/v2/sync/torrentPeers", Some(&[("hash", hash)]))?;
        Ok(resp.peers.into_values().collect())
    }

    pub fn webseeds(&self, hash: &str) -> Result<Vec<WebSeed>, String> {
        self.get_json("/api/v2/torrents/webseeds", Some(&[("hash", hash)]))
    }

    pub fn files(&self, hash: &str) -> Result<Vec<TorrentFile>, String> {
        self.get_json("/api/v2/torrents/files", Some(&[("hash", hash)]))
    }

    pub fn stop(&self, hashes: &[&str]) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        let status = self.post_form("/api/v2/torrents/stop", &[("hashes", joined.as_str())])?;
        if status == StatusCode::NOT_FOUND {
            self.post_ok("/api/v2/torrents/pause", &[("hashes", joined.as_str())])
        } else if status.is_success() {
            Ok(())
        } else {
            Err(format!("Stop failed: HTTP {status}"))
        }
    }

    pub fn start(&self, hashes: &[&str]) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        let status = self.post_form("/api/v2/torrents/start", &[("hashes", joined.as_str())])?;
        if status == StatusCode::NOT_FOUND {
            self.post_ok("/api/v2/torrents/resume", &[("hashes", joined.as_str())])
        } else if status.is_success() {
            Ok(())
        } else {
            Err(format!("Start failed: HTTP {status}"))
        }
    }

    pub fn force_start(&self, hashes: &[&str], val: bool) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/setForceStart",
            &[
                ("hashes", joined.as_str()),
                ("value", if val { "true" } else { "false" }),
            ],
        )
    }

    pub fn set_super_seeding(&self, hashes: &[&str], val: bool) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/setSuperSeeding",
            &[
                ("hashes", joined.as_str()),
                ("value", if val { "true" } else { "false" }),
            ],
        )
    }

    pub fn set_auto_tmm(&self, hashes: &[&str], enable: bool) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/setAutoManagement",
            &[
                ("hashes", joined.as_str()),
                ("enable", if enable { "true" } else { "false" }),
            ],
        )
    }

    pub fn recheck(&self, hashes: &[&str]) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok("/api/v2/torrents/recheck", &[("hashes", joined.as_str())])
    }

    pub fn reannounce(&self, hashes: &[&str]) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/reannounce",
            &[("hashes", joined.as_str())],
        )
    }

    pub fn toggle_sequential(&self, hashes: &[&str]) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/toggleSequentialDownload",
            &[("hashes", joined.as_str())],
        )
    }

    pub fn toggle_first_last_piece(&self, hashes: &[&str]) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/toggleFirstLastPiecePrio",
            &[("hashes", joined.as_str())],
        )
    }

    pub fn delete(&self, hashes: &[&str], delete_files: bool) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/delete",
            &[
                ("hashes", joined.as_str()),
                ("deleteFiles", if delete_files { "true" } else { "false" }),
            ],
        )
    }

    pub fn add_torrent(&self, p: &AddTorrentParams) -> Result<(), String> {
        if p.urls.trim().is_empty() && p.files.is_empty() {
            return Err("Provide at least one magnet/URL or .torrent file".into());
        }
        let mut form = multipart::Form::new();
        for f in &p.files {
            let data = fs::read(f).map_err(|e| format!("Read {}: {e}", f.display()))?;
            let file_name = f
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("upload.torrent")
                .to_string();
            let part = multipart::Part::bytes(data)
                .file_name(file_name)
                .mime_str("application/x-bittorrent")
                .map_err(|e| e.to_string())?;
            form = form.part("torrents", part);
        }
        if !p.urls.trim().is_empty() {
            form = form.text("urls", p.urls.trim().to_string());
        }
        if !p.save_path.trim().is_empty() {
            form = form.text("savepath", p.save_path.trim().to_string());
        }
        if !p.category.trim().is_empty() {
            form = form.text("category", p.category.trim().to_string());
        }
        if !p.tags.trim().is_empty() {
            form = form.text("tags", p.tags.trim().to_string());
        }
        let stopped_str = if p.stopped { "true" } else { "false" };
        form = form.text("paused", stopped_str);
        form = form.text("stopped", stopped_str);
        if p.sequential {
            form = form.text("sequentialDownload", "true");
        }
        if p.first_last_piece {
            form = form.text("firstLastPiecePrio", "true");
        }
        if p.skip_checking {
            form = form.text("skip_checking", "true");
        }
        if p.auto_tmm {
            form = form.text("autoTMM", "true");
        }

        let resp = self
            .http
            .post(format!("{}/api/v2/torrents/add", self.base_url))
            .header("Referer", &self.base_url)
            .header("Origin", &self.base_url)
            .multipart(form)
            .send()
            .map_err(|e| format!("Add torrent failed: {e}"))?;
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        if !status.is_success() || body.trim() == "Fails." {
            return Err(format!("Add torrent failed: HTTP {status} {body}"));
        }
        Ok(())
    }

    pub fn set_category(&self, hashes: &[&str], category: &str) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/setCategory",
            &[("hashes", joined.as_str()), ("category", category)],
        )
    }

    pub fn create_category(&self, category: &str, save_path: &str) -> Result<(), String> {
        self.post_ok(
            "/api/v2/torrents/createCategory",
            &[("category", category), ("savePath", save_path)],
        )
    }

    pub fn add_tags(&self, hashes: &[&str], tags: &str) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/addTags",
            &[("hashes", joined.as_str()), ("tags", tags)],
        )
    }

    pub fn remove_tags(&self, hashes: &[&str], tags: &str) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/removeTags",
            &[("hashes", joined.as_str()), ("tags", tags)],
        )
    }

    pub fn create_tags(&self, tags: &str) -> Result<(), String> {
        self.post_ok("/api/v2/torrents/createTags", &[("tags", tags)])
    }

    pub fn rename_torrent(&self, hash: &str, name: &str) -> Result<(), String> {
        self.post_ok("/api/v2/torrents/rename", &[("hash", hash), ("name", name)])
    }

    pub fn set_location(&self, hashes: &[&str], location: &str) -> Result<(), String> {
        if hashes.is_empty() {
            return Ok(());
        }
        let joined = hashes.join("|");
        self.post_ok(
            "/api/v2/torrents/setLocation",
            &[("hashes", joined.as_str()), ("location", location)],
        )
    }

    pub fn add_trackers(&self, hash: &str, urls: &str) -> Result<(), String> {
        self.post_ok(
            "/api/v2/torrents/addTrackers",
            &[("hash", hash), ("urls", urls)],
        )
    }

    pub fn add_webseeds(&self, hash: &str, urls: &str) -> Result<(), String> {
        self.post_ok(
            "/api/v2/torrents/addWebSeeds",
            &[("hash", hash), ("urls", urls)],
        )
    }

    pub fn set_file_priority(
        &self,
        hash: &str,
        ids: &[usize],
        priority: i32,
    ) -> Result<(), String> {
        let id_str = ids
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join("|");
        let prio_str = priority.to_string();
        self.post_ok(
            "/api/v2/torrents/filePrio",
            &[
                ("hash", hash),
                ("id", id_str.as_str()),
                ("priority", prio_str.as_str()),
            ],
        )
    }

    pub fn toggle_alt_speed(&self) -> Result<(), String> {
        self.post_ok("/api/v2/transfer/toggleSpeedLimitsMode", &[])
    }

    pub fn set_global_limits(&self, dl_bytes_s: u64, up_bytes_s: u64) -> Result<(), String> {
        let dl = dl_bytes_s.to_string();
        let up = up_bytes_s.to_string();
        self.post_ok(
            "/api/v2/transfer/setDownloadLimit",
            &[("limit", dl.as_str())],
        )?;
        self.post_ok("/api/v2/transfer/setUploadLimit", &[("limit", up.as_str())])
    }
}
