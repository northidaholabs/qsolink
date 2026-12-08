//! Who is connected to what, read from the directory's description text.
//!
//! A station in a contact has its description replaced with "In Conference NAME", where NAME is
//! a conference (`*NAME*`), another station's callsign, or `IRLP nnnn`. Most conference servers
//! also end their own description with a head count, `[n/max]` or `[n]`. Descriptions are cut to
//! 27 characters, so long conference names arrive without their closing star.

use crate::directory::{Station, Status};
use std::collections::{BTreeMap, HashMap};

/// What a station's description says it is connected to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A station, by callsign as written. `complete` is false when the name looks cut off.
    Station { name: String, complete: bool },
    /// An IRLP node or reflector, by number.
    Irlp(String),
}

/// Read "In Conference NAME" out of a description.
pub fn connected_to(description: &str) -> Option<Target> {
    const PREFIX: &str = "in conference";
    let text = description.trim();
    if text.len() < PREFIX.len() || !text.is_char_boundary(PREFIX.len()) || !text[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    let rest = strip_ordinal(text[PREFIX.len()..].trim());
    if rest.is_empty() {
        return None;
    }
    if rest.len() >= 4 && rest.is_char_boundary(4) && rest[..4].eq_ignore_ascii_case("irlp") {
        let number: String = rest[4..].chars().filter(|c| c.is_ascii_digit()).collect();
        return if number.is_empty() { None } else { Some(Target::Irlp(number)) };
    }
    if let Some(inner) = rest.strip_prefix('*') {
        return Some(match inner.find('*') {
            Some(end) => Target::Station { name: format!("*{}*", inner[..end].to_uppercase()), complete: true },
            None => Target::Station { name: format!("*{}", inner.trim_end().to_uppercase()), complete: false },
        });
    }
    let name = rest.split_whitespace().next()?.to_uppercase();
    Some(Target::Station { name, complete: true })
}

/// Drop a trailing " (1)" style marker.
fn strip_ordinal(text: &str) -> &str {
    let trimmed = text.trim_end();
    if let Some(open) = trimmed.rfind('(') {
        let inner = &trimmed[open + 1..];
        if let Some(digits) = inner.strip_suffix(')') {
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                return trimmed[..open].trim_end();
            }
        }
    }
    trimmed
}

/// The head count a station publishes at the end of its own description: `[n/max]` or `[n]`.
pub fn published_count(description: &str) -> Option<(u32, Option<u32>)> {
    let text = description.trim_end();
    let inner = text.strip_suffix(']')?;
    let inner = &inner[inner.rfind('[')? + 1..];
    let mut parts = inner.splitn(2, '/');
    let count = parts.next()?.trim().parse().ok()?;
    let capacity = match parts.next() {
        Some(max) => Some(max.trim().parse().ok()?),
        None => None,
    };
    Some((count, capacity))
}

/// One station and what the directory shows about who is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub station: Station,
    /// Callsigns whose description says they are connected to this station.
    pub members: Vec<String>,
    /// The station's own published head count and capacity, if it gives one.
    pub published: Option<(u32, Option<u32>)>,
}

impl Activity {
    /// Best head count: the published figure or the listed members, whichever is larger.
    pub fn count(&self) -> u32 {
        (self.members.len() as u32).max(self.published.map(|p| p.0).unwrap_or(0))
    }

    pub fn busy(&self) -> bool {
        self.station.status == Status::Busy
    }
}

/// Activity across a whole listing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Stations with someone connected or marked busy, most occupied first.
    pub active: Vec<Activity>,
    /// IRLP node number to the callsigns connected to it.
    pub irlp: BTreeMap<String, Vec<String>>,
    /// Stations whose target is not in the listing.
    pub unresolved: usize,
}

pub fn summarize(stations: &[Station]) -> Summary {
    let index: HashMap<String, usize> = stations.iter().enumerate().map(|(i, s)| (s.callsign.to_uppercase(), i)).collect();
    let mut members: HashMap<usize, Vec<String>> = HashMap::new();
    let mut summary = Summary::default();
    for station in stations {
        match connected_to(&station.description) {
            Some(Target::Irlp(number)) => summary.irlp.entry(number).or_default().push(station.callsign.clone()),
            Some(Target::Station { name, complete }) => match resolve(&name, complete, &index) {
                Some(i) => members.entry(i).or_default().push(station.callsign.clone()),
                None => summary.unresolved += 1,
            },
            None => {}
        }
    }
    for (i, station) in stations.iter().enumerate() {
        let mut listed = members.remove(&i).unwrap_or_default();
        listed.sort();
        let activity = Activity { station: station.clone(), members: listed, published: published_count(&station.description) };
        if activity.count() > 0 || activity.busy() {
            summary.active.push(activity);
        }
    }
    summary.active.sort_by(|a, b| b.count().cmp(&a.count()).then_with(|| a.station.callsign.cmp(&b.station.callsign)));
    summary
}

