use std::sync::mpsc::Sender;

use cpui::{Align, IconName, Rect, Sizing, TableColumn, Ui};

use crate::models::{
    ServerConfig, TorrentFile, TorrentInfo, TorrentPeer, TorrentProperties, TorrentTracker,
    WebSeed, format_bytes, format_count, format_optional_bytes, format_duration, format_eta, format_speed, format_timestamp,
    priority_label, tracker_status_label,
};
use crate::reveal::{reveal_label, reveal_torrent};
use crate::worker::WorkerCmd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    General,
    Trackers,
    Peers,
    WebSeeds,
    Content,
}

#[derive(Default)]
pub struct InspectorState {
    pub tab: InspectorTab,
    pub hash: Option<String>,
    pub props: Option<TorrentProperties>,
    pub piece_states: Vec<u8>,
    pub trackers: Vec<TorrentTracker>,
    pub peers: Vec<TorrentPeer>,
    pub webseeds: Vec<WebSeed>,
    pub files: Vec<TorrentFile>,
    pub new_tracker_url: String,
    pub new_webseed_url: String,
    pub file_filter: String,
}

pub fn render_inspector(
    ui: &mut Ui<'_>,
    state: &mut InspectorState,
    selected: Option<&TorrentInfo>,
    active_server: Option<&ServerConfig>,
    cmd_tx: &Sender<WorkerCmd>,
    on_close: &mut bool,
) {
    ui.column().fill().bg_surface().children(|ui| {
        ui.row()
            .w_fill()
            .px(12)
            .py(4)
            .gap(8)
            .bg_muted()
            .children(|ui| {
                let trackers_lbl = format!("Trackers ({})", state.trackers.len());
                let peers_lbl = format!("Peers ({})", state.peers.len());
                let seeds_lbl = format!("HTTP Sources ({})", state.webseeds.len());
                let files_lbl = format!("Content ({})", state.files.len());
                let tabs = [
                    (InspectorTab::General, "General"),
                    (InspectorTab::Trackers, trackers_lbl.as_str()),
                    (InspectorTab::Peers, peers_lbl.as_str()),
                    (InspectorTab::WebSeeds, seeds_lbl.as_str()),
                    (InspectorTab::Content, files_lbl.as_str()),
                ];
                ui.tabs(&mut state.tab, &tabs).line();
                ui.spacer();
                if let Some(t) = selected {
                    ui.text(&t.name).text_sm().muted().truncate();
                }
                if ui
                    .button("Hide torrent details")
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip("Hide Inspector")
                    .clicked()
                {
                    *on_close = true;
                }
            });

        let Some(sel) = selected else {
            ui.column().fill().center().children(|ui| {
                ui.empty("No torrent selected").description(
                    "Select a torrent above to inspect transfer stats, pieces, trackers, peers, and files.",
                );
            });
            return;
        };

        match state.tab {
            InspectorTab::General => render_general(ui, state, sel, active_server),
            InspectorTab::Trackers => render_trackers(ui, state, &sel.hash, cmd_tx),
            InspectorTab::Peers => render_peers(ui, state),
            InspectorTab::WebSeeds => render_webseeds(ui, state, &sel.hash, cmd_tx),
            InspectorTab::Content => render_content(ui, state, &sel.hash, cmd_tx),
        }
    });
}

