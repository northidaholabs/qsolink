//! One EchoLink station: owns the two UDP ports and holds at most one contact at a time.

use crate::gsm;
use crate::packets::{self, Audio, Control};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub ip: String,
    pub audio_port: u16,
    pub control_port: u16,
}

impl Peer {
    pub fn new(ip: &str) -> Self {
        Self::with_base(ip, 5198)
    }
    pub fn with_base(ip: &str, base_port: u16) -> Self {
        Peer { ip: ip.to_string(), audio_port: base_port, control_port: base_port + 1 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Idle,
    Connecting(Peer),
    Connected(Peer),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    /// We hung up.
    Local,
    /// The other station hung up or refused.
    Remote,
    /// Nothing came back while connecting.
    NoAnswer,
    /// The other station went quiet.
    TimedOut,
}

#[derive(Debug, Clone)]
pub struct Identity {
    pub callsign: String,
    pub name: String,
    pub info: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    State(State, Option<EndReason>),
    RemoteStation { callsign: String, name: String },
    Info(String),
    Chat(String),
    /// 640 samples of received audio (80 ms at 8 kHz).
    Audio(Vec<i16>),
    Receiving(bool),
}

pub const CONNECT_RETRY: Duration = Duration::from_secs(2);
pub const KEEP_ALIVE: Duration = Duration::from_secs(10);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
pub const SILENCE_TIMEOUT: Duration = Duration::from_secs(50);

enum Msg {
    Control(Vec<u8>, String),
    Audio(Vec<u8>, String),
    Connect(Peer),
    Disconnect,
    SendAudio(Vec<i16>),
    SendChat(String),
    SetIdentity(Identity),
    SetAcceptIncoming(bool),
    Stop,
}

/// Handle to a running station. Dropping it stops the station.
pub struct Node {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Node {
    /// Bind `base_port` (audio) and `base_port + 1` (control) and start. Events arrive on a
    /// background thread. `incoming_base_port` is where replies to an incoming caller go; the
    /// protocol fixes it at 5198.
    pub fn start(
        identity: Identity,
        base_port: u16,
        incoming_base_port: u16,
        on_event: impl Fn(Event) + Send + 'static,
    ) -> std::io::Result<Node> {
        let audio = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, base_port))?;
        let control = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, base_port + 1))?;
        let (tx, rx) = mpsc::channel::<Msg>();
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();

