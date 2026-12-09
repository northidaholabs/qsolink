//! The scan itself: filter, rank, and compare. No I/O here.

use echolink_core::activity::{connected_to, Activity, Summary, Target};
use echolink_core::directory::{Kind, Station};
use echolink_core::linkstatus::{distance_m, LinkInfo};
use echolink_core::prefix::country;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A part of the world, by distance from a point, by place name, or both. Only links and
/// repeaters publish a position, so a region never contains conferences or plain users.
#[derive(Debug, Default, Clone)]
pub struct Region {
    /// Centre (latitude, longitude) and radius in kilometres.
    pub near: Option<((f64, f64), f64)>,
    pub place: Option<String>,
    pub links: HashMap<String, LinkInfo>,
}

impl Region {
    /// The station's position record and its distance from the centre, if it is in the region.
    pub fn find(&self, callsign: &str) -> Option<(&LinkInfo, Option<f64>)> {
        let link = self.links.get(callsign)?;
        if let Some(place) = &self.place {
            if !place_matches(&link.place, place) {
                return None;
            }
        }
        match self.near {
            Some((centre, radius)) => {
                let km = distance_m(centre, (link.latitude, link.longitude)) / 1000.0;
                (km <= radius).then_some((link, Some(km)))
            }
            None => Some((link, None)),
        }
    }
}

const STATES: [(&str, &str); 51] = [
    ("alabama", "al"), ("alaska", "ak"), ("arizona", "az"), ("arkansas", "ar"), ("california", "ca"), ("colorado", "co"),
    ("connecticut", "ct"), ("delaware", "de"), ("district of columbia", "dc"), ("florida", "fl"), ("georgia", "ga"),
    ("hawaii", "hi"), ("idaho", "id"), ("illinois", "il"), ("indiana", "in"), ("iowa", "ia"), ("kansas", "ks"),
    ("kentucky", "ky"), ("louisiana", "la"), ("maine", "me"), ("maryland", "md"), ("massachusetts", "ma"),
    ("michigan", "mi"), ("minnesota", "mn"), ("mississippi", "ms"), ("missouri", "mo"), ("montana", "mt"),
    ("nebraska", "ne"), ("nevada", "nv"), ("new hampshire", "nh"), ("new jersey", "nj"), ("new mexico", "nm"),
    ("new york", "ny"), ("north carolina", "nc"), ("north dakota", "nd"), ("ohio", "oh"), ("oklahoma", "ok"),
    ("oregon", "or"), ("pennsylvania", "pa"), ("rhode island", "ri"), ("south carolina", "sc"), ("south dakota", "sd"),
    ("tennessee", "tn"), ("texas", "tx"), ("utah", "ut"), ("vermont", "vt"), ("virginia", "va"), ("washington", "wa"),
    ("west virginia", "wv"), ("wisconsin", "wi"), ("wyoming", "wy"),
];

/// Published places read "City, ST" in the United States and "City, Country" elsewhere. A query
/// matches a whole part ("ID", "Idaho", "Japan", "Moscow"), the whole place, or a word of four
/// letters or more. Two-letter text never matches inside a longer word.
pub fn place_matches(place: &str, query: &str) -> bool {
    let place = place.trim().to_lowercase();
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let code = STATES.iter().find(|(name, _)| *name == query).map(|(_, code)| *code);
    let squash = |s: &str| s.split(',').map(str::trim).collect::<Vec<_>>().join(",");
    if squash(&place) == squash(&query) || place.split(',').map(str::trim).any(|part| part == query || Some(part) == code) {
        return true;
    }
    query.chars().count() >= 4
        && place.match_indices(&query).any(|(at, _)| {
            let before = place[..at].chars().next_back().map_or(true, |c| !c.is_alphanumeric());
            let after = place[at + query.len()..].chars().next().map_or(true, |c| !c.is_alphanumeric());
            before && after
        })
}

pub fn distance_words(km: f64) -> String {
    let miles = km / 1.609_344;
    if miles < 10.0 {
        format!("{miles:.1} mi ({km:.1} km)")
    } else {
        format!("{miles:.0} mi ({km:.0} km)")
    }
}

