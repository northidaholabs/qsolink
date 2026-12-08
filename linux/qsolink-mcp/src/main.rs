//! qsolink-mcp: an MCP server (stdio) for looking at activity on the EchoLink network.
//!
//! It reads the public station list and never signs in, transmits, or connects to a station.
//! The directory only answers a machine that a signed-in EchoLink client is running on, so open
//! QSOLink (or another client) on the same network first.
//!
//! For a quick look without an MCP client: `qsolink-mcp scan '{"kind":"conference"}'`.

mod scan;

use echolink_core::activity::summarize;
use echolink_core::directory::{DirectoryClient, DirectoryError, Kind, Station, Status};
use scan::{Filter, Snapshot};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// The directory is a shared free service. Never ask it for the list more often than this.
const MIN_REFRESH_SECONDS: u64 = 180;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn cache_dir() -> PathBuf {
    let base = std::env::var_os("QSOLINK_CACHE_DIR").map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"))
            .join("qsolink")
    });
    let _ = std::fs::create_dir_all(&base);
    base
}

// MARK: the station list, kept on disk so every caller shares one refresh pace

struct List {
    taken: u64,
    stations: Vec<Station>,
    note: Option<String>,
}

fn clean(field: &str) -> String {
    field.replace(['\t', '\n', '\r'], " ")
}

fn save_list(taken: u64, stations: &[Station]) {
    let mut text = format!("{taken}\n");
    for s in stations {
        let status = if s.status == Status::Busy { "busy" } else { "on" };
        text.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", clean(&s.callsign), clean(&s.description), status, clean(&s.time), s.node_id));
    }
    let _ = std::fs::write(cache_dir().join("scan-list.tsv"), text);
}

fn load_list() -> Option<(u64, Vec<Station>)> {
    let text = std::fs::read_to_string(cache_dir().join("scan-list.tsv")).ok()?;
    let mut lines = text.lines();
    let taken = lines.next()?.parse().ok()?;
    let stations = lines
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            (f.len() == 5).then(|| Station {
                callsign: f[0].into(),
                description: f[1].into(),
                status: if f[2] == "busy" { Status::Busy } else { Status::Online },
                time: f[3].into(),
                node_id: f[4].parse().unwrap_or(0),
                ip: String::new(),
            })
        })
        .collect();
    Some((taken, stations))
}

fn current_list() -> Result<List, String> {
    let cached = load_list();
    if let Some((taken, stations)) = &cached {
        if now().saturating_sub(*taken) < MIN_REFRESH_SECONDS {
            return Ok(List { taken: *taken, stations: stations.clone(), note: None });
        }
    }
    match DirectoryClient::default().stations() {
        Ok(listing) => {
            let taken = now();
            save_list(taken, &listing.stations);
            Ok(List { taken, stations: listing.stations, note: None })
        }
        Err(DirectoryError::NotLoggedIn) => Err("The EchoLink directory would not give out the station list. It only answers a network that a signed-in EchoLink client is on. Open QSOLink, sign in, and try again.".into()),
        Err(error) => match cached {
            Some((taken, stations)) => Ok(List { taken, stations, note: Some(format!("Could not refresh the list ({error}). This is the last copy.")) }),
            None => Err(format!("Could not reach the EchoLink directory: {error}")),
        },
    }
}

// MARK: the watch baseline

fn save_baseline(taken: u64, snapshot: &Snapshot) {
    let mut text = format!("{taken}\n");
    for (callsign, (count, members)) in snapshot {
        let members: Vec<&str> = members.iter().map(String::as_str).collect();
        text.push_str(&format!("{}\t{}\t{}\n", clean(callsign), count, members.join(",")));
    }
    let _ = std::fs::write(cache_dir().join("scan-baseline.tsv"), text);
}

fn load_baseline() -> Option<(u64, Snapshot)> {
    let text = std::fs::read_to_string(cache_dir().join("scan-baseline.tsv")).ok()?;
    let mut lines = text.lines();
    let taken = lines.next()?.parse().ok()?;
    let snapshot = lines
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            (f.len() == 3).then(|| {
                let members: BTreeSet<String> = f[2].split(',').filter(|m| !m.is_empty()).map(String::from).collect();
                (f[0].to_string(), (f[1].parse().unwrap_or(0), members))
            })
        })
        .collect();
    Some((taken, snapshot))
}

// MARK: tools

fn filter_from(args: &Value) -> Result<Filter, String> {
    let kind = match args["kind"].as_str().unwrap_or("any") {
        "any" | "" => None,
        "conference" => Some(Kind::Conference),
        "repeater" => Some(Kind::Repeater),
        "link" => Some(Kind::Link),
        "user" => Some(Kind::User),
        other => return Err(format!("Unknown kind \"{other}\". Use any, conference, repeater, link or user.")),
    };
    let callsigns = args["callsigns"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(|c| c.trim().to_uppercase()).filter(|c| !c.is_empty()).collect()).unwrap_or_default();
    Ok(Filter { kind, search: args["search"].as_str().unwrap_or("").trim().to_lowercase(), callsigns })
}

