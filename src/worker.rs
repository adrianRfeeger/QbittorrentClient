use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use cpui::Waker;

use crate::api::QbitClient;
use crate::models::*;

pub enum WorkerCmd {
    SetWaker(Waker),
    Connect(ServerConfig),
    TestConnection(ServerConfig),
    Disconnect,
    Refresh,
    SelectHash(Option<String>),
    Start(Vec<String>),
    Stop(Vec<String>),
    ForceStart(Vec<String>, bool),
    SuperSeeding(Vec<String>, bool),
    AutoTmm(Vec<String>, bool),
    ToggleSequential(Vec<String>),
    ToggleFirstLastPiece(Vec<String>),
    Recheck(Vec<String>),
    Reannounce(Vec<String>),
    Delete(Vec<String>, bool),
    AddTorrent(AddTorrentParams),
    SetCategory(Vec<String>, String),
    CreateCategory(String, String),
    AddTags(Vec<String>, String),
    RemoveTags(Vec<String>, String),
    CreateTags(String),
    RenameTorrent(String, String),
    SetLocation(Vec<String>, String),
    AddTrackers(String, String),
    AddWebSeeds(String, String),
    SetFilePriority(String, Vec<usize>, i32),
    ToggleAltSpeed,
    SetGlobalLimits(u64, u64),
}

pub enum WorkerEvent {
    Connected {
        server_id: String,
        server_name: String,
        version: String,
    },
    Disconnected(String),
    PollError(String),
    TestResult(Result<String, String>),
    Snapshot {
        torrents: Vec<TorrentInfo>,
        maindata: MainDataResponse,
    },
    Details {
        hash: String,
        properties: TorrentProperties,
        piece_states: Vec<u8>,
        trackers: Vec<TorrentTracker>,
        peers: Vec<TorrentPeer>,
        webseeds: Vec<WebSeed>,
        files: Vec<TorrentFile>,
    },
    ToastOk(String),
    ToastErr(String),
}

fn as_refs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

