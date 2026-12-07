# QSOLink

A native Mac client for the EchoLink network, written in Swift. It signs in to the EchoLink
directory, lists the stations that are on, connects to one, and passes voice and text chat.
It can also show links and repeaters on a map.

<img src="docs/map.jpg" width="420" alt="QSOLink map view: repeaters and links around a home position, with counts, a band chart and the nearest stations underneath">

The map view, with sample stations.

You need an amateur radio licence and a callsign validated at [echolink.org](https://www.echolink.org).

EchoLink is a registered trademark of Synergenics, LLC. QSOLink is an independent client. It is
not affiliated with or endorsed by Synergenics.

## Status

Early. The codec, packet formats and the two-station exchange are covered by tests. As of
December 2026 it has not completed a contact on the live network, so expect rough edges and
please open an issue with what you find.

## Build and run

Needs macOS 14 or later and Xcode 16 (Apple silicon or Intel).

    ./Scripts/make-app.sh
    open build/QSOLink.app

Run the tests with `swift test`.

To look at the window with sample stations and no sign-in:

    open --env QSOLINK_DEMO=1 build/QSOLink.app

Use `QSOLINK_DEMO=connected` to see the in-contact screen.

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
  calls you place. If every call ends in "no answer", forward those two ports to your Mac.
- The EchoLink directory protocol sends the password unencrypted. QSOLink stores it in your
  Keychain and sends it only to the directory servers.
- Incoming calls are refused unless you turn on "Answer incoming calls" in your station details.
- The microphone runs only while you are transmitting.
- Station positions come from the public Link Status page at echolink.org. They are cached for
  12 hours in `~/Library/Application Support/QSOLink/links.json`. Your own position is looked up
  once from your Location text with Apple's geocoder.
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

How the protocol knowledge was obtained is recorded in [PROVENANCE.md](PROVENANCE.md).

## License

Licensed under Apache-2.0. See `LICENSE`.
