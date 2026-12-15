//! Wayland drag-and-drop (`wl_data_device` / `text/uri-list`) helpers.
//!
//! Parses RFC 2483 `text/uri-list` payloads into local [`PathBuf`]s so apps can
//! accept dropped `.iso`, `.img`, `.qcow2`, or folder paths safely.

use std::io::Read as _;
use std::path::PathBuf;

/// MIME type negotiated for local file drag-and-drop.
pub(crate) const URI_LIST_MIME: &str = "text/uri-list";

/// Upper bound on bytes read from a single drag-and-drop pipe (1 MiB).
const MAX_DND_BYTES: u64 = 1024 * 1024;

/// Read a `text/uri-list` payload from `reader` (bounded to 1 MiB) and parse
/// local `file://` URIs into [`PathBuf`]s.
pub(crate) fn read_uri_list(reader: impl std::io::Read) -> Vec<PathBuf> {
    let mut buf = Vec::new();
    let _ = reader.take(MAX_DND_BYTES).read_to_end(&mut buf);
    let raw = String::from_utf8_lossy(&buf);
    parse_uri_list(&raw)
}

/// Parse an RFC 2483 `text/uri-list` string into local filesystem paths.
///
/// Blank lines, `#` comments, and non-`file://` URIs are skipped. Percent-encoded
/// UTF-8 sequences (e.g. `%20`) are decoded.
pub fn parse_uri_list(raw: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(path) = parse_file_uri(trimmed) {
            paths.push(path);
        }
    }
    paths
}

fn parse_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // RFC 8089: `file:///abs/path` (empty authority) or `file://localhost/abs/path`.
    let encoded_path = if rest.starts_with('/') {
        rest
    } else if let Some(after_host) = rest.strip_prefix("localhost")
        && after_host.starts_with('/')
    {
        after_host
    } else {
        return None;
    };
    let decoded = percent_decode(encoded_path)?;
    if decoded.is_empty() {
        return None;
    }
    Some(PathBuf::from(decoded))
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_crlf_comments_and_percent_encoding() {
        let payload = "# comment line\r\n\
            file:///home/sid/My%20ISOs/mercury%20os.iso\r\n\
            \r\n\
            file://localhost/tmp/disk%2B1.qcow2\n\
            https://example.com/ignored.iso\n\
            file://remote-host/share/ignored.img\n";
        let paths = parse_uri_list(payload);
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/home/sid/My ISOs/mercury os.iso"),
                PathBuf::from("/tmp/disk+1.qcow2"),
            ]
        );
    }

    #[test]
    fn parses_utf8_percent_encoded_paths() {
        // café -> caf%C3%A9
        let paths = parse_uri_list("file:///tmp/caf%C3%A9.img\r\n");
        assert_eq!(paths, vec![PathBuf::from("/tmp/café.img")]);
    }
}
