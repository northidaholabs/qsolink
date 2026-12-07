//! The EchoLink directory: sign-in and the station list, over TCP port 5200.

use crate::{from_latin1, to_latin1};
use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    User,
    Link,
    Repeater,
    Conference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Online,
    Busy,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Station {
    pub callsign: String,
    pub description: String,
    pub status: Status,
    pub time: String,
    pub node_id: u32,
    pub ip: String,
}

impl Station {
    pub fn kind(&self) -> Kind {
        if self.callsign.starts_with('*') {
            Kind::Conference
        } else if self.callsign.ends_with("-L") {
            Kind::Link
        } else if self.callsign.ends_with("-R") {
            Kind::Repeater
        } else {
            Kind::User
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub stations: Vec<Station>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectoryError {
    NotLoggedIn,
    IncorrectPassword,
    Rejected(String),
    BadFormat,
    Network(String),
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLoggedIn => write!(f, "The directory did not log you in. Check the password, and that your callsign is validated at echolink.org."),
            Self::IncorrectPassword => write!(f, "The directory server did not accept that password."),
            Self::Rejected(reply) => write!(f, "The directory server refused the sign-in ({reply})."),
            Self::BadFormat => write!(f, "The directory server sent a reply this app could not read."),
            Self::Network(why) => write!(f, "Could not reach the directory server: {why}"),
        }
    }
}

impl std::error::Error for DirectoryError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Online,
    Busy,
    Offline,
}

#[derive(Debug, Clone)]
pub struct DirectoryClient {
    pub servers: Vec<String>,
    pub port: u16,
}

impl Default for DirectoryClient {
    fn default() -> Self {
        DirectoryClient {
            servers: ["servers.echolink.org", "nasouth.echolink.org", "naeast.echolink.org", "backup.echolink.org"]
                .map(String::from)
                .to_vec(),
            port: 5200,
        }
    }
}

impl DirectoryClient {
    /// Tell the directory this station is online, busy or offline. `local_time` is "HH:MM".
    /// The password goes over the wire in the clear; that is how the directory protocol works.
    pub fn register(&self, callsign: &str, password: &str, presence: Presence, description: &str, local_time: &str) -> Result<(), DirectoryError> {
        let payload = registration_bytes(callsign, password, presence, description, local_time);
        let reply = self.first_server(|host| exchange(host, self.port, &payload, |d| d.len() >= 2))?;
        if reply.starts_with(b"OK") {
            Ok(())
        } else {
            Err(DirectoryError::Rejected(from_latin1(&reply).trim().to_string()))
        }
    }

    pub fn stations(&self) -> Result<Listing, DirectoryError> {
        let reply = self.first_server(|host| {
            exchange(host, self.port, b"s", |d| d.len() >= 3 && d[d.len().saturating_sub(8)..].windows(3).any(|w| w == b"+++"))
        })?;
        parse_listing(&reply)
    }