fn limit_from(args: &Value) -> usize {
    args["limit"].as_u64().unwrap_or(20).clamp(1, 200) as usize
}

fn tool_scan(args: &Value) -> Result<String, String> {
    let filter = filter_from(args)?;
    let list = current_list()?;
    let summary = summarize(&list.stations);
    let min_count = args["min_count"].as_u64().unwrap_or(1) as u32;
    let mut text = scan::render_scan(&list.stations, &summary, &filter, min_count, limit_from(args), now().saturating_sub(list.taken));
    if let Some(note) = list.note {
        text.push_str(&format!("\n{note}\n"));
    }
    Ok(text)
}

fn tool_scan_watch(args: &Value) -> Result<String, String> {
    let filter = filter_from(args)?;
    let list = current_list()?;
    let current = scan::snapshot(&summarize(&list.stations));
    let baseline = if args["reset"].as_bool().unwrap_or(false) { None } else { load_baseline() };
    let Some((since, before)) = baseline else {
        save_baseline(list.taken, &current);
        return Ok(format!(
            "Watch started: {} stations have someone connected. Ask again in a few minutes to see what changed.\n",
            current.len()
        ));
    };
    if since >= list.taken {
        let wait = MIN_REFRESH_SECONDS.saturating_sub(now().saturating_sub(list.taken));
        return Ok(format!("Nothing new yet. The list is refreshed at most every {} minutes; the next look is possible in about {wait} seconds.\n", MIN_REFRESH_SECONDS / 60));
    }
    let all = scan::changes(&before, &current);
    let mut text = scan::render_changes(&all, &list.stations, &filter, limit_from(args), list.taken - since);
    if let Some(note) = list.note {
        text.push_str(&format!("\n{note}\n"));
    }
    save_baseline(list.taken, &current);
    Ok(text)
}

fn call_tool(name: &str, args: &Value) -> Result<String, String> {
    match name {
        "scan" => tool_scan(args),
        "scan_watch" => tool_scan_watch(args),
        other => Err(format!("Unknown tool \"{other}\".")),
    }
}

fn tool_list() -> Value {
    let set = json!({
        "kind": { "type": "string", "enum": ["any", "conference", "repeater", "link", "user"], "description": "Only this kind of station. Default any." },
        "search": { "type": "string", "description": "Text to find in the callsign or description, such as a place or a net name." },
        "callsigns": { "type": "array", "items": { "type": "string" }, "description": "Only these stations. Conference names work with or without the stars." },
        "limit": { "type": "integer", "description": "Most rows to return. Default 20." }
    });
    let mut scan_props = set.clone();
    scan_props["min_count"] = json!({ "type": "integer", "description": "Smallest head count to include. Default 1. Use 0 to include stations marked busy with nobody listed." });
    let mut watch_props = set;
    watch_props["reset"] = json!({ "type": "boolean", "description": "Forget the earlier look and start the watch again from now." });
    json!([
        {
            "name": "scan",
            "description": "Scan the EchoLink station list for activity: which conferences, repeaters and links have stations connected right now, ranked by head count, with the callsigns connected to each. Read-only. Shows presence, not audio: it cannot tell whether anyone is talking. Needs a signed-in EchoLink client (QSOLink) open on the same network. The list is refreshed at most every 3 minutes.",
            "inputSchema": { "type": "object", "properties": scan_props },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        },
        {
            "name": "scan_watch",
            "description": "Report what changed on EchoLink since the last time this was asked: stations that picked up or lost connections, and who joined or left each. The first call starts the watch; later calls compare against the previous one. Read-only. Calls less than 3 minutes apart see the same list.",
            "inputSchema": { "type": "object", "properties": watch_props },
            "annotations": { "readOnlyHint": true, "openWorldHint": true }
        }
    ])
}

// MARK: MCP over stdio (one JSON-RPC message per line)

fn handle(message: &Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let result = match message["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "qsolink", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Looks at activity on the EchoLink amateur radio network. Read-only: it never connects or transmits. Callsigns in results are other operators' stations."
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let params = &message["params"];
            let outcome = call_tool(params["name"].as_str().unwrap_or(""), &params["arguments"]);
            let (text, failed) = match outcome {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
        }
        _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(tool) = args.first() {
        let input = args.get(1).map(|a| serde_json::from_str(a).unwrap_or(Value::Null)).unwrap_or(Value::Null);
        match call_tool(tool, &input) {
            Ok(text) => print!("{text}"),
            Err(text) => {
                eprintln!("{text}");
                std::process::exit(1);
            }
        }
        return;
    }
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message),
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } })),
        };
        if let Some(reply) = reply {
            let mut out = stdout.lock();
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
}
