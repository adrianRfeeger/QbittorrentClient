use std::cmp::Ordering;

use cpui::{IconName, Sort};

use crate::models::{TorrentInfo, tracker_host};

/// The 14 sidebar status filters matching Lizard & qBittorrent v5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    All,
    Downloading,
    Seeding,
    Completed,
    Running,
    Stopped,
    Active,
    Inactive,
    Stalled,
    StalledUploading,
    StalledDownloading,
    Checking,
    Moving,
    Errored,
}

impl StatusFilter {
    pub const ALL: &'static [StatusFilter] = &[
        StatusFilter::All,
        StatusFilter::Downloading,
        StatusFilter::Seeding,
        StatusFilter::Completed,
        StatusFilter::Running,
        StatusFilter::Stopped,
        StatusFilter::Active,
        StatusFilter::Inactive,
        StatusFilter::Stalled,
        StatusFilter::StalledUploading,
        StatusFilter::StalledDownloading,
        StatusFilter::Checking,
        StatusFilter::Moving,
        StatusFilter::Errored,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Downloading => "Downloading",
            Self::Seeding => "Seeding",
            Self::Completed => "Completed",
            Self::Running => "Running",
            Self::Stopped => "Stopped",
            Self::Active => "Active",
            Self::Inactive => "Inactive",
            Self::Stalled => "Stalled",
            Self::StalledUploading => "Stalled Uploading",
            Self::StalledDownloading => "Stalled Downloading",
            Self::Checking => "Checking",
            Self::Moving => "Moving",
            Self::Errored => "Errored",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::All => IconName::Layers,
            Self::Downloading => IconName::Download,
            Self::Seeding => IconName::Upload,
            Self::Completed => IconName::Check,
            Self::Running => IconName::Play,
            Self::Stopped => IconName::Stop,
            Self::Active => IconName::Zap,
            Self::Inactive => IconName::Moon,
            Self::Stalled => IconName::Alert,
            Self::StalledUploading => IconName::ArrowUp,
            Self::StalledDownloading => IconName::ArrowDown,
            Self::Checking => IconName::Refresh,
            Self::Moving => IconName::FolderOpen,
            Self::Errored => IconName::Error,
        }
    }

    pub fn matches(self, t: &TorrentInfo) -> bool {
        let s = t.state.as_str();
        match self {
            Self::All => true,
            Self::Stopped => {
                matches!(
                    s,
                    "stoppedDL" | "stoppedUP" | "pausedDL" | "pausedUP" | "paused"
                )
            }
            Self::Running => !Self::Stopped.matches(t),
            Self::Downloading => matches!(
                s,
                "downloading"
                    | "metaDL"
                    | "forcedMetaDL"
                    | "stalledDL"
                    | "queuedDL"
                    | "checkingDL"
                    | "forcedDL"
                    | "allocating"
            ),
            Self::Seeding => {
                matches!(
                    s,
                    "uploading" | "stalledUP" | "queuedUP" | "checkingUP" | "forcedUP"
                )
            }
            Self::Completed => {
                t.progress >= 0.9999
                    || matches!(
                        s,
                        "uploading"
                            | "stalledUP"
                            | "queuedUP"
                            | "checkingUP"
                            | "forcedUP"
                            | "stoppedUP"
                            | "pausedUP"
                    )
            }
            Self::Active => t.dlspeed > 0 || t.upspeed > 0,
            Self::Inactive => !Self::Active.matches(t),
            Self::Stalled => matches!(s, "stalledUP" | "stalledDL"),
            Self::StalledUploading => s == "stalledUP",
            Self::StalledDownloading => s == "stalledDL",
            Self::Checking => matches!(s, "checkingUP" | "checkingDL" | "checkingResumeData"),
            Self::Moving => s == "moving",
            Self::Errored => matches!(s, "error" | "missingFiles"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryFilter {
    All,
    Uncategorized,
    Named(String),
}

impl CategoryFilter {
    pub fn matches(&self, t: &TorrentInfo) -> bool {
        match self {
            Self::All => true,
            Self::Uncategorized => t.category.trim().is_empty(),
            Self::Named(name) => t.category == *name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagFilter {
    All,
    Untagged,
    Named(String),
}

impl TagFilter {
    pub fn matches(&self, t: &TorrentInfo) -> bool {
        match self {
            Self::All => true,
            Self::Untagged => t.tags.trim().is_empty(),
            Self::Named(name) => t
                .tags
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .any(|tag| tag == name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackerFilter {
    All,
    Trackerless,
    Host(String),
}

impl TrackerFilter {
    pub fn matches(&self, t: &TorrentInfo) -> bool {
        let host = tracker_host(&t.tracker);
        match self {
            Self::All => true,
            Self::Trackerless => host.is_empty(),
            Self::Host(target) => host.eq_ignore_ascii_case(target),
        }
    }
}

fn cmp_eta(a: &TorrentInfo, b: &TorrentInfo) -> Ordering {
    let a_inf = a.eta < 0 || a.eta >= 8_640_000;
    let b_inf = b.eta < 0 || b.eta >= 8_640_000;
    match (a_inf, b_inf) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => a.eta.cmp(&b.eta),
    }
}

pub fn filter_and_sort<'a>(
    torrents: &'a [TorrentInfo],
    status: StatusFilter,
    cat: &CategoryFilter,
    tag: &TagFilter,
    tracker: &TrackerFilter,
    query: &str,
    sort: Option<Sort>,
) -> Vec<&'a TorrentInfo> {
    let q = query.trim().to_lowercase();

    let mut out: Vec<&'a TorrentInfo> = torrents
        .iter()
        .filter(|t| status.matches(t) && cat.matches(t) && tag.matches(t) && tracker.matches(t))
        .filter(|t| {
            q.is_empty()
                || t.name.to_lowercase().contains(&q)
                || t.category.to_lowercase().contains(&q)
                || t.tags.to_lowercase().contains(&q)
                || t.hash.to_lowercase().contains(&q)
        })
        .collect();

    match sort {
        Some(s) => {
            out.sort_by(|a, b| {
                let ord = match s.column {
                    0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    1 => a.size.cmp(&b.size),
                    2 => a.progress.total_cmp(&b.progress),
                    3 => a.state.cmp(&b.state),
                    4 => a.num_seeds.cmp(&b.num_seeds),
                    5 => a.num_leechs.cmp(&b.num_leechs),
                    6 => a.dlspeed.cmp(&b.dlspeed),
                    7 => a.upspeed.cmp(&b.upspeed),
                    8 => cmp_eta(a, b),
                    9 => a.ratio.total_cmp(&b.ratio),
                    10 => a.category.cmp(&b.category),
                    11 => a.added_on.cmp(&b.added_on),
                    _ => a.completion_on.cmp(&b.completion_on),
                };
                s.order(ord)
            });
        }
        None => out.sort_by(|a, b| b.added_on.cmp(&a.added_on)),
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn torrent(state: &str, category: &str, tags: &str, tracker: &str) -> TorrentInfo {
        TorrentInfo {
            state: state.to_owned(),
            category: category.to_owned(),
            tags: tags.to_owned(),
            tracker: tracker.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn status_filter_accepts_v4_and_v5_states() {
        let v4 = torrent("pausedDL", "", "", "");
        let v5 = torrent("stoppedUP", "", "", "");
        assert!(StatusFilter::All.matches(&v4));
        assert!(StatusFilter::Stopped.matches(&v4));
        assert!(StatusFilter::Stopped.matches(&v5));
        assert!(!StatusFilter::Running.matches(&v5));
        assert!(StatusFilter::Completed.matches(&v5));
        assert!(StatusFilter::StalledDownloading.matches(&torrent("stalledDL", "", "", "")));
        assert!(StatusFilter::Errored.matches(&torrent("missingFiles", "", "", "")));
    }

    #[test]
    fn filter_and_sort_applies_tag_category_and_tracker() {
        let list = vec![
            torrent(
                "stalledDL",
                "linux",
                "iso, backup",
                "https://a.example.org/announce",
            ),
            torrent(
                "uploading",
                "windows",
                "iso",
                "https://b.example.net/announce",
            ),
            torrent("error", "", "", ""),
        ];
        let iso = TagFilter::Named("iso".to_owned());
        let out = filter_and_sort(
            &list,
            StatusFilter::All,
            &CategoryFilter::All,
            &iso,
            &TrackerFilter::All,
            "",
            None,
        );
        assert_eq!(out.len(), 2);

        let host = TrackerFilter::Host("b.example.net".to_owned());
        let out = filter_and_sort(
            &list,
            StatusFilter::All,
            &CategoryFilter::Named("windows".to_owned()),
            &TagFilter::All,
            &host,
            "",
            None,
        );
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn filter_and_sort_orders_by_column_and_direction() {
        let mut a = torrent("uploading", "b", "", "");
        a.name = "Zeta".to_owned();
        let mut b = torrent("uploading", "a", "", "");
        b.name = "alpha".to_owned();
        let list = vec![a, b];

        let out = filter_and_sort(
            &list,
            StatusFilter::All,
            &CategoryFilter::All,
            &TagFilter::All,
            &TrackerFilter::All,
            "",
            Some(Sort::ascending(0)),
        );
        assert_eq!(out[0].name, "alpha");

        let out = filter_and_sort(
            &list,
            StatusFilter::All,
            &CategoryFilter::All,
            &TagFilter::All,
            &TrackerFilter::All,
            "",
            Some(Sort::descending(10)),
        );
        assert_eq!(out[0].category, "b");
    }
}