fn render_general(
    ui: &mut Ui<'_>,
    state: &mut InspectorState,
    sel: &TorrentInfo,
    active_server: Option<&ServerConfig>,
) {
    let frac = sel.progress.clamp(0.0, 1.0) as f32;
    let pieces = state.piece_states.clone();

    ui.scroll().fill().p(12).gap(10).children(|ui| {
        ui.row().w_fill().gap(10).children(|ui| {
            ui.text("Pieces").text_sm().font_semibold();
            ui.canvas(Sizing::FILL, 14).rounded(4).paint(|p| {
                let (w, h) = p.size();
                p.rounded(Rect::new(0.0, 0.0, w, h), 4.0, p.theme().border);
                if pieces.is_empty() {
                    let fw = w * frac;
                    if fw > 0.0 {
                        p.rounded(Rect::new(0.0, 0.0, fw, h), 4.0, p.theme().accent);
                    }
                } else {
                    let buckets = 220.min((w as usize).max(1));
                    let bw = w / buckets as f32;
                    let total = pieces.len();
                    for b in 0..buckets {
                        let start = b * total / buckets;
                        let end = (((b + 1) * total / buckets).max(start + 1)).min(total);
                        let mut have = 0usize;
                        let mut dl = 0usize;
                        for &s in &pieces[start..end] {
                            match s {
                                2 => have += 1,
                                1 => dl += 1,
                                _ => {}
                            }
                        }
                        if have > 0 || dl > 0 {
                            let x = b as f32 * bw;
                            let color = if have * 2 >= end - start {
                                p.theme().accent
                            } else if dl > 0 {
                                p.theme().warning
                            } else {
                                p.theme().accent.alpha(0.45)
                            };
                            p.rect(Rect::new(x, 0.0, bw.ceil(), h), color);
                        }
                    }
                }
            });
            ui.text(format!("{:.1}%", sel.progress * 100.0))
                .text_sm()
                .mono();
        });

        let magnet = if !sel.magnet_uri.is_empty() {
            sel.magnet_uri.clone()
        } else {
            format!("magnet:?xt=urn:btih:{}", sel.hash)
        };
        let raw_save_path = state
            .props
            .as_ref()
            .filter(|p| !p.save_path.is_empty())
            .map(|p| p.save_path.clone())
            .unwrap_or_else(|| sel.save_path.clone());
        let local_path = active_server
            .map(|s| s.translate_path(&raw_save_path))
            .unwrap_or_else(|| raw_save_path.clone());

        ui.flow().w_fill().gap(8).children(|ui| {
            if ui
                .button("Copy Magnet")
                .small()
                .outline()
                .icon(IconName::Link)
                .clicked()
            {
                ui.copy_text(&magnet);
                ui.toast("Magnet link copied").success();
            }
            if ui
                .button("Copy Info Hash")
                .small()
                .outline()
                .icon(IconName::Hash)
                .clicked()
            {
                ui.copy_text(&sel.hash);
                ui.toast("Info hash copied").success();
            }
            if ui
                .button("Copy Save Path")
                .small()
                .outline()
                .icon(IconName::Copy)
                .clicked()
            {
                ui.copy_text(&raw_save_path);
                ui.toast("Save path copied").success();
            }
            if ui
                .button(reveal_label())
                .small()
                .outline()
                .icon(IconName::FolderOpen)
                .tooltip(format!("Open {local_path}"))
                .clicked()
            {
                reveal_torrent(&raw_save_path, &sel.name, active_server, ui);
            }
        });

        let props = state.props.clone().unwrap_or_default();
        ui.grid_cols(2).w_fill().gap(12).children(|ui| {
            ui.column()
                .w_fill()
                .gap(5)
                .p(10)
                .bordered()
                .rounded_md()
                .children(|ui| {
                    ui.text("Transfer").font_semibold();
                    kv(
                        ui,
                        "Time Active",
                        format!(
                            "{} (seeding {})",
                            format_duration(props.time_elapsed.max(sel.time_active)),
                            format_duration(props.seeding_time)
                        ),
                    );
                    kv(ui, "ETA", format_eta(sel.eta));
                    kv(
                        ui,
                        "Downloaded",
                        format!(
                            "{} ({}/s avg)",
                            format_bytes(props.total_downloaded.max(sel.downloaded)),
                            format_bytes(props.dl_speed_avg)
                        ),
                    );
                    kv(
                        ui,
                        "Uploaded",
                        format!(
                            "{} ({}/s avg)",
                            format_bytes(props.total_uploaded.max(sel.uploaded)),
                            format_bytes(props.up_speed_avg)
                        ),
                    );
                    kv(ui, "Share Ratio", format!("{:.2}", sel.ratio));
                    kv(
                        ui,
                        "Seeds / Peers",
                        format!(
                            "{} ({}) / {} ({})",
                            format_count(sel.num_seeds), format_count(sel.num_complete), format_count(sel.num_leechs), format_count(sel.num_incomplete)
                        ),
                    );
                    kv(
                        ui,
                        "Connections",
                        format!(
                            "{} (max {})",
                            props.nb_connections, props.nb_connections_limit
                        ),
                    );
                    kv(ui, "Wasted", format_bytes(props.total_wasted));
                    kv(ui, "Reannounce In", format_duration(props.reannounce));
                });

            ui.column()
                .w_fill()
                .gap(5)
                .p(10)
                .bordered()
                .rounded_md()
                .children(|ui| {
                    ui.text("Information").font_semibold();
                    kv(ui, "Total Size", format_optional_bytes(sel.total_size));
                    kv(
                        ui,
                        "Pieces",
                        format!(
                            "{} / {} ({})",
                            format_count(props.pieces_have),
                            format_count(props.pieces_num),
                            format_optional_bytes(props.piece_size)
                        ),
                    );
                    let show_local_path = local_path != raw_save_path;
                    kv(ui, "Save Path", raw_save_path);
                    if show_local_path {
                        kv(ui, "Local Path", local_path);
                    }
                    kv(ui, "Info Hash", sel.hash.clone());
                    kv(
                        ui,
                        "Category / Tags",
                        format!(
                            "{} / {}",
                            if sel.category.is_empty() {
                                "—"
                            } else {
                                &sel.category
                            },
                            if sel.tags.is_empty() {
                                "—"
                            } else {
                                &sel.tags
                            }
                        ),
                    );
                    kv(
                        ui,
                        "Added On",
                        format_timestamp(props.addition_date.max(sel.added_on)),
                    );
                    kv(
                        ui,
                        "Completed On",
                        format_timestamp(props.completion_date.max(sel.completion_on)),
                    );
                    if !props.created_by.is_empty() {
                        kv(ui, "Created By", props.created_by);
                    }
                    if !props.comment.is_empty() {
                        kv(ui, "Comment", props.comment);
                    }
                });
        });
    });
}

