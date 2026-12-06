use std::path::PathBuf;
use std::sync::mpsc::Sender;

use cpui::{FileDialog, IconName, Ui};

#[cfg(target_os = "macos")]
use crate::models::SmbShareMapping;
use crate::models::{AddTorrentParams, PathMapping, SavedSettings, ServerConfig, save_settings};
use crate::reveal::{example_local_path, reveal_label};
use crate::worker::WorkerCmd;

#[derive(Default)]
pub struct DialogsState {
    pub selected_server_idx: usize,
    pub draft_server: ServerConfig,
    pub show_password: bool,
    pub test_status: Option<Result<String, String>>,
    pub draft_loaded_id: Option<String>,

    pub add_params: AddTorrentParams,

    pub target_hashes: Vec<String>,
    pub rename_hash: String,
    pub rename_value: String,
    pub location_value: String,
    pub category_name: String,
    pub category_save_path: String,
    pub tag_value: String,
    pub dl_limit_kib: u64,
    pub up_limit_kib: u64,
}

impl DialogsState {
    pub fn open_server_manager(&mut self, ui: &mut Ui<'_>, settings: &SavedSettings) {
        let active = settings.active_server_id.as_deref();
        let source = active
            .and_then(|id| settings.servers.iter().find(|s| s.id == id))
            .or_else(|| settings.servers.first());

        match source {
            Some(srv) => {
                self.selected_server_idx = settings
                    .servers
                    .iter()
                    .position(|s| s.id == srv.id)
                    .unwrap_or(0);
                self.draft_server = srv.clone();
                self.draft_loaded_id = Some(srv.id.clone());
            }
            None => {
                self.selected_server_idx = 0;
                self.draft_server = ServerConfig {
                    id: ServerConfig::new_id(),
                    name: "Local qBittorrent".to_string(),
                    url: "http://127.0.0.1:8080".to_string(),
                    username: "admin".to_string(),
                    password: String::new(),
                    auto_connect: true,
                    insecure_tls: false,
                    path_mappings: Vec::new(),
                    smb_host: String::new(),
                    smb_shares: Vec::new(),
                };
                self.draft_loaded_id = None;
            }
        }

        self.show_password = false;
        self.test_status = None;
        ui.open_dialog("servers");
    }

    pub fn open_add_torrent(&mut self, ui: &mut Ui<'_>, files: Vec<PathBuf>) {
        self.add_params = AddTorrentParams {
            files,
            auto_tmm: false,
            ..Default::default()
        };
        ui.open_dialog("add_torrent");
    }
}

fn upsert_server(d: &mut DialogsState, settings: &mut SavedSettings) {
    if d.draft_server.id.trim().is_empty() {
        d.draft_server.id = ServerConfig::new_id();
    }
    let id = d.draft_server.id.clone();
    match settings.servers.iter().position(|s| s.id == id) {
        Some(idx) => {
            settings.servers[idx] = d.draft_server.clone();
            d.selected_server_idx = idx;
        }
        None => {
            settings.servers.push(d.draft_server.clone());
            d.selected_server_idx = settings.servers.len() - 1;
        }
    }
    d.draft_loaded_id = Some(id);
}

fn send(cmd_tx: &Sender<WorkerCmd>, cmd: WorkerCmd) {
    let _ = cmd_tx.send(cmd);
}

pub fn render_dialogs(
    ui: &mut Ui<'_>,
    d: &mut DialogsState,
    settings: &mut SavedSettings,
    categories: &[String],
    cmd_tx: &Sender<WorkerCmd>,
) {
    render_server_manager(ui, d, settings, cmd_tx);
    render_add_torrent(ui, d, categories, cmd_tx);
    render_delete_torrent(ui, d, cmd_tx);
    render_rename_torrent(ui, d, cmd_tx);
    render_set_location(ui, d, cmd_tx);
    render_new_category(ui, d, cmd_tx);
    render_new_tag(ui, d, cmd_tx);
    render_speed_limits(ui, d, cmd_tx);
}