    fn first_server(&self, body: impl Fn(&str) -> Result<Vec<u8>, DirectoryError>) -> Result<Vec<u8>, DirectoryError> {
        let mut last = DirectoryError::Network("no servers configured".into());
        for host in &self.servers {
            match body(host) {
                Ok(reply) => return Ok(reply),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

pub fn registration_bytes(callsign: &str, password: &str, presence: Presence, description: &str, local_time: &str) -> Vec<u8> {
    let status = match presence {
        Presence::Online => format!("ONLINE3.38({local_time})"),
        Presence::Busy => format!("BUSY3.40({local_time})"),
        Presence::Offline => "OFF-V3.40".to_string(),
    };
    let short: String = description.chars().take(27).collect();
    let mut d = to_latin1(&format!("l{}", callsign.to_uppercase()));
    d.extend_from_slice(&[0xAC, 0xAC]);
    d.extend_from_slice(&to_latin1(password));
    d.extend_from_slice(&to_latin1(&format!("\r{status}\r{short}\r")));
    d
}

pub fn parse_listing(data: &[u8]) -> Result<Listing, DirectoryError> {
    let text = from_latin1(data);
    let mut lines: std::collections::VecDeque<&str> = text.split('\n').collect();
    if lines.pop_front() != Some("@@@") || lines.pop_front().is_none() {
        return Err(DirectoryError::BadFormat);
    }
    let mut stations = Vec::new();
    let mut message: Vec<String> = Vec::new();
    while lines.len() >= 4 {
        let call = lines.pop_front().unwrap();
        if call.starts_with("+++") {
            break;
        }
        if call == "." {
            continue;
        }
        let data_line = lines.pop_front().unwrap();
        let id = lines.pop_front().unwrap().trim_matches(' ').parse().unwrap_or(0);
        let ip = lines.pop_front().unwrap().trim_matches(' ').to_string();
        if call == " " {
            message.push(data_line.trim_matches(' ').to_string());
            continue;
        }
        let mut description = data_line;
        let mut status = Status::Unknown;
        let mut time = String::new();
        if let Some(bracket) = data_line.rfind('[') {
            description = &data_line[..bracket];
            let tail = &data_line[bracket + 1..];
            if tail.contains("ON") {
                status = Status::Online;
            } else if tail.contains("BUSY") {
                status = Status::Busy;
            }
            if let Some(space) = tail.find(' ') {
                time = tail[space + 1..].chars().take(5).collect();
            }
        }
        stations.push(Station {
            callsign: call.trim_matches(' ').to_string(),
            description: description.trim_matches(' ').to_string(),
            status,
            time,
            node_id: id,
            ip,
        });
    }
    let joined = message.iter().filter(|m| !m.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    if joined.starts_with("INCORRECT PASSWORD") {
        return Err(DirectoryError::IncorrectPassword);
    }
    if stations.is_empty() && joined.starts_with("NOT LOGGED IN") {
        return Err(DirectoryError::NotLoggedIn);
    }
    Ok(Listing { stations, message: joined })
}

/// Open a connection, send `payload`, and collect the reply until `done` says so or the server closes.
fn exchange(host: &str, port: u16, payload: &[u8], done: impl Fn(&[u8]) -> bool) -> Result<Vec<u8>, DirectoryError> {
    let net = |e: std::io::Error| DirectoryError::Network(e.to_string());
    let timeout = Duration::from_secs(15);
    let deadline = Instant::now() + timeout;
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(net)?
        .find(|a| a.is_ipv4())
        .ok_or_else(|| DirectoryError::Network(format!("no address for {host}")))?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(net)?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(net)?;
    stream.write_all(payload).map_err(net)?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if done(&buffer) {
                    break;
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if Instant::now() > deadline {
                    return Err(DirectoryError::Network("timed out".into()));
                }
            }
            Err(e) => return Err(net(e)),
        }
        if Instant::now() > deadline {
            return Err(DirectoryError::Network("timed out".into()));
        }
    }
    if buffer.is_empty() {
        Err(DirectoryError::Network("empty reply".into()))
    } else {
        Ok(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_bytes_layout() {
        let d = registration_bytes("n0call", "pw", Presence::Online, "Anytown, ID", "07:05");
        let mut expected = b"lN0CALL".to_vec();
        expected.extend_from_slice(&[0xAC, 0xAC]);
        expected.extend_from_slice(b"pw\rONLINE3.38(07:05)\rAnytown, ID\r");
        assert_eq!(d, expected);
        let off = registration_bytes("N0CALL", "pw", Presence::Offline, "x", "07:05");
        assert!(off.ends_with(b"pw\rOFF-V3.40\rx\r"));
    }

    #[test]
    fn not_logged_in_reply_as_the_real_server_sends_it() {
        // Captured from a directory server on 2026-12-07 (first two message entries).
        let reply = "@@@\n7\n \nNOT LOGGED IN                        \n    \n127.0.0.1\n \n                                     \n    \n127.0.0.1\n+++";
        assert_eq!(parse_listing(reply.as_bytes()), Err(DirectoryError::NotLoggedIn));
    }

    #[test]
    fn listing() {
        let reply = "@@@\n4\n \nWelcome\n    \n127.0.0.1\n*ECHOTEST*\nConference [BUSY 07:01]\n9999\n10.0.0.1\nW1DEMO-R\nSample City, CT [ON 06:59]\n123456\n10.0.0.2\nN0CALL\nAnytown [x] ID [ON 07:02]\n654321\n10.0.0.3\n+++";
        let l = parse_listing(reply.as_bytes()).unwrap();
        assert_eq!(l.message, "Welcome");
        assert_eq!(l.stations.iter().map(|s| s.callsign.as_str()).collect::<Vec<_>>(), ["*ECHOTEST*", "W1DEMO-R", "N0CALL"]);
        assert_eq!(l.stations.iter().map(|s| s.kind()).collect::<Vec<_>>(), [Kind::Conference, Kind::Repeater, Kind::User]);
        assert_eq!(l.stations[0].status, Status::Busy);
        assert_eq!(l.stations[1].status, Status::Online);
        assert_eq!(l.stations[1].time, "06:59");
        assert_eq!(l.stations[1].node_id, 123456);
        assert_eq!(l.stations[2].description, "Anytown [x] ID");
        assert_eq!(l.stations[2].ip, "10.0.0.3");
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(parse_listing(b"HTTP/1.1 400").is_err());
    }
}
