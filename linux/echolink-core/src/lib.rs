//! EchoLink protocol core, with no UI and no dependencies beyond `std`.
//!
//! This is the Rust twin of the Swift `EchoLinkKit` in the same repository. The two are pinned
//! together by the shared codec vectors in `testdata/`.

pub mod activity;
pub mod directory;
pub mod gsm;
pub mod linkstatus;
pub mod node;
pub mod packets;
pub mod prefix;

/// EchoLink text is ISO 8859-1 on the wire.
pub(crate) fn to_latin1(s: &str) -> Vec<u8> {
    s.chars().map(|c| if (c as u32) < 256 { c as u32 as u8 } else { b'?' }).collect()
}

pub(crate) fn from_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}