fn render_server_manager(
    ui: &mut Ui<'_>,
    d: &mut DialogsState,
    settings: &mut SavedSettings,
    cmd_tx: &Sender<WorkerCmd>,
) {
    ui.sheet("servers")
        .title("Server Connections")
        .description("Manage saved qBittorrent servers, credentials, and path mappings.")
        .size(640)
        .children(|ui| {
            ui.row().w_fill().h_fill().gap(12).children(|ui| {
                ui.column()
                    .w(195)
                    .h_fill()
                    .p(8)
                    .gap(4)
                    .bg_muted()
                    .bordered()
                    .rounded_md()
                    .children(|ui| {
                        ui.sidebar_label("SAVED SERVERS");
                        if settings.servers.is_empty() {
                            ui.text("No saved servers yet.").text_sm().muted();
                        } else {
                            for (idx, srv) in settings.servers.iter().enumerate() {
                                let is_active = settings.active_server_id.as_deref()
                                    == Some(srv.id.as_str());
                                let item = ui
                                    .sidebar_item(
                                        &mut d.selected_server_idx,
                                        idx,
                                        srv.display_name(),
                                    )
                                    .icon(IconName::Server);
                                if is_active {
                                    item.badge("●");
                                }
                            }

                            if let Some(srv) = settings.servers.get(d.selected_server_idx)
                                && d.draft_loaded_id.as_deref() != Some(srv.id.as_str()) {
                                    d.draft_server = srv.clone();
                                    d.draft_loaded_id = Some(srv.id.clone());
                                    d.test_status = None;
                                }
                        }

                        ui.spacer();
                        ui.column().w_fill().gap(6).children(|ui| {
                            if ui
                                .button("New Server")
                                .outline()
                                .small()
                                .w_fill()
                                .icon(IconName::Plus)
                                .clicked()
                            {
                                d.draft_server = ServerConfig {
                                    id: ServerConfig::new_id(),
                                    name: String::new(),
                                    url: "http://127.0.0.1:8080".to_string(),
                                    username: "admin".to_string(),
                                    password: String::new(),
                                    auto_connect: true,
                                    insecure_tls: false,
                                    path_mappings: Vec::new(),
                                    smb_host: String::new(),
                                    smb_shares: Vec::new(),
                                };
                                d.draft_loaded_id = Some(d.draft_server.id.clone());
                                d.selected_server_idx = usize::MAX;
                                d.test_status = None;
                            }

                            ui.row().w_fill().gap(6).children(|ui| {
                                if ui
                                    .button("Duplicate")
                                    .outline()
                                    .small()
                                    .w_fill()
                                    .clicked()
                                {
                                    let mut copy = d.draft_server.clone();
                                    copy.id = ServerConfig::new_id();
                                    copy.name =
                                        format!("{} Copy", d.draft_server.display_name());
                                    d.draft_loaded_id = Some(copy.id.clone());
                                    d.draft_server = copy;
                                    d.selected_server_idx = usize::MAX;
                                    d.test_status = None;
                                }
                                if ui
                                    .button("Remove")
                                    .danger()
                                    .small()
                                    .disabled(settings.servers.is_empty())
                                    .clicked()
                                    && let Some(pos) = settings
                                        .servers
                                        .iter()
                                        .position(|s| s.id == d.draft_server.id)
                                    {
                                        let removed = settings.servers.remove(pos);
                                        if settings.active_server_id.as_deref()
                                            == Some(removed.id.as_str())
                                        {
                                            settings.active_server_id =
                                                settings.servers.first().map(|s| s.id.clone());
                                        }
                                        save_settings(settings);
                                        d.selected_server_idx =
                                            pos.min(settings.servers.len().saturating_sub(1));
                                        if let Some(next) =
                                            settings.servers.get(d.selected_server_idx)
                                        {
                                            d.draft_server = next.clone();
                                            d.draft_loaded_id = Some(next.id.clone());
                                        } else {
                                            d.draft_server = ServerConfig {
                                                id: ServerConfig::new_id(),
                                                url: "http://127.0.0.1:8080".to_string(),
                                                auto_connect: true,
                                                ..Default::default()
                                            };
                                            d.draft_loaded_id = None;
                                        }
                                        ui.toast("Removed saved server");
                                    }
                            });
                        });
                    });

                ui.scroll().fill().p(4).gap(10).children(|ui| {
                    ui.field("Connection Name")
                        .description("Shown in the toolbar server switcher.")
                        .children(|ui| {
                            ui.text_input(&mut d.draft_server.name)
                                .placeholder("Home NAS / Seedbox");
                        });

                    ui.field("WebUI URL")
                        .required()
                        .description("Include http:// or https:// and port (e.g. http://192.0.2.10:8080).")
                        .children(|ui| {
                            ui.text_input(&mut d.draft_server.url)
                                .placeholder("http://192.0.2.10:8080");
                        });

                    ui.grid_cols(2).w_fill().gap(8).children(|ui| {
                        ui.field("Username").children(|ui| {
                            ui.text_input(&mut d.draft_server.username)
                                .placeholder("admin");
                        });
                        ui.field("Password").children(|ui| {
                            ui.row().w_fill().gap(6).children(|ui| {
                                if d.show_password {
                                    ui.text_input(&mut d.draft_server.password)
                                        .placeholder("Password");
                                } else {
                                    ui.text_input(&mut d.draft_server.password)
                                        .placeholder("Password")
                                        .password();
                                }
                                let icon = if d.show_password {
                                    IconName::EyeOff
                                } else {
                                    IconName::Eye
                                };
                                if ui
                                    .button("Toggle password")
                                    .icon(icon)
                                    .icon_only()
                                    .small()
                                    .outline()
                                    .tooltip("Show / Hide Password")
                                    .clicked()
                                {
                                    d.show_password = !d.show_password;
                                }
                            });
                        });
                    });

                    ui.switch(
                        &mut d.draft_server.auto_connect,
                        "Connect automatically when selected",
                    );
                    ui.switch(
                        &mut d.draft_server.insecure_tls,
                        "Accept self-signed HTTPS certificates",
                    );

                    ui.column()
                        .w_fill()
                        .p(10)
                        .gap(6)
                        .bordered()
                        .rounded_md()
                        .children(|ui| {
                            ui.row().w_fill().children(|ui| {
                                ui.text("Path Mappings").font_semibold();
                                ui.spacer();
                                if ui
                                    .button("Add Mapping")
                                    .outline()
                                    .small()
                                    .icon(IconName::Plus)
                                    .clicked()
                                {
                                    d.draft_server.path_mappings.push(PathMapping::default());
                                }
                            });
                            ui.text(format!(
                                "Translate remote NAS paths for “{}” (e.g. /downloads → {}).",
                                reveal_label(),
                                example_local_path()
                            ))
                            .text_sm()
                            .muted();

                            let mut remove_mapping: Option<usize> = None;
                            for (idx, mapping) in
                                d.draft_server.path_mappings.iter_mut().enumerate()
                            {
                                ui.key(idx, |ui| {
                                    ui.row().w_fill().gap(6).children(|ui| {
                                        ui.text_input(&mut mapping.remote_prefix)
                                            .placeholder("/remote/downloads");
                                        ui.text("→").muted();
                                        ui.text_input(&mut mapping.local_prefix)
                                            .placeholder(example_local_path());
                                        if ui
                                            .button("Remove mapping")
                                            .icon(IconName::Trash)
                                            .icon_only()
                                            .small()
                                            .ghost()
                                            .tooltip("Remove Path Mapping")
                                            .clicked()
                                        {
                                            remove_mapping = Some(idx);
                                        }
                                    });
                                });
                            }
                            if let Some(idx) = remove_mapping {
                                d.draft_server.path_mappings.remove(idx);
                            }
                        });

                    #[cfg(target_os = "macos")]
                    ui.column()
                        .w_fill()
                        .p(10)
                        .gap(6)
                        .bordered()
                        .rounded_md()
                        .children(|ui| {
                            ui.row().w_fill().children(|ui| {
                                ui.text("SMB Shares (optional)").font_semibold();
                                ui.spacer();
                                if ui
                                    .button("Add Share")
                                    .outline()
                                    .small()
                                    .icon(IconName::Plus)
                                    .clicked()
                                {
                                    d.draft_server.smb_shares.push(SmbShareMapping::default());
                                }
                            });
                            ui.text("Reveal via SMB when the remote path isn't mounted locally. Already-mounted shares are detected automatically; these mappings connect on demand.")
                                .text_sm()
                                .muted();
                            ui.text_input(&mut d.draft_server.smb_host)
                                .placeholder("SMB host (defaults to the server host)");

                            let mut remove_share: Option<usize> = None;
                            for (idx, mapping) in
                                d.draft_server.smb_shares.iter_mut().enumerate()
                            {
                                ui.key(idx, |ui| {
                                    ui.row().w_fill().gap(6).children(|ui| {
                                        ui.text_input(&mut mapping.remote_prefix)
                                            .placeholder("/srv/downloads");
                                        ui.text("→").muted();
                                        ui.text_input(&mut mapping.share)
                                            .placeholder("downloads");
                                        if ui
                                            .button("Remove share")
                                            .icon(IconName::Trash)
                                            .icon_only()
                                            .small()
                                            .ghost()
                                            .tooltip("Remove SMB Share Mapping")
                                            .clicked()
                                        {
                                            remove_share = Some(idx);
                                        }
                                    });
                                });
                            }
                            if let Some(idx) = remove_share {
                                d.draft_server.smb_shares.remove(idx);
                            }
                        });

                    if let Some(res) = &d.test_status {
                        match res {
                            Ok(msg) => {
                                ui.badge(msg).success().icon(IconName::Check);
                            }
                            Err(err) => {
                                ui.badge(err).danger().icon(IconName::Warning);
                            }
                        }
                    }
                });
            });

            ui.row().w_fill().pt(8).gap(8).justify_end().children(|ui| {
                if ui
                    .button("Test Connection")
                    .outline()
                    .icon(IconName::Wifi)
                    .clicked()
                {
                    d.test_status = None;
                    send(cmd_tx, WorkerCmd::TestConnection(d.draft_server.clone()));
                }
                if ui.button("Save").outline().icon(IconName::Save).clicked() {
                    upsert_server(d, settings);
                    save_settings(settings);
                    ui.toast("Connection saved").success();
                }
                if ui
                    .button("Save & Connect")
                    .primary()
                    .icon(IconName::LogIn)
                    .clicked()
                {
                    upsert_server(d, settings);
                    settings.active_server_id = Some(d.draft_server.id.clone());
                    save_settings(settings);
                    send(cmd_tx, WorkerCmd::Connect(d.draft_server.clone()));
                    ui.close_dialog("servers");
                }
            });
        });
}

