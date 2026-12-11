mod api;
mod dialogs;
mod filters;
mod inspector;
mod models;
mod open_events;
mod reveal;
mod worker;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use cpui::{Align, App, FileDialog, IconName, Keymap, Options, Sort, TableColumn, Ui};

use crate::dialogs::{DialogsState, render_dialogs};
use crate::filters::{CategoryFilter, StatusFilter, TagFilter, TrackerFilter, filter_and_sort};
use crate::inspector::{InspectorState, render_inspector};
use crate::models::{
    AddTorrentParams, MainDataResponse, SavedSettings, ServerConfig, TorrentInfo, format_bytes, format_count,
    format_eta, format_speed, format_timestamp, friendly_state, load_settings, save_settings,
    tracker_host,
};
use crate::reveal::{reveal_label, reveal_torrent};
use crate::worker::{WorkerCmd, WorkerEvent, spawn_worker};

cpui::actions! {
    enum Cmd {
        AddTorrent = "add_torrent",
        AddFile = "add_file",
        StartSelected = "start_selected",
        StopSelected = "stop_selected",
        DeleteSelected = "delete_selected",
        Refresh = "refresh",
        ManageServers = "manage_servers",
        ToggleInspector = "toggle_inspector",
    }
}

struct QbitApp {
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvent>,
    waker_sent: bool,

    settings: SavedSettings,
    dialogs: DialogsState,
    inspector: InspectorState,

    connected: bool,
    server_version: String,
    status_note: String,
    poll_error: Option<String>,

    torrents: Vec<TorrentInfo>,
    maindata: MainDataResponse,

    status_filter: StatusFilter,
    category_filter: CategoryFilter,
    tag_filter: TagFilter,
    tracker_filter: TrackerFilter,
    search_query: String,

    table_sort: Option<Sort>,
    selected_hashes: BTreeSet<String>,
    primary_hash: Option<String>,
    main_split_top: f32,
    /// Magnet link / .torrent file passed at launch (e.g. opened via a
    /// `magnet:` URL or a `.torrent` file); pre-fills the Add dialog.
    pending_add: Option<AddTorrentParams>,
}

/// Collect magnet links and existing `.torrent` paths from the launch
/// arguments so the app can offer to add them on startup.
fn pending_add_from_args() -> Option<AddTorrentParams> {
    let mut params = AddTorrentParams::default();
    for arg in std::env::args_os().skip(1) {
        open_events::append(&mut params, arg);
    }
    (!params.urls.is_empty() || !params.files.is_empty()).then_some(params)
}

/// Platform-appropriate modifier prefix for shortcut tooltips (`⌘` on macOS,
/// `Ctrl+` elsewhere), matching the `mod-` keymap bindings.
fn mod_key() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "⌘"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+"
    }
}

/// Platform-appropriate label for the key bound to removing the selection.
fn delete_key() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "⌫"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Backspace"
    }
}

impl QbitApp {
    fn new(cmd_tx: Sender<WorkerCmd>, evt_rx: Receiver<WorkerEvent>) -> Self {
        let settings = load_settings();
        let mut status_note = "Select or add a server to connect".to_string();

        let initial_srv = settings
            .active_server_id
            .as_deref()
            .and_then(|id| settings.servers.iter().find(|s| s.id == id))
            .or_else(|| settings.servers.first())
            .cloned();

        if let Some(srv) = initial_srv
            && srv.auto_connect
            && !srv.url.trim().is_empty()
        {
            status_note = format!("Connecting to {}…", srv.display_name());
            let _ = cmd_tx.send(WorkerCmd::Connect(srv));
        }

        Self {
            cmd_tx,
            evt_rx,
            waker_sent: false,
            settings,
            dialogs: DialogsState::default(),
            inspector: InspectorState::default(),
            connected: false,
            server_version: String::new(),
            status_note,
            poll_error: None,
            torrents: Vec::new(),
            maindata: MainDataResponse::default(),
            status_filter: StatusFilter::All,
            category_filter: CategoryFilter::All,
            tag_filter: TagFilter::All,
            tracker_filter: TrackerFilter::All,
            search_query: String::new(),
            table_sort: Some(Sort::descending(11)),
            selected_hashes: BTreeSet::new(),
            primary_hash: None,
            main_split_top: 430.0,
            pending_add: pending_add_from_args(),
        }
    }

    fn send(&self, cmd: WorkerCmd) {
        let _ = self.cmd_tx.send(cmd);
    }

    fn active_server(&self) -> Option<&ServerConfig> {
        let active_id = self.settings.active_server_id.as_deref();
        active_id
            .and_then(|id| self.settings.servers.iter().find(|s| s.id == id))
            .or_else(|| self.settings.servers.first())
    }

    fn all_categories(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for cat in self.maindata.categories.keys() {
            map.insert(cat.clone(), 0);
        }
        for t in &self.torrents {
            if !t.category.trim().is_empty() {
                *map.entry(t.category.clone()).or_insert(0) += 1;
            }
        }
        map
    }