fn where_line(link: &LinkInfo, km: Option<f64>) -> String {
    let mut parts = vec![link.place.trim().to_string()];
    if let Some(mhz) = link.frequency_mhz {
        parts.push(match link.tone_hz {
            Some(tone) => format!("{mhz:.3} MHz, tone {tone:.1}"),
            None => format!("{mhz:.3} MHz"),
        });
    }
    if let Some(km) = km {
        parts.push(distance_words(km));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Activity,
    Distance,
}

/// Which stations a scan covers.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub kind: Option<Kind>,
    /// Lower-case text to find in the callsign or description.
    pub search: String,
    /// Upper-case callsigns, with or without the stars conferences carry.
    pub callsigns: Vec<String>,
    pub region: Option<Region>,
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
            && self.region.as_ref().map_or(true, |r| r.find(&station.callsign).is_some())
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
pub fn render_scan(stations: &[Station], summary: &Summary, filter: &Filter, min_count: u32, limit: usize, sort: Sort, age: u64) -> String {
    let occupied = summary.active.iter().filter(|a| a.count() > 0).count();
    let mut out = format!("Station list from {}: {} stations on, {} with someone connected.\n", age_words(age), stations.len(), occupied);
    let by_call: HashMap<&str, &Activity> = summary.active.iter().map(|a| (a.station.callsign.as_str(), a)).collect();
    let region = filter.region.as_ref();

    struct Row<'a> {
        station: &'a Station,
        activity: Option<&'a Activity>,
        /// What this station is itself connected to.
        own: Option<String>,
        place: Option<(&'a LinkInfo, Option<f64>)>,
    }
    let count = |r: &Row| r.activity.map_or(0, |a| a.count());
    let in_set: Vec<&Station> = stations.iter().filter(|s| filter.matches(s)).collect();
    let mut rows: Vec<Row> = in_set
        .iter()
        .map(|&station| Row {
            station,
            activity: by_call.get(station.callsign.as_str()).copied(),
            own: match connected_to(&station.description) {
                Some(Target::Station { name, .. }) => Some(name),
                Some(Target::Irlp(number)) => Some(format!("IRLP {number}")),
                None => None,
            },
            place: region.and_then(|r| r.find(&station.callsign)),
        })
        // In a region, a local station sitting in a conference counts as active too.
        .filter(|r| (r.activity.is_some() && count(r) >= min_count) || (region.is_some() && r.own.is_some()))
        .collect();
    let km = |r: &Row| r.place.and_then(|p| p.1).unwrap_or(f64::MAX);
    rows.sort_by(|a, b| {
        let by_distance = km(a).total_cmp(&km(b));
        let by_count = count(b).cmp(&count(a));
        match sort {
            Sort::Activity => by_count.then(by_distance),
            Sort::Distance => by_distance.then(by_count),
        }
        .then_with(|| a.station.callsign.cmp(&b.station.callsign))
    });

    if region.is_some() {
        out.push_str(&format!("{} stations with a published position are in this area, {} of them active.\n", in_set.len(), rows.len()));
    } else if rows.is_empty() && !filter.named() {
        out.push_str("Nothing in this set has anyone connected right now.\n");
    }
    for row in rows.iter().take(limit) {
        let s = row.station;
        let head = row.activity.map_or("0".to_string(), head_count);
        out.push_str(&format!("\n{head}  {}  ({}, node {})", s.callsign, kind_word(s.kind()), s.node_id));
        if row.activity.is_some_and(|a| a.busy()) {
            out.push_str("  busy");
        }
        if let Some((link, km)) = row.place {
            out.push_str(&format!("\n    {}", where_line(link, km)));
        }
        match &row.own {
            Some(target) => out.push_str(&format!("\n    in a contact with {target}")),
            None if !s.description.trim().is_empty() => out.push_str(&format!("\n    {}", s.description.trim())),
            None => {}
        }
        if let Some(activity) = row.activity.filter(|a| !a.members.is_empty()) {
            out.push_str(&format!("\n    connected: {}", name_list(&activity.members, 8)));
        }
        out.push('\n');
    }
    if rows.len() > limit {
        out.push_str(&format!("\n{} more not shown.\n", rows.len() - limit));
    }
    if filter.named() {
        // Stations asked for by name get an answer even when nobody is on them.
        for station in &in_set {
            if !rows.iter().any(|r| r.station.callsign == station.callsign) {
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
    if filter.kind.is_none() && filter.search.is_empty() && !filter.named() && region.is_none() && !summary.irlp.is_empty() {
        let total: usize = summary.irlp.values().map(Vec::len).sum();
        out.push_str(&format!("\nAlso {total} stations bridged to {} IRLP nodes.\n", summary.irlp.len()));
    }
    out
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DensitySort {
    /// Most stations in a contact first.
    #[default]
    Count,
    /// Largest share of the country's stations in a contact first.
    Share,
}

/// A country needs this many stations on before its share is worth ranking.
const SHARE_FLOOR: usize = 20;

fn country_tally<'a>(callsigns: impl Iterator<Item = &'a str>) -> Vec<(&'static str, usize)> {
    let mut tally: BTreeMap<&'static str, usize> = BTreeMap::new();
    for callsign in callsigns {
        if let Some(name) = country(callsign) {
            *tally.entry(name).or_default() += 1;
        }
    }
    let mut out: Vec<_> = tally.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    out
}

/// Where connection is concentrated: by the country of each connected station's callsign, and
/// by the stations they gather on.
pub fn render_density(stations: &[Station], summary: &Summary, sort: DensitySort, limit: usize, age: u64) -> String {
    let people: Vec<&Station> = stations.iter().filter(|s| s.kind() != Kind::Conference).collect();
    let connected: Vec<&Station> = people.iter().copied().filter(|s| connected_to(&s.description).is_some()).collect();
    let mut out = format!("Station list from {}: {} stations on, {} of them in a contact.\n", age_words(age), stations.len(), connected.len());
    if connected.is_empty() {
        out.push_str("Nobody is connected to anything right now.\n");
        return out;
    }

    let on: HashMap<&str, usize> = country_tally(people.iter().map(|s| s.callsign.as_str())).into_iter().collect();
    let mut rows: Vec<(&str, usize, usize)> = country_tally(connected.iter().map(|s| s.callsign.as_str())).into_iter().map(|(name, n)| (name, n, on[name])).collect();
    let share = |r: &(&str, usize, usize)| r.1 as f64 / r.2 as f64;
    if sort == DensitySort::Share {
        rows.retain(|r| r.2 >= SHARE_FLOOR);
        rows.sort_by(|a, b| share(b).total_cmp(&share(a)).then(b.1.cmp(&a.1)));
    }
    out.push_str(match sort {
        DensitySort::Count => "\nBy country of callsign, in a contact of those on:\n",
        DensitySort::Share => "\nBy country of callsign, largest share in a contact (countries with 20 or more stations on):\n",
    });
    for row in rows.iter().take(limit) {
        out.push_str(&format!("  {} of {} ({:.0}%)  {}\n", row.1, row.2, share(row) * 100.0, row.0));
    }
    if rows.len() > limit {
        out.push_str(&format!("  {} more countries not shown.\n", rows.len() - limit));
    }
    let unplaced = connected.iter().filter(|s| country(&s.callsign).is_none()).count();
    if unplaced > 0 {
        out.push_str(&format!("  {unplaced} more have a prefix that does not name a country.\n"));
    }

    // The stations people gather on, by the members the list shows, with where those members are from.
    let mut rooms: Vec<&Activity> = summary.active.iter().filter(|a| a.members.len() >= 2).collect();
    rooms.sort_by(|a, b| b.members.len().cmp(&a.members.len()).then_with(|| a.station.callsign.cmp(&b.station.callsign)));
    if !rooms.is_empty() {
        out.push_str("\nWhere they gather (stations listed as connected):\n");
        for room in rooms.iter().take(limit) {
            let from: Vec<String> = country_tally(room.members.iter().map(String::as_str)).into_iter().take(3).map(|(name, n)| format!("{name} {n}")).collect();
            let title = match published_title(&room.station.description) {
                title if title.is_empty() => String::new(),
                title => format!("  {title}"),
            };
            out.push_str(&format!("  {}  {}{title}\n      {}\n", room.members.len(), room.station.callsign, from.join(", ")));
        }
        if rooms.len() > limit {
            out.push_str(&format!("  {} more not shown.\n", rooms.len() - limit));
        }
    }
    out.push_str("\nCountry is where the callsign was issued, not where the station sits.\n");
    out
}

/// A station's description without the head count on the end.
fn published_title(description: &str) -> &str {
    let text = description.trim();
    if connected_to(text).is_some() {
        return "";
    }
    match (text.ends_with(']'), text.rfind('[')) {
        (true, Some(open)) => text[..open].trim_end(),
        _ => text,
    }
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
    // In a region, a local station joining or leaving something elsewhere is news too.
    let local = |callsign: &String| filter.region.as_ref().is_some_and(|r| r.find(callsign).is_some());
    let narrowed: Vec<Change> = all
        .iter()
        .filter_map(|c| {
            if wanted(c) {
                return Some(Change { callsign: c.callsign.clone(), before: c.before, after: c.after, joined: c.joined.clone(), left: c.left.clone() });
            }
            let joined: Vec<String> = c.joined.iter().filter(|m| local(m)).cloned().collect();
            let left: Vec<String> = c.left.iter().filter(|m| local(m)).cloned().collect();
            (!joined.is_empty() || !left.is_empty()).then(|| Change { callsign: c.callsign.clone(), before: c.before, after: c.after, joined, left })
        })
        .collect();
    let hits: Vec<&Change> = narrowed.iter().collect();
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
        let text = render_scan(&stations, &summary, &Filter::default(), 1, 20, Sort::Activity, 120);
        assert!(text.contains("5 stations on, 2 with someone connected"));
        assert!(text.find("3/100  *DEMO*").unwrap() < text.find("1  K7DEMO-R").unwrap());
        assert!(text.contains("connected: N7DEMO-L"));

        let repeaters = Filter { kind: Some(Kind::Repeater), ..Filter::default() };
        let text = render_scan(&stations, &summary, &repeaters, 1, 20, Sort::Activity, 0);
        assert!(text.contains("K7DEMO-R") && !text.contains("3/100"));

        let named = Filter { callsigns: vec!["DEMO".into(), "W7DEMO-R".into(), "ZZ9DEMO".into()], ..Filter::default() };
        let text = render_scan(&stations, &summary, &named, 1, 20, Sort::Activity, 0);
        assert!(text.contains("3/100  *DEMO*"));
        assert!(text.contains("0  W7DEMO-R") && text.contains("quiet"));
        assert!(text.contains("ZZ9DEMO is not in the list"));
    }

    fn link(callsign: &str, place: &str, latitude: f64, longitude: f64) -> (String, LinkInfo) {
        (callsign.to_string(), LinkInfo { callsign: callsign.into(), node_id: 42, latitude, longitude, grid: String::new(), place: place.into(), frequency_mhz: Some(146.82), tone_hz: Some(103.5), power_w: None, haat_m: None, antenna: String::new() })
    }

    fn region() -> Region {
        Region {
            near: None,
            place: None,
            links: [link("K7DEMO-R", "Moscow, ID", 46.801, -116.868), link("W7DEMO-R", "Lewiston, ID", 46.458, -117.099), link("W1DEMO-R", "Hartford, CT", 41.764, -72.685), link("G0DEMO-L", "West Midlands, United Kingdom", 52.5, -1.9)].into(),
        }
    }

    #[test]
    fn places_match_whole_parts() {
        assert!(place_matches("Moscow, ID", "ID"));
        assert!(place_matches("Moscow, ID", "idaho"));
        assert!(place_matches("Moscow, ID", "moscow"));
        assert!(place_matches("Moscow, ID", "Moscow,ID"));
        assert!(!place_matches("West Midlands, United Kingdom", "id"));
        assert!(!place_matches("West Midlands, United Kingdom", "idaho"));
        assert!(place_matches("West Midlands, United Kingdom", "midlands"));
        assert!(place_matches("West Midlands, United Kingdom", "united kingdom"));
        assert!(!place_matches("Kingdom City, MO", "king"));
    }

    #[test]
    fn regions_filter_by_place_and_distance() {
        let stations = listing(&[("N0CALL", "In Conference K7DEMO-R"), ("W1DEMO-R", "In Conference *DEMO*"), ("G0DEMO-L", "In Conference *DEMO*")]);
        let mut stations = stations;
        stations[2] = station("W7DEMO-R", "In Conference *DEMO*");
        let summary = summarize(&stations);

        let idaho = Filter { region: Some(Region { place: Some("Idaho".into()), ..region() }), ..Filter::default() };
        let text = render_scan(&stations, &summary, &idaho, 1, 20, Sort::Activity, 0);
        assert!(text.contains("2 stations with a published position are in this area, 2 of them active"));
        assert!(text.contains("1  K7DEMO-R") && text.contains("Moscow, ID · 146.820 MHz, tone 103.5"));
        assert!(text.contains("0  W7DEMO-R") && text.contains("in a contact with *DEMO*"));
        assert!(!text.contains("W1DEMO-R") && !text.contains("G0DEMO-L") && !text.contains("3/100"));

        // 60 km around Pullman, WA takes in both Idaho stations and nothing else; nearest first.
        let near = Filter { region: Some(Region { near: Some(((46.73, -117.18), 60.0)), ..region() }), ..Filter::default() };
        let text = render_scan(&stations, &summary, &near, 1, 20, Sort::Distance, 0);
        assert!(text.find("K7DEMO-R").unwrap() < text.find("W7DEMO-R").unwrap());
        assert!(text.contains("16 mi (25 km)") && !text.contains("W1DEMO-R"));
    }

    #[test]
    fn watch_in_a_region_follows_local_stations() {
        let before = listing(&[]);
        let after = listing(&[("N7DEMO-L", "In Conference *DEMO*")]);
        let mut after = after;
        after[2] = station("W7DEMO-R", "In Conference *DEMO*");
        let all = changes(&snapshot(&summarize(&before)), &snapshot(&summarize(&after)));
        let idaho = Filter { region: Some(Region { place: Some("ID".into()), ..region() }), ..Filter::default() };
        let text = render_changes(&all, &after, &idaho, 20, 300);
        assert!(text.contains("*DEMO*") && text.contains("joined: W7DEMO-R") && !text.contains("N7DEMO-L"), "{text}");
    }

    #[test]
    fn density_groups_by_country_and_room() {
        let stations = listing(&[
            ("TA1DEMO-L", "In Conference *DEMO*"),
            ("TA3DEMO-R", "In Conference *DEMO*"),
            ("JA1DEMO-L", "In Conference *DEMO*"),
            ("TA4DEMO", "Izmir"),
            ("N0CALL", "In Conference K7DEMO-R"),
            ("VP9DEMO", "In Conference IRLP 9208"),
        ]);
        let summary = summarize(&stations);
        let text = render_density(&stations, &summary, DensitySort::Count, 10, 0);
        assert!(text.contains("9 stations on, 5 of them in a contact"), "{text}");
        assert!(text.contains("2 of 3 (67%)  Türkiye"), "{text}");
        assert!(text.contains("1 of 3 (33%)  United States"), "{text}");
        assert!(text.find("Türkiye").unwrap() < text.find("Japan").unwrap());
        assert!(text.contains("1 more have a prefix that does not name a country"));
        assert!(text.contains("3  *DEMO*  Sample conference\n      Türkiye 2, Japan 1"), "{text}");
        assert!(!text.contains("  1  K7DEMO-R"));

        // Ranked by share, small countries drop out.
        let text = render_density(&stations, &summary, DensitySort::Share, 10, 0);
        assert!(!text.contains("(67%)"), "{text}");
        assert!(text.contains("20 or more stations on"));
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