fn render_add_torrent(
    ui: &mut Ui<'_>,
    d: &mut DialogsState,
    categories: &[String],
    cmd_tx: &Sender<WorkerCmd>,
) {
    ui.dialog("add_torrent")
        .title("Add Torrent")
        .children(|ui| {
            ui.field("Torrent Links").children(|ui| {
                ui.text_input(&mut d.add_params.urls)
                    .multiline(4)
                    .placeholder("magnet:?xt=urn:btih:… or https://… (one per line)");
            });

            ui.row().w_fill().gap(8).children(|ui| {
                if ui
                    .button("Select .torrent File…")
                    .outline()
                    .small()
                    .icon(IconName::FilePlus)
                    .clicked()
                {
                    ui.show_file_dialog(
                        "pick_torrent",
                        FileDialog::open_files().filter("Torrents", &["torrent"]),
                    );
                }
                if !d.add_params.files.is_empty()
                    && ui.button("Clear Files").ghost().small().clicked()
                {
                    d.add_params.files.clear();
                }
            });

            if let Some(paths) = ui.file_dialog_result("pick_torrent") {
                for path in paths.iter().cloned() {
                    if !d.add_params.files.contains(&path) {
                        d.add_params.files.push(path);
                    }
                }
            }

            if !d.add_params.files.is_empty() {
                let names: Vec<String> = d
                    .add_params
                    .files
                    .iter()
                    .map(|p| {
                        p.file_name()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.display().to_string())
                    })
                    .collect();
                ui.text(format!("Attached ({}): {}", names.len(), names.join(", ")))
                    .text_sm()
                    .muted();
            }

            ui.grid_cols(2).w_fill().gap(8).children(|ui| {
                ui.field("Save Path").children(|ui| {
                    ui.text_input(&mut d.add_params.save_path)
                        .placeholder("Server default");
                });
                ui.field("Category").children(|ui| {
                    ui.text_input(&mut d.add_params.category)
                        .placeholder("Uncategorized");
                });
            });

            if !categories.is_empty() {
                ui.flow().w_fill().gap(4).children(|ui| {
                    for cat in categories {
                        if ui.button(cat).outline().small().clicked() {
                            d.add_params.category = cat.clone();
                        }
                    }
                });
            }

            ui.field("Tags").children(|ui| {
                ui.text_input(&mut d.add_params.tags)
                    .placeholder("comma, separated");
            });

            ui.column().gap(4).children(|ui| {
                ui.checkbox(
                    &mut d.add_params.stopped,
                    "Add stopped (do not start automatically)",
                );
                ui.checkbox(&mut d.add_params.auto_tmm, "Automatic Torrent Management");
                ui.checkbox(&mut d.add_params.sequential, "Download in sequential order");
                ui.checkbox(
                    &mut d.add_params.first_last_piece,
                    "Download first and last pieces first",
                );
                ui.checkbox(&mut d.add_params.skip_checking, "Skip hash check");
            });

            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    ui.close_dialog("add_torrent");
                }
                if ui
                    .button("Add Torrent")
                    .primary()
                    .icon(IconName::Download)
                    .clicked()
                {
                    send(cmd_tx, WorkerCmd::AddTorrent(d.add_params.clone()));
                    ui.close_dialog("add_torrent");
                }
            });
        });
}

