# Provenance

QSOLink talks to the EchoLink network for interoperability. This file records how the
knowledge of the network's protocols was obtained.

## What this repository does not contain

- No Synergenics source code, binaries, artwork or documentation.
- No code from SvxLink or any other EchoLink client.
- No code from any GSM codec library.

## How the protocol knowledge was obtained

**Wire formats.** The directory commands, the control packets (SDES and BYE), the voice, info
and chat packets, the ports and the timings were learned by reading the public source of
SvxLink's `echolib` (GPL), which has interoperated with EchoLink for many years. Only facts were
taken: byte values, field order, literal strings and timing constants. The Swift code here was
written from those facts, not translated from that source.

**Directory reply.** The shape of the station list reply was confirmed with one unauthenticated
request to a public directory server on 7 December 2026, which returned the "not logged in"
message. A copy of that reply is used in the tests.

**GSM 06.10 codec.** Written in Swift from the published ETSI full-rate algorithm (EN 300 961),
using the standard's tables. The decoder was checked against ffmpeg's GSM decoder and matches
it sample for sample on the test material. ffmpeg is used only as a test oracle and is not a
dependency.

**Station positions.** The table layout of the public Link Status page at echolink.org was read
from the page as served on 7 December 2026.

**The official Windows client.** Its installer was looked at once to confirm what it was (file
type, version resource and code signature). It was not run, disassembled or decompiled, and
nothing in this repository comes from it.

## What has been verified, and how

| Behaviour | Verified by |
| --- | --- |
| GSM decode | Bit-exact against ffmpeg |
| GSM encode | Decoded by ffmpeg and compared with the input |
| Packet layouts | Unit tests against the documented byte layouts |
| Connect, talk, chat, hang up | Two instances exchanging real UDP on one machine |
| Directory "not logged in" reply | A captured reply from a live server |
| Directory sign-in and station list | Not yet verified on the live network |
| A contact with another station | Not yet verified on the live network |