        for (socket, is_control) in [(audio.try_clone()?, false), (control.try_clone()?, true)] {
            socket.set_read_timeout(Some(Duration::from_millis(200)))?;
            let (tx, stop) = (tx.clone(), stop.clone());
            threads.push(thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while !stop.load(Ordering::Relaxed) {
                    if let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buf) {
                        let ip = from.ip().to_string();
                        let msg = if is_control { Msg::Control(buf[..n].to_vec(), ip) } else { Msg::Audio(buf[..n].to_vec(), ip) };
                        if tx.send(msg).is_err() {
                            break;
                        }
                    }
                }
            }));
        }

        let mut worker = Worker {
            audio,
            control,
            identity,
            incoming_base_port,
            accept_incoming: false,
            state: State::Idle,
            connect_started: Instant::now(),
            last_sdes_sent: Instant::now(),
            last_heard: Instant::now(),
            last_audio: Instant::now(),
            receiving: false,
            tx_sequence: 0,
            encoder: gsm::Encoder::new(),
            decoder: gsm::Decoder::new(),
            emit: Box::new(on_event),
        };
        threads.push(thread::spawn(move || loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    worker.shutdown();
                    break;
                }
                Ok(msg) => worker.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
            }
            worker.tick();
        }));

        Ok(Node { tx, stop, threads })
    }

    pub fn connect(&self, peer: Peer) {
        let _ = self.tx.send(Msg::Connect(peer));
    }
    pub fn disconnect(&self) {
        let _ = self.tx.send(Msg::Disconnect);
    }
    /// Send 640 samples (80 ms at 8 kHz) as one voice packet.
    pub fn send_audio(&self, samples: Vec<i16>) {
        let _ = self.tx.send(Msg::SendAudio(samples));
    }
    pub fn send_chat(&self, message: &str) {
        let _ = self.tx.send(Msg::SendChat(message.to_string()));
    }
    pub fn set_identity(&self, identity: Identity) {
        let _ = self.tx.send(Msg::SetIdentity(identity));
    }
    pub fn set_accept_incoming(&self, accept: bool) {
        let _ = self.tx.send(Msg::SetAcceptIncoming(accept));
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

struct Worker {
    audio: UdpSocket,
    control: UdpSocket,
    identity: Identity,
    incoming_base_port: u16,
    accept_incoming: bool,
    state: State,
    connect_started: Instant,
    last_sdes_sent: Instant,
    last_heard: Instant,
    last_audio: Instant,
    receiving: bool,
    tx_sequence: u16,
    encoder: gsm::Encoder,
    decoder: gsm::Decoder,
    emit: Box<dyn Fn(Event) + Send>,
}

fn addr(ip: &str, port: u16) -> Option<SocketAddrV4> {
    ip.parse::<Ipv4Addr>().ok().map(|a| SocketAddrV4::new(a, port))
}

impl Worker {
    fn set_state(&mut self, new: State, reason: Option<EndReason>) {
        self.state = new.clone();
        if new == State::Idle {
            if self.receiving {
                self.receiving = false;
                (self.emit)(Event::Receiving(false));
            }
            self.encoder = gsm::Encoder::new();
            self.decoder = gsm::Decoder::new();
        }
        (self.emit)(Event::State(new, reason));
    }

    fn send_sdes(&mut self, p: &Peer) {
        if let Some(to) = addr(&p.ip, p.control_port) {
            let _ = self.control.send_to(&packets::sdes(&self.identity.callsign, &self.identity.name), to);
        }
        self.last_sdes_sent = Instant::now();
    }

    fn send_bye(&self, p: &Peer) {
        if let Some(to) = addr(&p.ip, p.control_port) {
            let _ = self.control.send_to(&packets::bye(), to);
        }
    }

    fn send_audio_port(&self, p: &Peer, data: &[u8]) {
        if let Some(to) = addr(&p.ip, p.audio_port) {
            let _ = self.audio.send_to(data, to);
        }
    }

    fn become_connected(&mut self, p: Peer, callsign: String, name: String) {
        self.last_heard = Instant::now();
        self.tx_sequence = 0;
        self.set_state(State::Connected(p.clone()), None);
        (self.emit)(Event::RemoteStation { callsign, name });
        self.send_audio_port(&p, &packets::info(&self.identity.info));
    }

    fn shutdown(&mut self) {
        if let State::Connecting(p) | State::Connected(p) = self.state.clone() {
            self.send_bye(&p);
        }
        self.state = State::Idle;
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Control(data, ip) => self.control_received(&data, &ip),
            Msg::Audio(data, ip) => self.audio_received(&data, &ip),
            Msg::Connect(peer) => {
                if self.state == State::Idle {
                    self.connect_started = Instant::now();
                    self.set_state(State::Connecting(peer.clone()), None);
                    self.send_sdes(&peer);
                }
            }
            Msg::Disconnect => {
                if let State::Connecting(p) | State::Connected(p) = self.state.clone() {
                    self.send_bye(&p);
                    self.send_bye(&p);
                    self.set_state(State::Idle, Some(EndReason::Local));
                }
            }
            Msg::SendAudio(samples) => {
                if let State::Connected(p) = self.state.clone() {
                    if samples.len() == packets::SAMPLES_PER_PACKET {
                        let mut frames = Vec::with_capacity(132);
                        for f in samples.chunks_exact(160) {
                            frames.extend_from_slice(&self.encoder.encode(f));
                        }
                        self.send_audio_port(&p, &packets::voice(self.tx_sequence, &frames));
                        self.tx_sequence = self.tx_sequence.wrapping_add(1);
                    }
                }
            }
            Msg::SendChat(message) => {
                if let State::Connected(p) = self.state.clone() {
                    self.send_audio_port(&p, &packets::chat(&self.identity.callsign, &message));
                }
            }
            Msg::SetIdentity(identity) => self.identity = identity,
            Msg::SetAcceptIncoming(accept) => self.accept_incoming = accept,
            Msg::Stop => {}
        }
    }

    fn control_received(&mut self, data: &[u8], ip: &str) {
        let packet = packets::classify_control(data);
        match self.state.clone() {
            State::Connecting(p) if p.ip == ip => match packet {
                Control::Sdes { callsign, name } => self.become_connected(p, callsign, name),
                Control::Bye => self.set_state(State::Idle, Some(EndReason::Remote)),
                Control::Other => {}
            },
            State::Connected(p) if p.ip == ip => match packet {
                Control::Sdes { callsign, name } => {
                    self.last_heard = Instant::now();
                    (self.emit)(Event::RemoteStation { callsign, name });
                }
                Control::Bye => self.set_state(State::Idle, Some(EndReason::Remote)),
                Control::Other => {}
            },
            State::Idle => {
                if let Control::Sdes { callsign, name } = packet {
                    let caller = Peer::with_base(ip, self.incoming_base_port);
                    if self.accept_incoming {
                        self.send_sdes(&caller);
                        self.become_connected(caller, callsign, name);
                    } else {
                        self.send_bye(&caller);
                    }
                }
            }
            // Busy with someone else: turn the caller away.
            _ => {
                if let Control::Sdes { .. } = packet {
                    self.send_bye(&Peer::with_base(ip, self.incoming_base_port));
                }
            }
        }
    }

    fn audio_received(&mut self, data: &[u8], ip: &str) {
        match &self.state {
            State::Connected(p) if p.ip == ip => {}
            _ => return,
        }
        match packets::classify_audio(data) {
            Audio::Gsm { frames, .. } => {
                let mut pcm = Vec::with_capacity(packets::SAMPLES_PER_PACKET);
                for f in frames.chunks_exact(33) {
                    pcm.extend_from_slice(&self.decoder.decode(f).unwrap_or([0; 160]));
                }
                self.last_audio = Instant::now();
                if !self.receiving {
                    self.receiving = true;
                    (self.emit)(Event::Receiving(true));
                }
                (self.emit)(Event::Audio(pcm));
            }
            Audio::Info(text) => (self.emit)(Event::Info(text)),
            Audio::Chat(text) => (self.emit)(Event::Chat(text)),
            Audio::UnsupportedVoice { .. } | Audio::Other => {}
        }
    }

    fn tick(&mut self) {
        match self.state.clone() {
            State::Idle => {}
            State::Connecting(p) => {
                if self.connect_started.elapsed() > CONNECT_TIMEOUT {
                    self.set_state(State::Idle, Some(EndReason::NoAnswer));
                } else if self.last_sdes_sent.elapsed() >= CONNECT_RETRY {
                    self.send_sdes(&p);
                }
            }
            State::Connected(p) => {
                if self.last_heard.elapsed() > SILENCE_TIMEOUT {
                    self.send_bye(&p);
                    self.set_state(State::Idle, Some(EndReason::TimedOut));
                    return;
                }
                if self.last_sdes_sent.elapsed() >= KEEP_ALIVE {
                    self.send_sdes(&p);
                }
                if self.receiving && self.last_audio.elapsed() > Duration::from_millis(300) {
                    self.receiving = false;
                    self.decoder = gsm::Decoder::new();
                    (self.emit)(Event::Receiving(false));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    fn id(call: &str, name: &str, info: &str) -> Identity {
        Identity { callsign: call.into(), name: name.into(), info: info.into() }
    }

    fn start(identity: Identity, base: u16, incoming: u16) -> (Node, Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let node = Node::start(identity, base, incoming, move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        (node, rx)
    }

    /// Wait for the first event `pick` accepts.
    fn wait<T>(rx: &Receiver<Event>, what: &str, pick: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(e) = rx.recv_timeout(Duration::from_millis(100)) {
                if let Some(v) = pick(&e) {
                    return v;
                }
            }
        }
        panic!("timed out waiting for {what}");
    }

    /// Two stations on this machine, on test ports, having a real contact over UDP.
    #[test]
    fn connect_talk_chat_and_hang_up() {
        let (a, a_rx) = start(id("TEST1", "Alice", "Station TEST1"), 35198, 5198);
        let (b, b_rx) = start(id("TEST2", "Bob", "Station TEST2\nSecond line"), 36198, 35198);
        b.set_accept_incoming(true);
        thread::sleep(Duration::from_millis(50));

        a.connect(Peer::with_base("127.0.0.1", 36198));
        wait(&a_rx, "A connected", |e| matches!(e, Event::State(State::Connected(_), _)).then_some(()));
        let who = wait(&a_rx, "A learned who answered", |e| match e {
            Event::RemoteStation { callsign, name } => Some((callsign.clone(), name.clone())),
            _ => None,
        });
        assert_eq!(who, ("TEST2".to_string(), "Bob".to_string()));
        let info = wait(&a_rx, "A got B's info", |e| if let Event::Info(t) = e { Some(t.clone()) } else { None });
        assert_eq!(info, "Station TEST2\nSecond line");
        wait(&b_rx, "B connected", |e| matches!(e, Event::State(State::Connected(_), _)).then_some(()));

        a.send_chat("hello there");
        let mut sent: Vec<i16> = Vec::new();
        for p in 0..10 {
            let block: Vec<i16> = (0..640)
                .map(|n| (8000.0 * (2.0 * std::f64::consts::PI * 700.0 * (p * 640 + n) as f64 / 8000.0).sin()) as i16)
                .collect();
            sent.extend_from_slice(&block);
            a.send_audio(block);
        }
        let mut received: Vec<i16> = Vec::new();
        let mut chat = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while (received.len() < 6400 || chat.is_none()) && Instant::now() < deadline {
            match b_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Audio(pcm)) => received.extend_from_slice(&pcm),
                Ok(Event::Chat(text)) => chat = Some(text),
                _ => {}
            }
        }
        assert_eq!(chat.as_deref(), Some("TEST1>hello there"));
        assert_eq!(received.len(), 6400);
        let rms = |x: &[i16]| (x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
        let ratio = rms(&received[1600..]) / rms(&sent[1600..]);
        assert!(ratio > 0.6 && ratio < 1.6, "level ratio {ratio}");

        a.disconnect();
        let reason = wait(&b_rx, "B saw the hang-up", |e| match e {
            Event::State(State::Idle, reason) => Some(*reason),
            _ => None,
        });
        assert_eq!(reason, Some(EndReason::Remote));
    }

    #[test]
    fn caller_is_turned_away_when_not_accepting() {
        let (a, a_rx) = start(id("TEST1", "A", ""), 37198, 5198);
        let (_b, _b_rx) = start(id("TEST2", "B", ""), 38198, 37198);
        a.connect(Peer::with_base("127.0.0.1", 38198));
        let reason = wait(&a_rx, "refusal", |e| match e {
            Event::State(State::Idle, reason) => Some(*reason),
            _ => None,
        });
        assert_eq!(reason, Some(EndReason::Remote));
    }
}