fn render_delete_torrent(ui: &mut Ui<'_>, d: &mut DialogsState, cmd_tx: &Sender<WorkerCmd>) {
    ui.dialog("delete_torrent")
        .title("Remove Torrent")
        .children(|ui| {
            let count = d.target_hashes.len();
            ui.text(if count <= 1 {
                "How would you like to remove the selected torrent?".to_string()
            } else {
                format!("How would you like to remove {count} selected torrents?")
            });
            ui.text("Deleting files permanently removes downloaded data on the server.")
                .text_sm()
                .muted();

            ui.row().w_fill().pt(8).justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    ui.close_dialog("delete_torrent");
                }
                if ui.button("Remove from List").primary().clicked() {
                    send(cmd_tx, WorkerCmd::Delete(d.target_hashes.clone(), false));
                    d.target_hashes.clear();
                    ui.close_dialog("delete_torrent");
                }
                if ui
                    .button("Remove & Delete Files")
                    .danger()
                    .icon(IconName::Trash)
                    .clicked()
                {
                    send(cmd_tx, WorkerCmd::Delete(d.target_hashes.clone(), true));
                    d.target_hashes.clear();
                    ui.close_dialog("delete_torrent");
                }
            });
        });
}

fn render_rename_torrent(ui: &mut Ui<'_>, d: &mut DialogsState, cmd_tx: &Sender<WorkerCmd>) {
    ui.dialog("rename_torrent")
        .title("Rename Torrent")
        .children(|ui| {
            ui.field("Torrent Name").children(|ui| {
                ui.text_input(&mut d.rename_value).autofocus();
            });
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    ui.close_dialog("rename_torrent");
                }
                if ui.button("Rename").primary().clicked() {
                    send(
                        cmd_tx,
                        WorkerCmd::RenameTorrent(
                            d.rename_hash.clone(),
                            d.rename_value.trim().to_string(),
                        ),
                    );
                    ui.close_dialog("rename_torrent");
                }
            });
        });
}