fn render_trackers(
    ui: &mut Ui<'_>,
    state: &mut InspectorState,
    hash: &str,
    cmd_tx: &Sender<WorkerCmd>,
) {
    ui.column().fill().p(8).gap(8).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text_input(&mut state.new_tracker_url)
                .placeholder("Add tracker announce URL (one per line or single URL)…");
            if ui
                .button("Add Tracker")
                .small()
                .primary()
                .icon(IconName::Plus)
                .clicked()
            {
                let url = state.new_tracker_url.trim().to_string();
                if !url.is_empty() {
                    let _ = cmd_tx.send(WorkerCmd::AddTrackers(hash.to_string(), url));
                    state.new_tracker_url.clear();
                }
            }
        });

        let trackers = &state.trackers;
        let cols = [
            TableColumn::new("Tier").w(54),
            TableColumn::new("URL").w(280).resizable(),
            TableColumn::new("Status").w(120),
            TableColumn::new("Seeds").w(70).align(Align::End),
            TableColumn::new("Peers").w(70).align(Align::End),
            TableColumn::new("Leeches").w(76).align(Align::End),
            TableColumn::new("Message").w_fill(),
        ];
        ui.table(&cols, trackers.len())
            .row_height(26)
            .h_fill()
            .show(|row, i| {
                let tr = &trackers[i];
                row.text(tr.tier).text_sm().mono();
                row.text(&tr.url).text_sm();
                row.cell(|ui| {
                    let b = ui.badge(tracker_status_label(tr.status));
                    match tr.status {
                        2 => {
                            b.success();
                        }
                        3 => {
                            b.warning();
                        }
                        4 => {
                            b.danger();
                        }
                        _ => {}
                    }
                });
                row.text(tr.num_seeds).text_sm().mono();
                row.text(tr.num_peers).text_sm().mono();
                row.text(tr.num_leeches).text_sm().mono();
                row.text(&tr.msg).text_sm().muted();
            });
    });
}

fn render_peers(ui: &mut Ui<'_>, state: &InspectorState) {
    ui.column().fill().p(8).children(|ui| {
        let peers = &state.peers;
        let cols = [
            TableColumn::new("Country").w(100).resizable(),
            TableColumn::new("IP:Port").w(165).resizable(),
            TableColumn::new("Client").w(160).resizable(),
            TableColumn::new("Flags").w(76),
            TableColumn::new("Progress").w(120),
            TableColumn::new("Down Speed").w(100).align(Align::End),
            TableColumn::new("Up Speed").w(100).align(Align::End),
            TableColumn::new("Downloaded").w(100).align(Align::End),
            TableColumn::new("Uploaded").w_fill().align(Align::End),
        ];
        ui.table(&cols, peers.len())
            .row_height(26)
            .h_fill()
            .show(|row, i| {
                let p = &peers[i];
                let country = if !p.country.is_empty() {
                    p.country.as_str()
                } else {
                    p.country_code.as_str()
                };
                row.text(country).text_sm();
                row.text(format!("{}:{}", p.ip, p.port)).text_sm().mono();
                row.text(&p.client).text_sm();
                row.text(&p.flags).text_sm().mono();
                row.cell(|ui| {
                    progress_cell(ui, p.progress as f32);
                });
                row.text(format_speed(p.dl_speed)).text_sm().mono();
                row.text(format_speed(p.up_speed)).text_sm().mono();
                row.text(format_bytes(p.downloaded)).text_sm().mono();
                row.text(format_bytes(p.uploaded)).text_sm().mono();
            });
    });
}