    fn all_tags(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for tag in &self.maindata.tags {
            if !tag.trim().is_empty() {
                map.insert(tag.trim().to_string(), 0);
            }
        }
        for t in &self.torrents {
            for tag in t.tags.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                *map.entry(tag.to_string()).or_insert(0) += 1;
            }
        }
        map
    }

    fn all_trackers(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for t in &self.torrents {
            let host = tracker_host(&t.tracker);
            if !host.is_empty() {
                *map.entry(host).or_insert(0) += 1;
            }
        }
        map
    }

    fn selected_vec(&self) -> Vec<String> {
        self.selected_hashes.iter().cloned().collect()
    }

    fn reveal_in_finder(&mut self, t: &TorrentInfo, ui: &mut Ui<'_>) {
        let srv = self.active_server().cloned();
        reveal_torrent(&t.save_path, &t.name, srv.as_ref(), ui);
    }

    fn drain_events(&mut self, ui: &mut Ui<'_>) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::Connected {
                    server_id,
                    server_name,
                    version,
                } => {
                    self.connected = true;
                    self.poll_error = None;
                    self.server_version = version.clone();
                    self.status_note = format!("{server_name} ({version})");
                    if !server_id.is_empty() {
                        self.settings.active_server_id = Some(server_id);
                        save_settings(&self.settings);
                    }
                    ui.toast(format!("Connected to {server_name}")).success();
                }
                WorkerEvent::Disconnected(reason) => {
                    self.connected = false;
                    self.poll_error = None;
                    self.server_version.clear();
                    self.status_note = reason.clone();
                    if reason != "Disconnected" {
                        ui.toast(reason).danger();
                    }
                }
                WorkerEvent::PollError(reason) => {
                    if self.poll_error.as_ref() != Some(&reason) {
                        ui.toast(reason.clone()).danger();
                    }
                    self.poll_error = Some(reason);
                }
                WorkerEvent::TestResult(res) => {
                    self.dialogs.test_status = Some(res);
                }
                WorkerEvent::Snapshot { torrents, maindata } => {
                    self.connected = true;
                    self.poll_error = None;
                    self.torrents = torrents;
                    self.maindata = maindata;
                }
                WorkerEvent::Details {
                    hash,
                    properties,
                    piece_states,
                    trackers,
                    peers,
                    webseeds,
                    files,
                } => {
                    if self.primary_hash.as_deref() == Some(hash.as_str()) {
                        self.inspector.hash = Some(hash);
                        self.inspector.props = Some(properties);
                        self.inspector.piece_states = piece_states;
                        self.inspector.trackers = trackers;
                        self.inspector.peers = peers;
                        self.inspector.webseeds = webseeds;
                        self.inspector.files = files;
                    }
                }
                WorkerEvent::ToastOk(msg) => {
                    ui.toast(msg).success();
                }
                WorkerEvent::ToastErr(err) => {
                    ui.toast(err).danger();
                }
            }
        }
    }

    fn handle_shortcuts_and_drops(&mut self, ui: &mut Ui<'_>) {
        let has_sel = !self.selected_hashes.is_empty();
        ui.set_action_enabled(Cmd::StartSelected, self.connected && has_sel);
        ui.set_action_enabled(Cmd::StopSelected, self.connected && has_sel);
        ui.set_action_enabled(Cmd::DeleteSelected, self.connected && has_sel);
        ui.set_action_enabled(Cmd::AddTorrent, self.connected);
        ui.set_action_enabled(Cmd::AddFile, self.connected);
        ui.set_action_enabled(Cmd::Refresh, self.connected);

        if ui.action(Cmd::AddTorrent) {
            self.dialogs.open_add_torrent(ui, Vec::new());
        }
        if ui.action(Cmd::AddFile) {
            ui.show_file_dialog(
                "toolbar_torrent",
                FileDialog::open_files().filter("Torrents", &["torrent"]),
            );
        }
        if ui.action(Cmd::StartSelected) {
            self.send(WorkerCmd::Start(self.selected_vec()));
        }
        if ui.action(Cmd::StopSelected) {
            self.send(WorkerCmd::Stop(self.selected_vec()));
        }
        if ui.action(Cmd::DeleteSelected) {
            self.dialogs.target_hashes = self.selected_vec();
            ui.open_dialog("delete_torrent");
        }
        if ui.action(Cmd::Refresh) {
            self.send(WorkerCmd::Refresh);
        }
        if ui.action(Cmd::ManageServers) {
            self.dialogs.open_server_manager(ui, &self.settings);
        }
        if ui.action(Cmd::ToggleInspector) {
            self.settings.show_inspector = !self.settings.show_inspector;
            save_settings(&self.settings);
        }

        if let Some(paths) = ui.file_dialog_result("toolbar_torrent") {
            let files: Vec<PathBuf> = paths.to_vec();
            if !files.is_empty() {
                self.dialogs.open_add_torrent(ui, files);
            }
        }

        let dropped = ui.dropped_files();
        if !dropped.is_empty() {
            let torrent_files: Vec<PathBuf> = dropped
                .iter()
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
                })
                .cloned()
                .collect();
            if !torrent_files.is_empty() {
                self.dialogs.open_add_torrent(ui, torrent_files);
            }
        }

        let active_dl = self
            .torrents
            .iter()
            .filter(|t| StatusFilter::Downloading.matches(t) && !StatusFilter::Stopped.matches(t))
            .count();
        if active_dl > 0 {
            ui.set_badge(active_dl as u32);
        } else {
            ui.clear_badge();
        }
    }

    fn render_toolbar(&mut self, ui: &mut Ui<'_>) {
        let bar = ui.title_bar_insets();
        let has_sel = !self.selected_hashes.is_empty();

        ui.row()
            .w_fill()
            .min_h(bar.height.max(46.0))
            .pl(bar.left.max(12.0))
            .pr(bar.right.max(12.0))
            .py(6)
            .gap(6)
            .bg_surface()
            .drag_window()
            .children(|ui| {
                let srv_title = match self.active_server() {
                    Some(s) => {
                        let dot = if self.connected { "●" } else { "○" };
                        format!("{dot} {}", s.display_name())
                    }
                    None => "Connect Server…".to_string(),
                };
                let srv_btn = ui
                    .button(srv_title)
                    .outline()
                    .small()
                    .icon(IconName::Server)
                    .response();

                ui.dropdown_menu(&srv_btn).children(|ui| {
                    ui.menu_label("Saved Connections");
                    let mut switch_target: Option<ServerConfig> = None;
                    for srv in &self.settings.servers {
                        let is_curr =
                            self.settings.active_server_id.as_deref() == Some(srv.id.as_str());
                        let label = if is_curr && self.connected {
                            format!("✓ {}", srv.display_name())
                        } else {
                            srv.display_name()
                        };
                        if ui.menu_item(label).clicked() {
                            switch_target = Some(srv.clone());
                        }
                    }
                    if let Some(srv) = switch_target {
                        self.settings.active_server_id = Some(srv.id.clone());
                        save_settings(&self.settings);
                        self.torrents.clear();
                        self.selected_hashes.clear();
                        self.primary_hash = None;
                        self.status_note = format!("Connecting to {}…", srv.display_name());
                        self.send(WorkerCmd::Connect(srv));
                    }

                    ui.menu_separator();
                    if let Some(srv) = self.active_server().cloned()
                        && ui.menu_item("Reconnect").clicked()
                    {
                        self.send(WorkerCmd::Connect(srv));
                    }
                    if self.connected && ui.menu_item("Disconnect").clicked() {
                        self.send(WorkerCmd::Disconnect);
                    }
                    if ui.menu_item("Manage Connections…").clicked() {
                        self.dialogs.open_server_manager(ui, &self.settings);
                    }
                });

                if ui
                    .button("Add Link")
                    .primary()
                    .small()
                    .icon(IconName::Plus)
                    .disabled(!self.connected)
                    .tooltip(format!("Add Magnet or URL ({}N)", mod_key()))
                    .clicked()
                {
                    self.dialogs.open_add_torrent(ui, Vec::new());
                }

                if ui
                    .button("Add File")
                    .outline()
                    .small()
                    .icon(IconName::FilePlus)
                    .disabled(!self.connected)
                    .tooltip(format!("Add .torrent File ({}O)", mod_key()))
                    .clicked()
                {
                    ui.show_file_dialog(
                        "toolbar_torrent",
                        FileDialog::open_files().filter("Torrents", &["torrent"]),
                    );
                }

                if ui
                    .button("Start")
                    .outline()
                    .small()
                    .icon(IconName::Play)
                    .disabled(!self.connected || !has_sel)
                    .clicked()
                {
                    self.send(WorkerCmd::Start(self.selected_vec()));
                }

                if ui
                    .button("Stop")
                    .outline()
                    .small()
                    .icon(IconName::Stop)
                    .disabled(!self.connected || !has_sel)
                    .clicked()
                {
                    self.send(WorkerCmd::Stop(self.selected_vec()));
                }

                if ui
                    .button("Remove")
                    .danger()
                    .small()
                    .icon(IconName::Trash)
                    .disabled(!self.connected || !has_sel)
                    .tooltip(format!("Remove Selected ({})", delete_key()))
                    .clicked()
                {
                    self.dialogs.target_hashes = self.selected_vec();
                    ui.open_dialog("delete_torrent");
                }

                let more_btn = ui
                    .button("Actions")
                    .outline()
                    .small()
                    .icon(IconName::More)
                    .disabled(!self.connected || !has_sel)
                    .response();
                self.render_actions_menu_items_dropdown(ui, &more_btn);

                ui.spacer();

                ui.text_input(&mut self.search_query)
                    .placeholder("Filter torrents…")
                    .w(210);

                if ui
                    .button("Refresh")
                    .icon(IconName::Refresh)
                    .icon_only()
                    .small()
                    .ghost()
                    .disabled(!self.connected)
                    .tooltip(format!("Refresh Now ({}R)", mod_key()))
                    .clicked()
                {
                    self.send(WorkerCmd::Refresh);
                }

                if ui
                    .button("Toggle Inspector")
                    .icon(IconName::PanelBottom)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(format!("Show / Hide Inspector ({}I)", mod_key()))
                    .clicked()
                {
                    self.settings.show_inspector = !self.settings.show_inspector;
                    save_settings(&self.settings);
                }

                if ui
                    .button("Connections")
                    .icon(IconName::Settings)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(format!("Manage Server Connections ({},)", mod_key()))
                    .clicked()
                {
                    self.dialogs.open_server_manager(ui, &self.settings);
                }
            });
    }

    fn render_actions_menu_items_dropdown(&mut self, ui: &mut Ui<'_>, trigger: &cpui::Response) {
        let hashes = self.selected_vec();
        let first_torrent = self
            .primary_hash
            .as_deref()
            .and_then(|h| self.torrents.iter().find(|t| t.hash == h))
            .cloned();

        ui.dropdown_menu(trigger).children(|ui| {
            self.populate_torrent_menu(ui, &hashes, first_torrent.as_ref());
        });
    }

    fn populate_torrent_menu(
        &mut self,
        ui: &mut Ui<'_>,
        hashes: &[String],
        primary: Option<&TorrentInfo>,
    ) {
        if ui.menu_item("Start").clicked() {
            self.send(WorkerCmd::Start(hashes.to_vec()));
        }
        if ui.menu_item("Stop").clicked() {
            self.send(WorkerCmd::Stop(hashes.to_vec()));
        }
        if ui.menu_item("Force Start").clicked() {
            self.send(WorkerCmd::ForceStart(hashes.to_vec(), true));
        }
        if ui.menu_item("Disable Force Start").clicked() {
            self.send(WorkerCmd::ForceStart(hashes.to_vec(), false));
        }

        ui.menu_separator();

        let categories: Vec<String> = self.all_categories().into_keys().collect();
        ui.submenu("Category").children(|ui| {
            if ui.menu_item("Uncategorized").clicked() {
                self.send(WorkerCmd::SetCategory(hashes.to_vec(), String::new()));
            }
            for cat in &categories {
                if ui.menu_item(cat).clicked() {
                    self.send(WorkerCmd::SetCategory(hashes.to_vec(), cat.clone()));
                }
            }
            ui.menu_separator();
            if ui.menu_item("New Category…").clicked() {
                self.dialogs.target_hashes = hashes.to_vec();
                self.dialogs.category_name.clear();
                self.dialogs.category_save_path.clear();
                ui.open_dialog("new_category");
            }
        });

        let tags: Vec<String> = self.all_tags().into_keys().collect();
        ui.submenu("Tags").children(|ui| {
            for tag in &tags {
                if ui.menu_item(format!("Add “{tag}”")).clicked() {
                    self.send(WorkerCmd::AddTags(hashes.to_vec(), tag.clone()));
                }
            }
            if !tags.is_empty() {
                ui.menu_separator();
                for tag in &tags {
                    if ui.menu_item(format!("Remove “{tag}”")).clicked() {
                        self.send(WorkerCmd::RemoveTags(hashes.to_vec(), tag.clone()));
                    }
                }
                ui.menu_separator();
            }
            if ui.menu_item("Add / Create Tag…").clicked() {
                self.dialogs.target_hashes = hashes.to_vec();
                self.dialogs.tag_value.clear();
                ui.open_dialog("new_tag");
            }
        });

        ui.submenu("Torrent Options").children(|ui| {
            let auto_tmm = primary.is_some_and(|t| t.auto_tmm);
            let super_seed = primary.is_some_and(|t| t.super_seeding);
            if ui
                .menu_item(if auto_tmm {
                    "✓ Automatic Torrent Management"
                } else {
                    "Automatic Torrent Management"
                })
                .clicked()
            {
                self.send(WorkerCmd::AutoTmm(hashes.to_vec(), !auto_tmm));
            }
            if ui.menu_item("Toggle Sequential Download").clicked() {
                self.send(WorkerCmd::ToggleSequential(hashes.to_vec()));
            }
            if ui.menu_item("Toggle First/Last Piece Priority").clicked() {
                self.send(WorkerCmd::ToggleFirstLastPiece(hashes.to_vec()));
            }
            if ui
                .menu_item(if super_seed {
                    "✓ Super Seeding"
                } else {
                    "Super Seeding"
                })
                .clicked()
            {
                self.send(WorkerCmd::SuperSeeding(hashes.to_vec(), !super_seed));
            }
        });

        if let Some(t) = primary {
            if ui.menu_item("Rename…").clicked() {
                self.dialogs.rename_hash = t.hash.clone();
                self.dialogs.rename_value = t.name.clone();
                ui.open_dialog("rename_torrent");
            }
            if ui.menu_item("Set Location…").clicked() {
                self.dialogs.target_hashes = hashes.to_vec();
                self.dialogs.location_value = t.save_path.clone();
                ui.open_dialog("set_location");
            }

            ui.submenu("Copy").children(|ui| {
                if ui.menu_item("Name").clicked() {
                    ui.copy_text(&t.name);
                    ui.toast("Copied name").success();
                }
                if ui.menu_item("Info Hash").clicked() {
                    ui.copy_text(&t.hash);
                    ui.toast("Copied info hash").success();
                }
                if ui.menu_item("Magnet Link").clicked() {
                    let m = if !t.magnet_uri.is_empty() {
                        t.magnet_uri.clone()
                    } else {
                        format!("magnet:?xt=urn:btih:{}", t.hash)
                    };
                    ui.copy_text(&m);
                    ui.toast("Copied magnet link").success();
                }
                if ui.menu_item("Save Path").clicked() {
                    ui.copy_text(&t.save_path);
                    ui.toast("Copied save path").success();
                }
            });

            if ui.menu_item(reveal_label()).clicked() {
                self.reveal_in_finder(t, ui);
            }
        }

        ui.menu_separator();
        if ui.menu_item("Force Recheck").clicked() {
            self.send(WorkerCmd::Recheck(hashes.to_vec()));
        }
        if ui.menu_item("Force Reannounce").clicked() {
            self.send(WorkerCmd::Reannounce(hashes.to_vec()));
        }
        ui.menu_separator();
        if ui.menu_item("Remove…").clicked() {
            self.dialogs.target_hashes = hashes.to_vec();
            ui.open_dialog("delete_torrent");
        }
    }

    fn render_sidebar(&mut self, ui: &mut Ui<'_>) {
        let categories = self.all_categories();
        let tags = self.all_tags();
        let trackers = self.all_trackers();
        let total = self.torrents.len();
        let uncat_count = self
            .torrents
            .iter()
            .filter(|t| CategoryFilter::Uncategorized.matches(t))
            .count();
        let untagged_count = self
            .torrents
            .iter()
            .filter(|t| TagFilter::Untagged.matches(t))
            .count();
        let trackerless_count = self
            .torrents
            .iter()
            .filter(|t| TrackerFilter::Trackerless.matches(t))
            .count();

        ui.scroll().fill().p(8).gap(2).bg_muted().children(|ui| {
            ui.sidebar_label("STATUS");
            for &f in StatusFilter::ALL {
                let count = self.torrents.iter().filter(|t| f.matches(t)).count();
                ui.sidebar_item(&mut self.status_filter, f, f.label())
                    .icon(f.icon())
                    .badge(count);
            }

            ui.row().w_fill().px(8).pt(10).pb(2).children(|ui| {
                ui.text("CATEGORIES").text_sm().muted().font_bold();
                ui.spacer();
                if ui
                    .button("New Category")
                    .icon(IconName::Plus)
                    .icon_only()
                    .small()
                    .ghost()
                    .disabled(!self.connected)
                    .tooltip("New Category")
                    .clicked()
                {
                    self.dialogs.target_hashes.clear();
                    self.dialogs.category_name.clear();
                    self.dialogs.category_save_path.clear();
                    ui.open_dialog("new_category");
                }
            });
            ui.sidebar_item(&mut self.category_filter, CategoryFilter::All, "All")
                .icon(IconName::Folders)
                .badge(total);
            ui.sidebar_item(
                &mut self.category_filter,
                CategoryFilter::Uncategorized,
                "Uncategorized",
            )
            .icon(IconName::Folder)
            .badge(uncat_count);
            for (cat, count) in categories {
                ui.sidebar_item(
                    &mut self.category_filter,
                    CategoryFilter::Named(cat.clone()),
                    &cat,
                )
                .icon(IconName::FolderOpen)
                .badge(count);
            }

            ui.row().w_fill().px(8).pt(10).pb(2).children(|ui| {
                ui.text("TAGS").text_sm().muted().font_bold();
                ui.spacer();
                if ui
                    .button("New Tag")
                    .icon(IconName::Plus)
                    .icon_only()
                    .small()
                    .ghost()
                    .disabled(!self.connected)
                    .tooltip("New Tag")
                    .clicked()
                {
                    self.dialogs.target_hashes.clear();
                    self.dialogs.tag_value.clear();
                    ui.open_dialog("new_tag");
                }
            });
            ui.sidebar_item(&mut self.tag_filter, TagFilter::All, "All")
                .icon(IconName::Tag)
                .badge(total);
            ui.sidebar_item(&mut self.tag_filter, TagFilter::Untagged, "Untagged")
                .icon(IconName::Tag)
                .badge(untagged_count);
            for (tag, count) in tags {
                ui.sidebar_item(&mut self.tag_filter, TagFilter::Named(tag.clone()), &tag)
                    .icon(IconName::Tag)
                    .badge(count);
            }

            ui.sidebar_label("TRACKERS");
            ui.sidebar_item(&mut self.tracker_filter, TrackerFilter::All, "All")
                .icon(IconName::Globe)
                .badge(total);
            if trackerless_count > 0 {
                ui.sidebar_item(
                    &mut self.tracker_filter,
                    TrackerFilter::Trackerless,
                    "Trackerless",
                )
                .icon(IconName::Unlink)
                .badge(trackerless_count);
            }
            for (host, count) in trackers {
                ui.sidebar_item(
                    &mut self.tracker_filter,
                    TrackerFilter::Host(host.clone()),
                    &host,
                )
                .icon(IconName::Globe)
                .badge(count);
            }
        });
    }

    fn render_torrent_table(&mut self, ui: &mut Ui<'_>) {
        if !self.connected && self.torrents.is_empty() {
            ui.column().fill().center().gap(12).children(|ui| {
                ui.empty("Not Connected to qBittorrent")
                    .description(&self.status_note);
                ui.row().gap(8).children(|ui| {
                    if let Some(srv) = self.active_server().cloned()
                        && ui
                            .button(format!("Connect to {}", srv.display_name()))
                            .primary()
                            .icon(IconName::LogIn)
                            .clicked()
                    {
                        self.status_note = format!("Connecting to {}…", srv.display_name());
                        self.send(WorkerCmd::Connect(srv));
                    }
                    if ui
                        .button("Manage Connections…")
                        .outline()
                        .icon(IconName::Server)
                        .clicked()
                    {
                        self.dialogs.open_server_manager(ui, &self.settings);
                    }
                });
            });
            return;
        }

        let rows: Vec<TorrentInfo> = filter_and_sort(
            &self.torrents,
            self.status_filter,
            &self.category_filter,
            &self.tag_filter,
            &self.tracker_filter,
            &self.search_query,
            self.table_sort,
        )
        .into_iter()
        .cloned()
        .collect();

        ui.row()
            .w_fill()
            .px(16)
            .py(9)
            .gap(8)
            .bg_surface()
            .children(|ui| {
                ui.icon(self.status_filter.icon());
                ui.heading(if self.status_filter == StatusFilter::All {
                    "All transfers"
                } else {
                    self.status_filter.label()
                });
                ui.badge(rows.len().to_string());
            });

        let columns = [
            TableColumn::new("Name").w(310).resizable().sortable(),
            TableColumn::new("Size")
                .w(88)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("Progress").w(136).resizable().sortable(),
            TableColumn::new("Status").w(122).resizable().sortable(),
            TableColumn::new("Seeds")
                .w(80)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("Peers")
                .w(80)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("Down Speed")
                .w(98)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("Up Speed")
                .w(98)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("ETA")
                .w(80)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("Ratio")
                .w(68)
                .align(Align::End)
                .resizable()
                .sortable(),
            TableColumn::new("Category").w(110).resizable().sortable(),
            TableColumn::new("Added On").w_fill().sortable(),
        ];

        let mut row_indices: BTreeSet<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, t)| self.selected_hashes.contains(&t.hash))
            .map(|(i, _)| i)
            .collect();

        let table_resp = ui
            .table(&columns, rows.len())
            .selection(&mut row_indices)
            .sort(&mut self.table_sort)
            .column_widths(&mut self.settings.column_widths)
            .row_height(35)
            .h_fill()
            .show(|row, i| {
                let t = &rows[i];
                row.cell(|ui| {
                    ui.row().w_fill().gap(6).children(|ui| {
                        let icon = state_icon(&t.state);
                        ui.icon(icon);
                        ui.text(&t.name).text_sm().font_medium().truncate();
                    });
                });
                row.text(format_bytes(t.size)).text_sm().mono();
                row.cell(|ui| {
                    let p = t.progress.clamp(0.0, 1.0);
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.progress(p).w(68);
                        ui.text(format!("{:.0}%", p * 100.0)).text_sm().mono();
                    });
                });
                row.cell(|ui| {
                    render_state_badge(ui, &t.state);
                });
                row.text(format!("{} ({})", format_count(t.num_seeds), format_count(t.num_complete)))
                    .text_sm()
                    .mono();
                row.text(format!("{} ({})", format_count(t.num_leechs), format_count(t.num_incomplete)))
                    .text_sm()
                    .mono();
                if t.dlspeed > 0 {
                    row.text(format_speed(t.dlspeed))
                        .text_sm()
                        .mono()
                        .font_semibold();
                } else {
                    row.text("0 B/s").text_sm().mono().muted();
                }
                if t.upspeed > 0 {
                    row.text(format_speed(t.upspeed))
                        .text_sm()
                        .mono()
                        .font_semibold();
                } else {
                    row.text("0 B/s").text_sm().mono().muted();
                }
                row.text(format_eta(t.eta)).text_sm().mono();
                row.text(format!("{:.2}", t.ratio)).text_sm().mono();
                if t.category.is_empty() {
                    row.text("—").text_sm().muted();
                } else {
                    row.text(&t.category).text_sm();
                }
                row.text(format_timestamp(t.added_on))
                    .text_sm()
                    .mono()
                    .muted();
            });

        if table_resp.changed() {
            self.selected_hashes = row_indices
                .iter()
                .filter_map(|&idx| rows.get(idx).map(|t| t.hash.clone()))
                .collect();
            let new_primary = row_indices
                .iter()
                .next()
                .and_then(|&idx| rows.get(idx).map(|t| t.hash.clone()));
            if new_primary != self.primary_hash {
                self.primary_hash = new_primary.clone();
                if new_primary.is_none() {
                    self.inspector.props = None;
                    self.inspector.piece_states.clear();
                    self.inspector.trackers.clear();
                    self.inspector.peers.clear();
                    self.inspector.webseeds.clear();
                    self.inspector.files.clear();
                }
                self.send(WorkerCmd::SelectHash(new_primary));
            }
        }

        let resp = table_resp.response();
        if resp.secondary_clicked()
            && let Some(hovered_idx) = table_resp.hovered()
            && let Some(t) = rows.get(hovered_idx)
            && !self.selected_hashes.contains(&t.hash)
        {
            self.selected_hashes.clear();
            self.selected_hashes.insert(t.hash.clone());
            self.primary_hash = Some(t.hash.clone());
            self.send(WorkerCmd::SelectHash(Some(t.hash.clone())));
        }

        if let Some(idx) = table_resp.activated()
            && let Some(t) = rows.get(idx)
        {
            self.reveal_in_finder(t, ui);
        }

        let hashes = self.selected_vec();
        if !hashes.is_empty() {
            let primary = self
                .primary_hash
                .as_deref()
                .and_then(|h| self.torrents.iter().find(|t| t.hash == h))
                .cloned();
            ui.context_menu(&resp).children(|ui| {
                self.populate_torrent_menu(ui, &hashes, primary.as_ref());
            });
        }
    }

    fn render_status_bar(&mut self, ui: &mut Ui<'_>) {
        let st = self.maindata.server_state.clone();
        ui.row()
            .w_fill()
            .px(12)
            .py(5)
            .gap(14)
            .bg_surface()
            .bordered()
            .children(|ui| {
                if !self.connected {
                    ui.badge("Disconnected").danger().icon(IconName::WifiOff);
                } else if let Some(error) = &self.poll_error {
                    ui.badge("Refresh failed").warning().icon(IconName::Alert);
                    ui.text(error).text_sm().muted().truncate();
                } else if st.connection_status == "firewalled" {
                    ui.badge("Firewalled").warning().icon(IconName::Alert);
                } else {
                    let lbl = if self.server_version.is_empty() {
                        "Connected".to_string()
                    } else {
                        format!("Connected · {}", self.server_version)
                    };
                    ui.badge(lbl).success().icon(IconName::Wifi);
                }

                if self.connected {
                    ui.text(format!(
                        "Free space: {}",
                        u64::try_from(st.free_space_on_disk).map(format_bytes).unwrap_or_else(|_| "—".into())
                    ))
                    .text_sm()
                    .muted();
                    ui.text(format!("DHT: {} nodes", st.dht_nodes))
                        .text_sm()
                        .muted();
                    ui.text(format!("Torrents: {}", self.torrents.len()))
                        .text_sm()
                        .muted();
                } else {
                    ui.text(&self.status_note).text_sm().muted().truncate();
                }

                ui.spacer();

                let alt_btn = ui
                    .button(if st.use_alt_speed_limits {
                        "Alt Speed: ON"
                    } else {
                        "Alt Speed"
                    })
                    .small()
                    .icon(IconName::Zap)
                    .disabled(!self.connected);
                let alt_clicked = if st.use_alt_speed_limits {
                    alt_btn.primary().clicked()
                } else {
                    alt_btn.ghost().clicked()
                };
                if alt_clicked {
                    self.send(WorkerCmd::ToggleAltSpeed);
                }

                let dl_txt = format!(
                    "↓ {} ({})",
                    format_speed(st.dl_info_speed),
                    format_bytes(st.dl_info_data)
                );
                if ui
                    .button(dl_txt)
                    .small()
                    .ghost()
                    .disabled(!self.connected)
                    .tooltip("Click to configure Global Rate Limits")
                    .clicked()
                {
                    self.dialogs.dl_limit_kib = st.dl_rate_limit / 1024;
                    self.dialogs.up_limit_kib = st.up_rate_limit / 1024;
                    ui.open_dialog("speed_limits");
                }

                let up_txt = format!(
                    "↑ {} ({})",
                    format_speed(st.up_info_speed),
                    format_bytes(st.up_info_data)
                );
                if ui
                    .button(up_txt)
                    .small()
                    .ghost()
                    .disabled(!self.connected)
                    .tooltip("Click to configure Global Rate Limits")
                    .clicked()
                {
                    self.dialogs.dl_limit_kib = st.dl_rate_limit / 1024;
                    self.dialogs.up_limit_kib = st.up_rate_limit / 1024;
                    ui.open_dialog("speed_limits");
                }
            });
    }
}