pub fn spawn_worker(cmd_rx: Receiver<WorkerCmd>, evt_tx: Sender<WorkerEvent>) {
    thread::spawn(move || {
        let mut waker: Option<Waker> = None;
        let mut client: Option<QbitClient> = None;
        let mut selected_hash: Option<String> = None;
        let mut needs_poll = false;

        macro_rules! emit {
            ($e:expr) => {{
                if evt_tx.send($e).is_err() {
                    return;
                }
                if let Some(w) = &waker {
                    w.wake();
                }
            }};
        }

        macro_rules! mutate {
            ($msg:expr, $f:expr) => {
                match client.as_ref() {
                    Some(c) => match ($f)(c) {
                        Ok(()) => {
                            let m: &str = $msg;
                            if !m.is_empty() {
                                emit!(WorkerEvent::ToastOk(m.to_string()));
                            }
                            needs_poll = true;
                        }
                        Err(e) => emit!(WorkerEvent::ToastErr(e)),
                    },
                    None => emit!(WorkerEvent::ToastErr("Not connected to server".into())),
                }
            };
        }

        loop {
            match cmd_rx.recv_timeout(Duration::from_millis(2000)) {
                Ok(first_cmd) => {
                    let mut cmds = vec![first_cmd];
                    while let Ok(more) = cmd_rx.try_recv() {
                        cmds.push(more);
                    }
                    for cmd in cmds {
                        match cmd {
                            WorkerCmd::SetWaker(w) => {
                                waker = Some(w);
                            }
                            WorkerCmd::Connect(cfg) => {
                                selected_hash = None;
                                let id = cfg.id.clone();
                                let name = cfg.display_name();
                                match QbitClient::new(&cfg) {
                                    Ok(c) => match c.login().and_then(|()| c.version()) {
                                        Ok(ver) => {
                                            client = Some(c);
                                            needs_poll = true;
                                            emit!(WorkerEvent::Connected {
                                                server_id: id,
                                                server_name: name,
                                                version: ver,
                                            });
                                        }
                                        Err(e) => {
                                            client = None;
                                            emit!(WorkerEvent::Disconnected(e));
                                        }
                                    },
                                    Err(e) => {
                                        client = None;
                                        emit!(WorkerEvent::Disconnected(e));
                                    }
                                }
                            }
                            WorkerCmd::TestConnection(cfg) => match QbitClient::new(&cfg) {
                                Ok(c) => match c.login().and_then(|()| c.version()) {
                                    Ok(ver) => {
                                        emit!(WorkerEvent::TestResult(Ok(format!(
                                            "Connection successful (qBittorrent {ver})"
                                        ))));
                                    }
                                    Err(e) => emit!(WorkerEvent::TestResult(Err(e))),
                                },
                                Err(e) => emit!(WorkerEvent::TestResult(Err(e))),
                            },
                            WorkerCmd::Disconnect => {
                                client = None;
                                selected_hash = None;
                                emit!(WorkerEvent::Disconnected("Disconnected".into()));
                            }
                            WorkerCmd::Refresh => {
                                needs_poll = true;
                            }
                            WorkerCmd::SelectHash(h) => {
                                let changed = selected_hash != h;
                                selected_hash = h;
                                if changed
                                    && selected_hash.is_some()
                                    && let (Some(c), Some(hash)) =
                                        (client.as_ref(), selected_hash.clone())
                                    && let Ok(properties) = c.properties(&hash)
                                {
                                    emit!(WorkerEvent::Details {
                                        piece_states: c.piece_states(&hash).unwrap_or_default(),
                                        trackers: c.trackers(&hash).unwrap_or_default(),
                                        peers: c.peers(&hash).unwrap_or_default(),
                                        webseeds: c.webseeds(&hash).unwrap_or_default(),
                                        files: c.files(&hash).unwrap_or_default(),
                                        hash,
                                        properties,
                                    });
                                }
                            }
                            WorkerCmd::Start(h) => {
                                mutate!("Started torrent(s)", |c: &QbitClient| c
                                    .start(&as_refs(&h)))
                            }
                            WorkerCmd::Stop(h) => {
                                mutate!("Stopped torrent(s)", |c: &QbitClient| c.stop(&as_refs(&h)))
                            }
                            WorkerCmd::ForceStart(h, val) => mutate!(
                                if val {
                                    "Force start enabled"
                                } else {
                                    "Force start disabled"
                                },
                                |c: &QbitClient| c.force_start(&as_refs(&h), val)
                            ),
                            WorkerCmd::SuperSeeding(h, val) => {
                                mutate!("Updated super seeding", |c: &QbitClient| c
                                    .set_super_seeding(&as_refs(&h), val))
                            }
                            WorkerCmd::AutoTmm(h, val) => {
                                mutate!("Updated automatic torrent management", |c: &QbitClient| c
                                    .set_auto_tmm(&as_refs(&h), val))
                            }
                            WorkerCmd::ToggleSequential(h) => {
                                mutate!("Toggled sequential download", |c: &QbitClient| c
                                    .toggle_sequential(&as_refs(&h)))
                            }
                            WorkerCmd::ToggleFirstLastPiece(h) => {
                                mutate!("Toggled first/last piece priority", |c: &QbitClient| c
                                    .toggle_first_last_piece(&as_refs(&h)))
                            }
                            WorkerCmd::Recheck(h) => {
                                mutate!("Rechecking torrent data…", |c: &QbitClient| c
                                    .recheck(&as_refs(&h)))
                            }
                            WorkerCmd::Reannounce(h) => {
                                mutate!("Reannounced to trackers", |c: &QbitClient| c
                                    .reannounce(&as_refs(&h)))
                            }
                            WorkerCmd::Delete(h, delete_files) => {
                                if let Some(sel) = &selected_hash
                                    && h.contains(sel)
                                {
                                    selected_hash = None;
                                }
                                mutate!("Removed torrent(s)", |c: &QbitClient| {
                                    c.delete(&as_refs(&h), delete_files)
                                });
                            }
                            WorkerCmd::AddTorrent(p) => {
                                mutate!("Torrent added", |c: &QbitClient| c.add_torrent(&p))
                            }
                            WorkerCmd::SetCategory(h, cat) => {
                                mutate!("Updated category", |c: &QbitClient| c
                                    .set_category(&as_refs(&h), &cat))
                            }
                            WorkerCmd::CreateCategory(cat, path) => {
                                mutate!("Category created", |c: &QbitClient| c
                                    .create_category(&cat, &path))
                            }
                            WorkerCmd::AddTags(h, tags) => {
                                mutate!("Added tag(s)", |c: &QbitClient| c
                                    .add_tags(&as_refs(&h), &tags))
                            }
                            WorkerCmd::RemoveTags(h, tags) => {
                                mutate!("Removed tag(s)", |c: &QbitClient| c
                                    .remove_tags(&as_refs(&h), &tags))
                            }
                            WorkerCmd::CreateTags(tags) => {
                                mutate!("Tag created", |c: &QbitClient| c.create_tags(&tags))
                            }
                            WorkerCmd::RenameTorrent(hash, name) => {
                                mutate!("Renamed torrent", |c: &QbitClient| c
                                    .rename_torrent(&hash, &name))
                            }
                            WorkerCmd::SetLocation(h, loc) => {
                                mutate!("Updated save path", |c: &QbitClient| c
                                    .set_location(&as_refs(&h), &loc))
                            }
                            WorkerCmd::AddTrackers(hash, urls) => {
                                mutate!("Added tracker(s)", |c: &QbitClient| c
                                    .add_trackers(&hash, &urls))
                            }
                            WorkerCmd::AddWebSeeds(hash, urls) => {
                                mutate!("Added web seed(s)", |c: &QbitClient| c
                                    .add_webseeds(&hash, &urls))
                            }
                            WorkerCmd::SetFilePriority(hash, ids, prio) => {
                                mutate!("Updated file priority", |c: &QbitClient| c
                                    .set_file_priority(&hash, &ids, prio))
                            }
                            WorkerCmd::ToggleAltSpeed => {
                                mutate!("", |c: &QbitClient| c.toggle_alt_speed())
                            }
                            WorkerCmd::SetGlobalLimits(dl, up) => {
                                mutate!("Updated global speed limits", |c: &QbitClient| c
                                    .set_global_limits(dl, up))
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if client.is_some() {
                        needs_poll = true;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }

            if needs_poll {
                needs_poll = false;
                if let Some(c) = client.as_ref() {
                    match c.torrents().and_then(|t| c.maindata().map(|m| (t, m))) {
                        Ok((torrents, maindata)) => {
                            emit!(WorkerEvent::Snapshot { torrents, maindata });
                        }
                        Err(e) => {
                            if e.starts_with("JSON ") {
                                emit!(WorkerEvent::PollError(e));
                            } else {
                                emit!(WorkerEvent::Disconnected(e));
                            }
                        }
                    }
                    if let Some(hash) = selected_hash.clone()
                        && let Ok(properties) = c.properties(&hash)
                    {
                        emit!(WorkerEvent::Details {
                            piece_states: c.piece_states(&hash).unwrap_or_default(),
                            trackers: c.trackers(&hash).unwrap_or_default(),
                            peers: c.peers(&hash).unwrap_or_default(),
                            webseeds: c.webseeds(&hash).unwrap_or_default(),
                            files: c.files(&hash).unwrap_or_default(),
                            hash,
                            properties,
                        });
                    }
                }
            }
        }
    });
}