/// Find the station a name points at. A cut-off name matches only if exactly one callsign starts with it.
fn resolve(name: &str, complete: bool, index: &HashMap<String, usize>) -> Option<usize> {
    if let Some(&i) = index.get(name) {
        return Some(i);
    }
    if complete {
        return None;
    }
    let mut hits = index.iter().filter(|(callsign, _)| callsign.starts_with(name)).map(|(_, &i)| i);
    match (hits.next(), hits.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station(callsign: &str, description: &str, busy: bool) -> Station {
        Station {
            callsign: callsign.into(),
            description: description.into(),
            status: if busy { Status::Busy } else { Status::Online },
            time: "07:00".into(),
            node_id: 1,
            ip: "192.0.2.1".into(),
        }
    }

    fn named(name: &str) -> Option<Target> {
        Some(Target::Station { name: name.into(), complete: true })
    }

    #[test]
    fn reads_targets() {
        assert_eq!(connected_to("In Conference *DEMO*"), named("*DEMO*"));
        assert_eq!(connected_to("In Conference*DEMO*"), named("*DEMO*"));
        assert_eq!(connected_to("in conference *demo* (1)"), named("*DEMO*"));
        assert_eq!(connected_to("In Conference K7DEMO-R"), named("K7DEMO-R"));
        assert_eq!(connected_to("In Conference IRLP 9208"), Some(Target::Irlp("9208".into())));
        assert_eq!(connected_to("In Conference *LONGNAME (1)"), Some(Target::Station { name: "*LONGNAME".into(), complete: false }));
        assert_eq!(connected_to("Moscow, ID 146.820"), None);
        assert_eq!(connected_to("In Conference"), None);
        assert_eq!(connected_to("In Conférence"), None);
    }

    #[test]
    fn reads_published_counts() {
        assert_eq!(published_count("Sample conference [26/150]"), Some((26, Some(150))));
        assert_eq!(published_count("145.045MHz Somewhere [3]"), Some((3, None)));
        assert_eq!(published_count("Emergency Comms [0/200] "), Some((0, Some(200))));
        assert_eq!(published_count("Moscow, ID [PL 103.5]"), None);
        assert_eq!(published_count("Moscow, ID"), None);
    }

    #[test]
    fn summarizes_a_listing() {
        let stations = [
            station("*DEMO*", "Sample conference [5/100]", false),
            station("*LONGNAMEDEMO*", "Another one", false),
            station("K7DEMO-R", "Moscow, ID 146.820", true),
            station("W7DEMO-R", "In Conference *DEMO*", true),
            station("N7DEMO-L", "In Conference *DEMO* (1)", false),
            station("N0CALL", "In Conference K7DEMO-R", true),
            station("AA7DEMO-L", "In Conference *LONGNAMEDE", false),
            station("KE7DEMO-R", "In Conference IRLP 9208", false),
            station("WA7DEMO-R", "In Conference *GONE*", false),
            station("VK3DEMO", "Melbourne", false),
        ];
        let summary = summarize(&stations);
        let demo = &summary.active[0];
        assert_eq!(demo.station.callsign, "*DEMO*");
        assert_eq!(demo.count(), 5);
        assert_eq!(demo.members, ["N7DEMO-L", "W7DEMO-R"]);
        let by_call = |c: &str| summary.active.iter().find(|a| a.station.callsign == c);
        assert_eq!(by_call("K7DEMO-R").unwrap().members, ["N0CALL"]);
        assert_eq!(by_call("*LONGNAMEDEMO*").unwrap().members, ["AA7DEMO-L"]);
        assert!(by_call("VK3DEMO").is_none());
        // Busy with nobody listed still counts as active, with a head count of zero.
        assert_eq!(by_call("W7DEMO-R").unwrap().count(), 0);
        assert_eq!(summary.irlp["9208"], ["KE7DEMO-R"]);
        assert_eq!(summary.unresolved, 1);
    }
}
