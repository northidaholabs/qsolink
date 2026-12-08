//! The scan itself: filter, rank, and compare. No I/O here.

use echolink_core::activity::{Activity, Summary};
use echolink_core::directory::{Kind, Station};
use std::collections::{BTreeMap, BTreeSet};

/// Which stations a scan covers.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub kind: Option<Kind>,
    /// Lower-case text to find in the callsign or description.
    pub search: String,
    /// Upper-case callsigns, with or without the stars conferences carry.
    pub callsigns: Vec<String>,
}

impl Filter {
    pub fn named(&self) -> bool {
        !self.callsigns.is_empty()
    }

    fn wants_callsign(&self, callsign: &str) -> bool {
        let bare = callsign.trim_matches('*').to_uppercase();
        self.callsigns.is_empty() || self.callsigns.iter().any(|c| c.trim_matches('*') == bare)
    }

    pub fn matches(&self, station: &Station) -> bool {
        self.kind.map_or(true, |k| station.kind() == k)
            && self.wants_callsign(&station.callsign)
            && (self.search.is_empty()
                || station.callsign.to_lowercase().contains(&self.search)
                || station.description.to_lowercase().contains(&self.search))
    }
}

pub fn kind_of(callsign: &str) -> Kind {
    Station { callsign: callsign.into(), description: String::new(), status: echolink_core::directory::Status::Unknown, time: String::new(), node_id: 0, ip: String::new() }.kind()
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Conference => "conference",
        Kind::Repeater => "repeater",
        Kind::Link => "link",
        Kind::User => "user",
    }
}

pub fn age_words(seconds: u64) -> String {
    match seconds {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} minutes ago", (seconds + 30) / 60),
        _ => format!("{} hours ago", (seconds + 1800) / 3600),
    }
}

fn name_list(names: &[String], most: usize) -> String {
    let shown: Vec<&str> = names.iter().take(most).map(String::as_str).collect();
    match names.len().saturating_sub(most) {
        0 => shown.join(", "),
        more => format!("{} (+{more} more)", shown.join(", ")),
    }
}

fn head_count(activity: &Activity) -> String {
    match activity.published {
        Some((_, Some(capacity))) => format!("{}/{}", activity.count(), capacity),
        _ => activity.count().to_string(),
    }
}

/// The ranked scan, as text for a person to read.
pub fn render_scan(stations: &[Station], summary: &Summary, filter: &Filter, min_count: u32, limit: usize, age: u64) -> String {
    let occupied = summary.active.iter().filter(|a| a.count() > 0).count();
    let mut out = format!("Station list from {}: {} stations on, {} with someone connected.\n", age_words(age), stations.len(), occupied);
    let hits: Vec<&Activity> = summary.active.iter().filter(|a| filter.matches(&a.station) && a.count() >= min_count).collect();
    if hits.is_empty() && !filter.named() {
        out.push_str("Nothing in this set has anyone connected right now.\n");
    }
    for activity in hits.iter().take(limit) {
        let s = &activity.station;
        out.push_str(&format!("\n{}  {}  ({}, node {})", head_count(activity), s.callsign, kind_word(s.kind()), s.node_id));
        if activity.busy() {
            out.push_str("  busy");
        }
        if !s.description.is_empty() {
            out.push_str(&format!("\n    {}", s.description.trim()));
        }
        if !activity.members.is_empty() {
            out.push_str(&format!("\n    connected: {}", name_list(&activity.members, 8)));
        }
        out.push('\n');
    }
    if hits.len() > limit {
        out.push_str(&format!("\n{} more not shown.\n", hits.len() - limit));
    }
    if filter.named() {
        // Stations asked for by name get an answer even when nobody is on them.
        for station in stations.iter().filter(|s| filter.matches(s)) {
            if !hits.iter().any(|a| a.station.callsign == station.callsign) {
                out.push_str(&format!("\n0  {}  ({}, node {})  quiet\n    {}\n", station.callsign, kind_word(station.kind()), station.node_id, station.description.trim()));
            }
        }
        for wanted in &filter.callsigns {
            let bare = wanted.trim_matches('*');
            if !stations.iter().any(|s| s.callsign.trim_matches('*').eq_ignore_ascii_case(bare)) {
                out.push_str(&format!("\n{wanted} is not in the list (off, or not spelled this way).\n"));
            }
        }
    }
    if filter.kind.is_none() && filter.search.is_empty() && !filter.named() && !summary.irlp.is_empty() {
        let total: usize = summary.irlp.values().map(Vec::len).sum();
        out.push_str(&format!("\nAlso {total} stations bridged to {} IRLP nodes.\n", summary.irlp.len()));
    }
    out
}

/// Who was on each occupied station at one moment.
pub type Snapshot = BTreeMap<String, (u32, BTreeSet<String>)>;

pub fn snapshot(summary: &Summary) -> Snapshot {
    summary
        .active
        .iter()
        .filter(|a| a.count() > 0)
        .map(|a| (a.station.callsign.clone(), (a.count(), a.members.iter().cloned().collect())))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub callsign: String,
    pub before: u32,
    pub after: u32,
    pub joined: Vec<String>,
    pub left: Vec<String>,
}