fn state_icon(state: &str) -> IconName {
    match state {
        "downloading" | "forcedDL" | "metaDL" | "forcedMetaDL" => IconName::Download,
        "uploading" | "forcedUP" => IconName::Upload,
        "stalledUP" => IconName::ArrowUp,
        "stalledDL" => IconName::Alert,
        "stoppedDL" | "pausedDL" | "paused" => IconName::Stop,
        "stoppedUP" | "pausedUP" => IconName::Check,
        "checkingDL" | "checkingUP" | "checkingResumeData" => IconName::Refresh,
        "queuedDL" | "queuedUP" => IconName::Clock,
        "error" | "missingFiles" => IconName::Error,
        _ => IconName::File,
    }
}

fn render_state_badge(ui: &mut Ui<'_>, state: &str) {
    let b = ui.badge(friendly_state(state));
    match state {
        "downloading" | "forcedDL" => {
            b.primary();
        }
        "uploading" | "forcedUP" | "stoppedUP" | "pausedUP" => {
            b.success();
        }
        "stalledDL" | "metaDL" | "forcedMetaDL" | "checkingDL" | "checkingUP"
        | "checkingResumeData" => {
            b.warning();
        }
        "error" | "missingFiles" => {
            b.danger();
        }
        _ => {}
    }
}