fn render_set_location(ui: &mut Ui<'_>, d: &mut DialogsState, cmd_tx: &Sender<WorkerCmd>) {
    ui.dialog("set_location")
        .title("Set Save Location")
        .children(|ui| {
            ui.field("Destination Path").children(|ui| {
                ui.text_input(&mut d.location_value)
                    .placeholder("/downloads/complete")
                    .autofocus();
            });
            ui.text("This path is on the qBittorrent server, not this computer.")
                .text_sm()
                .muted();
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    d.target_hashes.clear();
                    ui.close_dialog("set_location");
                }
                if ui.button("Move Data").primary().clicked() {
                    send(
                        cmd_tx,
                        WorkerCmd::SetLocation(
                            d.target_hashes.clone(),
                            d.location_value.trim().to_string(),
                        ),
                    );
                    d.target_hashes.clear();
                    ui.close_dialog("set_location");
                }
            });
        });
}

fn render_new_category(ui: &mut Ui<'_>, d: &mut DialogsState, cmd_tx: &Sender<WorkerCmd>) {
    ui.dialog("new_category")
        .title("New Category")
        .children(|ui| {
            ui.field("Category Name").children(|ui| {
                ui.text_input(&mut d.category_name)
                    .placeholder("cinephage-movies")
                    .autofocus();
            });
            ui.field("Save Path").children(|ui| {
                ui.text_input(&mut d.category_save_path)
                    .placeholder("Leave empty for default");
            });
            ui.text("Optional save path on the qBittorrent server.")
                .text_sm()
                .muted();
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    d.target_hashes.clear();
                    ui.close_dialog("new_category");
                }
                if ui.button("Create").primary().clicked() && !d.category_name.trim().is_empty() {
                    let name = d.category_name.trim().to_string();
                    send(
                        cmd_tx,
                        WorkerCmd::CreateCategory(
                            name.clone(),
                            d.category_save_path.trim().to_string(),
                        ),
                    );
                    if !d.target_hashes.is_empty() {
                        send(
                            cmd_tx,
                            WorkerCmd::SetCategory(d.target_hashes.clone(), name),
                        );
                    }
                    d.target_hashes.clear();
                    ui.close_dialog("new_category");
                }
            });
        });
}