/// What changed between two snapshots, biggest swing first.
pub fn changes(before: &Snapshot, after: &Snapshot) -> Vec<Change> {
    let empty = (0, BTreeSet::new());
    let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let mut out: Vec<Change> = names
        .into_iter()
        .filter_map(|name| {
            let (b, a) = (before.get(name).unwrap_or(&empty), after.get(name).unwrap_or(&empty));
            let joined: Vec<String> = a.1.difference(&b.1).cloned().collect();
            let left: Vec<String> = b.1.difference(&a.1).cloned().collect();
            (b.0 != a.0 || !joined.is_empty() || !left.is_empty()).then(|| Change { callsign: name.clone(), before: b.0, after: a.0, joined, left })
        })
        .collect();
    out.sort_by_key(|c| (std::cmp::Reverse(c.before.abs_diff(c.after)), std::cmp::Reverse(c.after), c.callsign.clone()));
    out
}

pub fn render_changes(all: &[Change], stations: &[Station], filter: &Filter, limit: usize, span: u64) -> String {
    let wanted = |c: &Change| match stations.iter().find(|s| s.callsign == c.callsign) {
        Some(station) => filter.matches(station),
        // Gone from the list entirely: only the callsign is left to match on.
        None => filter.matches(&Station { callsign: c.callsign.clone(), description: String::new(), status: echolink_core::directory::Status::Unknown, time: String::new(), node_id: 0, ip: String::new() }),
    };
    let hits: Vec<&Change> = all.iter().filter(|c| wanted(c)).collect();
    let minutes = (span + 30) / 60;
    if hits.is_empty() {
        return format!("No change in this set over the last {minutes} minutes.\n");
    }
    let (up, down) = (hits.iter().filter(|c| c.after > c.before).count(), hits.iter().filter(|c| c.after < c.before).count());
    let mut out = format!("Over the last {minutes} minutes: {up} picked up, {down} dropped off.\n");
    for c in hits.iter().take(limit) {
        let delta = c.after as i64 - c.before as i64;
        let note = match (c.before, c.after) {
            (0, _) => "  newly active",
            (_, 0) => "  now empty",
            _ => "",
        };
        out.push_str(&format!("\n{delta:+}  {}  ({}), {} to {}{note}", c.callsign, kind_word(kind_of(&c.callsign)), c.before, c.after));
        if !c.joined.is_empty() {
            out.push_str(&format!("\n    joined: {}", name_list(&c.joined, 8)));
        }
        if !c.left.is_empty() {
            out.push_str(&format!("\n    left: {}", name_list(&c.left, 8)));
        }
        out.push('\n');
    }
    if hits.len() > limit {
        out.push_str(&format!("\n{} more changes not shown.\n", hits.len() - limit));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use echolink_core::activity::summarize;
    use echolink_core::directory::Status;

    fn station(callsign: &str, description: &str) -> Station {
        Station { callsign: callsign.into(), description: description.into(), status: Status::Online, time: "07:00".into(), node_id: 42, ip: String::new() }
    }

    fn listing(extra: &[(&str, &str)]) -> Vec<Station> {
        let mut all = vec![station("*DEMO*", "Sample conference [3/100]"), station("K7DEMO-R", "Moscow, ID 146.820"), station("W7DEMO-R", "Lewiston, ID 444.900")];
        all.extend(extra.iter().map(|(c, d)| station(c, d)));
        all
    }

    #[test]
    fn scan_ranks_and_filters() {
        let stations = listing(&[("N7DEMO-L", "In Conference *DEMO*"), ("N0CALL", "In Conference K7DEMO-R")]);
        let summary = summarize(&stations);
        let text = render_scan(&stations, &summary, &Filter::default(), 1, 20, 120);
        assert!(text.contains("5 stations on, 2 with someone connected"));
        assert!(text.find("3/100  *DEMO*").unwrap() < text.find("1  K7DEMO-R").unwrap());
        assert!(text.contains("connected: N7DEMO-L"));

        let repeaters = Filter { kind: Some(Kind::Repeater), ..Filter::default() };
        let text = render_scan(&stations, &summary, &repeaters, 1, 20, 0);
        assert!(text.contains("K7DEMO-R") && !text.contains("3/100"));

        let named = Filter { callsigns: vec!["DEMO".into(), "W7DEMO-R".into(), "ZZ9DEMO".into()], ..Filter::default() };
        let text = render_scan(&stations, &summary, &named, 1, 20, 0);
        assert!(text.contains("3/100  *DEMO*"));
        assert!(text.contains("0  W7DEMO-R") && text.contains("quiet"));
        assert!(text.contains("ZZ9DEMO is not in the list"));
    }

    #[test]
    fn watch_reports_who_came_and_went() {
        let before = listing(&[("N7DEMO-L", "In Conference K7DEMO-R"), ("AA7DEMO-L", "In Conference W7DEMO-R")]);
        let after = listing(&[("N7DEMO-L", "In Conference K7DEMO-R"), ("N0CALL", "In Conference K7DEMO-R"), ("VK3DEMO", "In Conference K7DEMO-R")]);
        let all = changes(&snapshot(&summarize(&before)), &snapshot(&summarize(&after)));
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], Change { callsign: "K7DEMO-R".into(), before: 1, after: 3, joined: vec!["N0CALL".into(), "VK3DEMO".into()], left: vec![] });
        assert_eq!((all[1].before, all[1].after), (1, 0));
        let text = render_changes(&all, &after, &Filter::default(), 20, 300);
        assert!(text.contains("1 picked up, 1 dropped off"));
        assert!(text.contains("+2  K7DEMO-R  (repeater), 1 to 3"));
        assert!(text.contains("-1  W7DEMO-R") && text.contains("now empty"));
        let none = render_changes(&[], &after, &Filter::default(), 20, 300);
        assert!(none.contains("No change"));
    }
}
