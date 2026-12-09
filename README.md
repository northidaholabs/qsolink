# QSOLink

Native clients for the EchoLink network: one for the Mac, written in Swift, and one for Linux,
written in Rust with GTK. Each signs in to the EchoLink directory, lists the stations that are
on, connects to one, and passes voice and text chat. Each can also show links and repeaters on
a map.

<img src="docs/map.jpg" width="420" alt="QSOLink map view: repeaters and links around a home position, with counts, a band chart and the nearest stations underneath">

<img src="docs/linux-map.jpg" width="420" alt="QSOLink on Linux: the same map view in a GTK window">

The map view with sample stations, on the Mac and on Linux.

You need an amateur radio licence and a callsign validated at [echolink.org](https://www.echolink.org).

EchoLink is a registered trademark of Synergenics, LLC. QSOLink is an independent client. It is
not affiliated with or endorsed by Synergenics.

## Status

Early. The codec, packet formats and the two-station exchange are covered by tests. In
December 2026 the Mac client signed in to the live directory and passed audio both ways
through the EchoLink echo server. The Linux client has not been on the live network yet.
Expect rough edges, and please open an issue with what you find.

## Build and run on the Mac

Needs macOS 14 or later and Xcode 16 (Apple silicon or Intel).

    ./Scripts/make-app.sh
    open build/QSOLink.app

Run the tests with `swift test`.

To look at the window with sample stations and no sign-in:

    open --env QSOLINK_DEMO=1 build/QSOLink.app

Use `QSOLINK_DEMO=connected` to see the in-contact screen.

## Build and run on Linux

Needs Rust 1.92 or later, GTK 4.12, libadwaita 1.4, libshumate, GStreamer and libsecret. On
Fedora:

    sudo dnf install cargo gcc gtk4-devel libadwaita-devel libshumate-devel \
        gstreamer1-devel gstreamer1-plugins-base-devel libsecret-devel
    cd linux
    cargo run --release -p qsolink

Run the protocol tests with `cargo test` in `linux`. They need no GTK.

`QSOLINK_DEMO=1` and `QSOLINK_DEMO=connected` work the same way as on the Mac.

## Scanning for activity (MCP server)

`linux/qsolink-mcp` is a small MCP server that lets an assistant such as Claude look at what is
happening on the network. It builds on macOS and Linux and has two tools:

- `scan`: which conferences, repeaters and links have stations connected right now, ranked by
  head count, with the callsigns on each. It can be narrowed by kind, by text, or to a list of
  stations.
- Both tools take a region: a place ("Idaho", "Japan", "Moscow, ID"), or a point and a radius.
  A region scan covers links and repeaters, since only they publish a position. It also lists
  local stations that are themselves in a contact, with frequency, tone and distance.
- `scan_watch`: what changed since the last time it was asked, with who joined and who left.
- `scan_density`: where connection is concentrated right now. Counts the stations in a contact by country, read from the callsign prefix, and lists the conferences and links they gather on.

It is read-only. It never signs in, connects or transmits, and it does not ask for your
password. The directory only gives the station list to a network that a signed-in client is on,
so open QSOLink first. It shows who is connected, not whether anyone is talking. The list is
fetched at most once every 3 minutes.
Positions come from the public Link Status page and are kept for 12 hours in
`~/.cache/qsolink`.

    cd linux
    cargo build --release -p qsolink-mcp
    claude mcp add qsolink -- "$PWD/target/release/qsolink-mcp"

For a quick look from a terminal: `target/release/qsolink-mcp scan '{"kind":"conference"}'`.

## Using it

1. Enter your callsign, name, location and EchoLink password, then Sign In.
2. Pick a station and Connect, or press Test My Audio to reach the echo server, which plays
   back what you say.
3. Hold the Talk button, or tap Space to start and stop.

The toolbar switches between the station list and a map. The map shows links and repeaters
that publish a position, and a summary of whatever is in view: how many, which bands, and the
nearest to you.

## Things to know

- EchoLink is peer to peer over UDP ports 5198 and 5199. Most home routers pass the replies to
  calls you place. If every call ends in "no answer", forward those two ports to your computer.
  On Linux, also allow them through the firewall.
- The EchoLink directory protocol sends the password unencrypted. QSOLink stores it in your
  Keychain (Mac) or your login keyring (Linux) and sends it only to the directory servers.
- Incoming calls are refused unless you turn on "Answer incoming calls" in your station details.
- The microphone runs only while you are transmitting.
- Station positions come from the public Link Status page at echolink.org. They are cached for
  12 hours (`~/Library/Application Support/QSOLink/links.json` on the Mac,
  `~/.cache/qsolink/links.tsv` on Linux). Your own position is looked up once from your Location
  text, with Apple's geocoder on the Mac and OpenStreetMap's Nominatim on Linux.
- The Linux map uses OpenStreetMap tiles.
- Not built yet: EchoLink proxy support, Speex audio, favorites.

## Layout

- `Sources/EchoLinkKit` is the protocol, with no UI, and can be used on its own:
  - `GSM.swift`: GSM 06.10 full-rate codec. The decoder matches ffmpeg's bit for bit.
  - `Packets.swift`: control (SDES, BYE) and audio (voice, info, chat) packet formats.
  - `Directory.swift`: directory sign-in and station list over TCP 5200.
  - `Node.swift`: one station on UDP 5198 and 5199, one contact at a time.
  - `LinkStatus.swift`: positions and RF details of links and repeaters.
- `Sources/QSOLink` is the SwiftUI app.
- `Sources/eltool` encodes and decodes raw GSM files, for checking the codec against other tools.
- `Scripts/make-icon.swift` draws the icon; `Resources/AppIcon.icns` is its output.
- `linux/echolink-core` is the same protocol as a Rust crate with no dependencies.
- `linux/qsolink` is the GTK app.
- `linux/qsolink-mcp` is the MCP server.
- `testdata` holds GSM vectors that both codecs must reproduce byte for byte.

How the protocol knowledge was obtained is recorded in [PROVENANCE.md](PROVENANCE.md).

## License

Licensed under Apache-2.0. See `LICENSE`.