fn render_webseeds(
    ui: &mut Ui<'_>,
    state: &mut InspectorState,
    hash: &str,
    cmd_tx: &Sender<WorkerCmd>,
) {
    ui.column().fill().p(8).gap(8).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text_input(&mut state.new_webseed_url)
                .placeholder("Add HTTP/FTP web seed URL…");
            if ui
                .button("Add Web Seed")
                .small()
                .primary()
                .icon(IconName::Plus)
                .clicked()
            {
                let url = state.new_webseed_url.trim().to_string();
                if !url.is_empty() {
                    let _ = cmd_tx.send(WorkerCmd::AddWebSeeds(hash.to_string(), url));
                    state.new_webseed_url.clear();
                }
            }
        });

        let webseeds = &state.webseeds;
        let cols = [TableColumn::new("HTTP / Web Seed URL").w_fill()];
        ui.table(&cols, webseeds.len())
            .row_height(26)
            .h_fill()
            .show(|row, i| {
                row.text(&webseeds[i].url).text_sm().mono();
            });
    });
}

fn render_content(
    ui: &mut Ui<'_>,
    state: &mut InspectorState,
    hash: &str,
    cmd_tx: &Sender<WorkerCmd>,
) {
    ui.column().fill().p(8).gap(8).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text_input(&mut state.file_filter)
                .placeholder("Filter torrent files…");
            if ui.button("Normal All").small().outline().clicked() && !state.files.is_empty() {
                let ids: Vec<usize> = state.files.iter().map(|f| f.index).collect();
                let _ = cmd_tx.send(WorkerCmd::SetFilePriority(hash.to_string(), ids, 1));
            }
            if ui.button("Skip All").small().outline().clicked() && !state.files.is_empty() {
                let ids: Vec<usize> = state.files.iter().map(|f| f.index).collect();
                let _ = cmd_tx.send(WorkerCmd::SetFilePriority(hash.to_string(), ids, 0));
            }
        });

        let filter = state.file_filter.trim().to_lowercase();
        let files: Vec<&TorrentFile> = state
            .files
            .iter()
            .filter(|f| filter.is_empty() || f.name.to_lowercase().contains(&filter))
            .collect();

        let cols = [
            TableColumn::new("Name").w(360).resizable(),
            TableColumn::new("Size").w(96).align(Align::End),
            TableColumn::new("Progress").w(140),
            TableColumn::new("Availability").w(90).align(Align::End),
            TableColumn::new("Priority").w_fill(),
        ];
        ui.table(&cols, files.len())
            .row_height(28)
            .h_fill()
            .show(|row, i| {
                let f = files[i];
                row.text(&f.name).text_sm();
                row.text(format_bytes(f.size)).text_sm().mono();
                row.cell(|ui| {
                    progress_cell(ui, f.progress as f32);
                });
                row.text(format!("{:.0}%", (f.availability.max(0.0)) * 100.0))
                    .text_sm()
                    .mono();
                row.cell(|ui| {
                    let btn = ui
                        .button(priority_label(f.priority))
                        .small()
                        .outline()
                        .response();
                    ui.dropdown_menu(&btn).children(|ui| {
                        for (p, label) in [
                            (0, "Do not download"),
                            (1, "Normal"),
                            (6, "High"),
                            (7, "Maximum"),
                        ] {
                            if ui.menu_item(label).clicked() {
                                let _ = cmd_tx.send(WorkerCmd::SetFilePriority(
                                    hash.to_string(),
                                    vec![f.index],
                                    p,
                                ));
                            }
                        }
                    });
                });
            });
    });
}

fn kv(ui: &mut Ui<'_>, k: &str, v: String) {
    ui.row().w_fill().gap(8).children(|ui| {
        ui.text(k).text_sm().muted();
        ui.spacer();
        ui.text(v).text_sm().mono().truncate();
    });
}

fn progress_cell(ui: &mut Ui<'_>, frac: f32) {
    let clamped = frac.clamp(0.0, 1.0);
    ui.row().w_fill().gap(6).children(|ui| {
        ui.progress(f64::from(clamped)).w(72);
        ui.text(format!("{:.0}%", clamped * 100.0)).text_sm().mono();
    });
}