fn render_new_tag(ui: &mut Ui<'_>, d: &mut DialogsState, cmd_tx: &Sender<WorkerCmd>) {
    ui.dialog("new_tag")
        .title("Add / Create Tag")
        .children(|ui| {
            ui.field("Tag(s)").children(|ui| {
                ui.text_input(&mut d.tag_value)
                    .placeholder("4k, remux")
                    .autofocus();
            });
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    d.target_hashes.clear();
                    ui.close_dialog("new_tag");
                }
                if ui.button("Save Tag").primary().clicked() && !d.tag_value.trim().is_empty() {
                    let tags = d.tag_value.trim().to_string();
                    send(cmd_tx, WorkerCmd::CreateTags(tags.clone()));
                    if !d.target_hashes.is_empty() {
                        send(cmd_tx, WorkerCmd::AddTags(d.target_hashes.clone(), tags));
                    }
                    d.target_hashes.clear();
                    ui.close_dialog("new_tag");
                }
            });
        });
}

fn render_speed_limits(ui: &mut Ui<'_>, d: &mut DialogsState, cmd_tx: &Sender<WorkerCmd>) {
    ui.dialog("speed_limits")
        .title("Global Rate Limits")
        .children(|ui| {
            ui.text("Set to 0 KiB/s for unlimited transfer speed.")
                .text_sm()
                .muted();
            ui.field("Global Download Limit (KiB/s)").children(|ui| {
                ui.number_input(&mut d.dl_limit_kib, 0..=10_000_000u64)
                    .step(250);
            });
            ui.field("Global Upload Limit (KiB/s)").children(|ui| {
                ui.number_input(&mut d.up_limit_kib, 0..=10_000_000u64)
                    .step(250);
            });
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("Cancel").outline().clicked() {
                    ui.close_dialog("speed_limits");
                }
                if ui.button("Apply Limits").primary().clicked() {
                    send(
                        cmd_tx,
                        WorkerCmd::SetGlobalLimits(d.dl_limit_kib * 1024, d.up_limit_kib * 1024),
                    );
                    ui.close_dialog("speed_limits");
                }
            });
        });
}