impl App for QbitApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if !self.waker_sent {
            self.waker_sent = true;
            self.send(WorkerCmd::SetWaker(ui.waker()));
            if self.settings.servers.is_empty() {
                self.dialogs.open_server_manager(ui, &self.settings);
            }
        }
        self.drain_events(ui);
        reveal::show_reveal_errors(ui);
        #[cfg(target_os = "macos")]
        for arg in open_events::mac::take(ui) {
            open_events::append(self.pending_add.get_or_insert_with(Default::default), arg);
        }
        if self.connected
            && let Some(params) = self.pending_add.take()
            && (!params.urls.is_empty() || !params.files.is_empty())
        {
            if !ui.is_dialog_open("add_torrent") {
                self.dialogs.open_add_torrent(ui, Vec::new());
            }
            for link in params.urls.lines() {
                open_events::append(&mut self.dialogs.add_params, link.into());
            }
            for file in params.files {
                open_events::append(&mut self.dialogs.add_params, file.into());
            }
        }
        self.handle_shortcuts_and_drops(ui);

        ui.column().fill().children(|ui| {
            self.render_toolbar(ui);

            if ui.files_hovering() {
                ui.row()
                    .w_fill()
                    .py(6)
                    .px(16)
                    .bg_muted()
                    .bordered()
                    .center()
                    .children(|ui| {
                        ui.text("Drop .torrent files anywhere to add them to qBittorrent")
                            .font_semibold();
                    });
            }

            let mut sidebar_w = self.settings.sidebar_width;
            ui.row().fill().children(|ui| {
                ui.resizable(&mut sidebar_w)
                    .min(180)
                    .max(340)
                    .first(|ui| {
                        self.render_sidebar(ui);
                    })
                    .second(|ui| {
                        if self.settings.show_inspector && self.connected {
                            let mut close_inspector = false;
                            let selected = self
                                .primary_hash
                                .as_deref()
                                .and_then(|h| self.torrents.iter().find(|t| t.hash == h))
                                .cloned();
                            let active_srv = self.active_server().cloned();

                            let mut split_top = self.main_split_top;
                            ui.resizable(&mut split_top)
                                .vertical()
                                .min(180)
                                .first(|ui| {
                                    self.render_torrent_table(ui);
                                })
                                .second(|ui| {
                                    render_inspector(
                                        ui,
                                        &mut self.inspector,
                                        selected.as_ref(),
                                        active_srv.as_ref(),
                                        &self.cmd_tx,
                                        &mut close_inspector,
                                    );
                                });
                            self.main_split_top = split_top;

                            if close_inspector {
                                self.settings.show_inspector = false;
                                save_settings(&self.settings);
                            }
                        } else {
                            self.render_torrent_table(ui);
                        }
                    });
            });
            self.settings.sidebar_width = sidebar_w;

            self.render_status_bar(ui);
        });

        let category_names: Vec<String> = self.all_categories().into_keys().collect();
        render_dialogs(
            ui,
            &mut self.dialogs,
            &mut self.settings,
            &category_names,
            &self.cmd_tx,
        );
    }
}

