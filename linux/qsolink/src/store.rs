//! Things kept between runs: settings, the password (in the desktop keyring), the cache of
//! station positions, and the user's own position.

use echolink_core::linkstatus::{self, LinkInfo};
use gtk::glib;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const USER_AGENT: &str = "QSOLink/0.1 (+https://github.com/northidaholabs/qsolink)";

#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub callsign: String,
    pub name: String,
    pub location: String,
    pub accept_incoming: bool,
    pub map_view: bool,
    pub home_text: String,
    pub home: Option<(f64, f64)>,
}

fn config_file() -> PathBuf {
    let dir = glib::user_config_dir().join("qsolink");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("settings.ini")
}

impl Settings {
    pub fn load() -> Settings {
        let key = glib::KeyFile::new();
        let _ = key.load_from_file(config_file(), glib::KeyFileFlags::NONE);
        let text = |name: &str| key.string("station", name).map(|s| s.to_string()).unwrap_or_default();
        let lat = key.double("station", "home_lat").ok();
        let lon = key.double("station", "home_lon").ok();
        Settings {
            callsign: text("callsign"),
            name: text("name"),
            location: text("location"),
            accept_incoming: key.boolean("station", "accept_incoming").unwrap_or(false),
            map_view: key.boolean("station", "map_view").unwrap_or(false),
            home_text: text("home_text"),
            home: lat.zip(lon),
        }
    }

    pub fn save(&self) {
        let key = glib::KeyFile::new();
        key.set_string("station", "callsign", &self.callsign);
        key.set_string("station", "name", &self.name);
        key.set_string("station", "location", &self.location);
        key.set_boolean("station", "accept_incoming", self.accept_incoming);
        key.set_boolean("station", "map_view", self.map_view);
        key.set_string("station", "home_text", &self.home_text);
        if let Some((lat, lon)) = self.home {
            key.set_double("station", "home_lat", lat);
            key.set_double("station", "home_lon", lon);
        }
        let _ = key.save_to_file(config_file());
    }
}

// MARK: password, in the desktop keyring (GNOME Keyring, KWallet) through libsecret

fn schema() -> libsecret::Schema {
    libsecret::Schema::new(
        "org.northidaholabs.QSOLink",
        libsecret::SchemaFlags::NONE,
        HashMap::from([("callsign", libsecret::SchemaAttributeType::String)]),
    )
}

pub fn load_password(callsign: &str) -> Option<String> {
    libsecret::password_lookup_sync(Some(&schema()), HashMap::from([("callsign", callsign)]), gtk::gio::Cancellable::NONE)
        .ok()
        .flatten()
        .map(|s| s.to_string())
}

/// Returns false when there is no keyring to save to; the password then lasts for this run only.
pub fn save_password(callsign: &str, password: &str) -> bool {
    libsecret::password_store_sync(
        Some(&schema()),
        HashMap::from([("callsign", callsign)]),
        Some(libsecret::COLLECTION_DEFAULT),
        &format!("EchoLink password for {callsign}"),
        password,
        gtk::gio::Cancellable::NONE,
    )
    .is_ok()
}

// MARK: station positions

fn links_cache() -> PathBuf {
    let dir = glib::user_cache_dir().join("qsolink");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("links.tsv")
}

/// Cached positions and how old the cache is.
pub fn load_links_cache() -> (Vec<LinkInfo>, Duration) {
    let path = links_cache();
    let age = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .unwrap_or(Duration::MAX);
    let links = linkstatus::from_tsv(&std::fs::read_to_string(&path).unwrap_or_default());
    (links, age)
}

fn save_links_cache(links: &[LinkInfo]) {
    let _ = std::fs::write(links_cache(), linkstatus::to_tsv(links));
}

fn http_get(url: &str) -> Result<String, String> {
    ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())
}

/// Fetch every page of the Link Status table, one request at a time, and cache the result.
pub fn fetch_links() -> Result<Vec<LinkInfo>, String> {
    let first = http_get(&linkstatus::page_url(0))?;
    let mut by_call: HashMap<String, LinkInfo> = HashMap::new();
    for l in linkstatus::parse(&first) {
        by_call.insert(l.callsign.clone(), l);
    }
    for offset in linkstatus::offsets(&first).into_iter().take(40) {
        for l in linkstatus::parse(&http_get(&linkstatus::page_url(offset))?) {
            by_call.insert(l.callsign.clone(), l);
        }
    }
    let mut links: Vec<LinkInfo> = by_call.into_values().collect();
    links.sort_by(|a, b| a.callsign.cmp(&b.callsign));
    if !links.is_empty() {
        save_links_cache(&links);
    }
    Ok(links)
}

// MARK: the user's own position

/// Turn the Location text into coordinates with OpenStreetMap's Nominatim (one request).
pub fn geocode(text: &str) -> Option<(f64, f64)> {
    let query: String = text
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    let body = http_get(&format!("https://nominatim.openstreetmap.org/search?format=json&limit=1&q={query}")).ok()?;
    let field = |name: &str| -> Option<f64> {
        let key = format!("\"{name}\":\"");
        let from = body.find(&key)? + key.len();
        let len = body[from..].find('"')?;
        body[from..from + len].parse().ok()
    };
    Some((field("lat")?, field("lon")?))
}

/// Great-circle distance in metres.
pub use echolink_core::linkstatus::distance_m;

/// "7.9 miles" or "12.7 km", by the user's locale.
pub fn format_distance(metres: f64) -> String {
    let lang = std::env::var("LC_MEASUREMENT").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let (value, unit) = if lang.contains("_US") || lang.contains("_GB") || lang.is_empty() || lang == "C" || lang.starts_with("C.") {
        (metres / 1609.344, "miles")
    } else {
        (metres / 1000.0, "km")
    };
    if value < 10.0 { format!("{value:.1} {unit}") } else { format!("{value:.0} {unit}") }
}