fn main() -> Result<(), cpui::Error> {
    #[cfg(target_os = "macos")]
    open_events::mac::install();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (evt_tx, evt_rx) = mpsc::channel();
    spawn_worker(cmd_rx, evt_tx);

    let keymap = Keymap::new()
        .bind("mod-n", Cmd::AddTorrent)
        .bind("mod-o", Cmd::AddFile)
        .bind("mod-r", Cmd::Refresh)
        .bind("mod-,", Cmd::ManageServers)
        .bind("mod-i", Cmd::ToggleInspector)
        .bind("backspace", Cmd::DeleteSelected);

    let transfer_theme = |theme: cpui::Theme, accent| {
        theme
            .with_base_color(cpui::BaseColor::Slate)
            .with_accent(cpui::Color::hex(accent))
            .with_radius(8.0)
    };
    let options = Options::new("qBittorrent")
        .themes(
            transfer_theme(cpui::Theme::light(), 0x0e7490),
            transfer_theme(cpui::Theme::dark(), 0x67d5e3),
        )
        .size(1320, 840)
        .min_size(960, 580)
        .integrated_title_bar(true)
        .keymap(keymap);

    cpui::run(options, QbitApp::new(cmd_tx, evt_rx))
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use crate::inspector::InspectorTab;
    use crate::models::{
        PathMapping, TorrentFile, TorrentPeer, TorrentProperties, TorrentTracker, WebSeed,
    };
    use cpui::{Context, Offscreen, Theme};

    #[test]
    fn renders_all_views_and_dialogs_without_panicking() {
        let (cmd_tx, _cmd_rx) = mpsc::channel();
        let (_evt_tx, evt_rx) = mpsc::channel();
        let mut app = QbitApp::new(cmd_tx, evt_rx);

        let mut target = Offscreen::new(1320.0, 840.0, 2.0).unwrap();
        let mut ctx = Context::new(Theme::dark());

        // 1. Disconnected initial render (also opens "servers" if empty)
        ctx.frame(&mut target, &mut app);

        // 2. Connected state with torrents, categories, tags, and inspector tabs
        app.connected = true;
        app.server_version = "v5.3.1".to_string();
        app.settings.servers = vec![ServerConfig {
            id: "srv1".into(),
            name: "Home NAS".into(),
            url: "http://192.0.2.10:8080".into(),
            username: "admin".into(),
            password: "secret".into(),
            auto_connect: true,
            insecure_tls: false,
            path_mappings: vec![PathMapping {
                remote_prefix: "/downloads".into(),
                local_prefix: "/Volumes/downloads".into(),
            }],
            ..Default::default()
        }];
        app.settings.active_server_id = Some("srv1".into());
        app.torrents = vec![TorrentInfo {
            hash: "abcdef123456".into(),
            name: "Ubuntu-26.04-Desktop-arm64.iso".into(),
            size: 4_500_000_000,
            progress: 0.64,
            dlspeed: 12_500_000,
            upspeed: 1_200_000,
            num_seeds: 42,
            num_complete: 120,
            num_leechs: 8,
            num_incomplete: 19,
            eta: 185,
            ratio: 1.42,
            state: "downloading".into(),
            category: "linux".into(),
            tags: "iso, arm64".into(),
            tracker: "https://torrent.ubuntu.com/announce".into(),
            added_on: 1_700_000_000,
            ..Default::default()
        }];
        app.selected_hashes.insert("abcdef123456".into());
        app.primary_hash = Some("abcdef123456".into());
        app.inspector.props = Some(TorrentProperties::default());
        app.inspector.piece_states = vec![2, 2, 1, 0, 2, 1, 0];
        app.inspector.trackers = vec![TorrentTracker {
            url: "https://torrent.ubuntu.com/announce".into(),
            status: 2,
            tier: 0,
            num_seeds: 42,
            num_peers: 8,
            ..Default::default()
        }];
        app.inspector.peers = vec![TorrentPeer {
            ip: "203.0.113.9".into(),
            port: 51413,
            client: "qBittorrent 5.3.1".into(),
            country: "Australia".into(),
            progress: 0.85,
            dl_speed: 512_000,
            ..Default::default()
        }];
        app.inspector.webseeds = vec![WebSeed {
            url: "https://releases.ubuntu.com/".into(),
        }];
        app.inspector.files = vec![TorrentFile {
            index: 0,
            name: "Ubuntu-26.04-Desktop-arm64.iso".into(),
            size: 4_500_000_000,
            progress: 0.64,
            priority: 1,
            availability: 1.0,
        }];

        for tab in [
            InspectorTab::General,
            InspectorTab::Trackers,
            InspectorTab::Peers,
            InspectorTab::WebSeeds,
            InspectorTab::Content,
        ] {
            app.inspector.tab = tab;
            ctx.frame(&mut target, &mut app);
        }

        // 3. Exercise every dialog / sheet
        struct DialogOpener(QbitApp, &'static str);
        impl App for DialogOpener {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                ui.open_dialog(self.1);
                self.0.ui(ui);
            }
        }

        app.dialogs.draft_server = app.settings.servers[0].clone();
        let mut opener = DialogOpener(app, "servers");
        for key in [
            "servers",
            "add_torrent",
            "delete_torrent",
            "rename_torrent",
            "set_location",
            "new_category",
            "new_tag",
            "speed_limits",
        ] {
            opener.1 = key;
            ctx.frame(&mut target, &mut opener);
            ctx.frame(&mut target, &mut opener);
        }
    }
}
