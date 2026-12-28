//! Wayland drag-and-drop (`wl_data_device` / `text/uri-list`) helpers.
//!
//! Parses RFC 2483 `text/uri-list` payloads into local [`PathBuf`]s so apps can
//! accept dropped `.iso`, `.img`, `.qcow2`, or folder paths safely.

use std::ffi::OsString;
#[cfg(test)]
use std::io::Read as _;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

/// MIME type negotiated for local file drag-and-drop.
pub(crate) const URI_LIST_MIME: &str = "text/uri-list";

/// Upper bound on bytes read from a single drag-and-drop pipe (1 MiB).
pub(crate) const MAX_DND_BYTES: usize = 1024 * 1024;

/// Read a `text/uri-list` payload from `reader` (bounded to 1 MiB) and parse
/// local `file://` URIs into [`PathBuf`]s.
///
/// Returns `Err` on I/O error or when the payload exceeds `MAX_DND_BYTES` so
/// callers never accept a truncated URI.
#[cfg(test)]
pub(crate) fn read_uri_list(reader: impl std::io::Read) -> Result<Vec<PathBuf>, String> {
    let mut buf = Vec::new();
    reader
        .take((MAX_DND_BYTES as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("DnD pipe read failed: {e}"))?;
    if buf.len() > MAX_DND_BYTES {
        return Err(format!(
            "DnD payload exceeded {MAX_DND_BYTES}-byte safety limit"
        ));
    }
    let raw = String::from_utf8_lossy(&buf);
    Ok(parse_uri_list(&raw))
}

/// Parse an RFC 2483 `text/uri-list` string into local filesystem paths.
///
/// Blank lines, `#` comments, non-`file://` URIs, malformed `%` escapes, and
/// paths containing embedded NUL bytes are skipped. Percent-encoded bytes are
/// decoded into raw Unix `OsString` bytes so non-UTF-8 Linux filenames survive.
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
    let decoded = percent_decode_bytes(encoded_path)?;
    if decoded.is_empty() || decoded.contains(&0) {
        return None;
    }
    Some(PathBuf::from(OsString::from_vec(decoded)))
}

fn percent_decode_bytes(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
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
    use std::os::unix::ffi::OsStrExt as _;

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
    fn parses_utf8_and_raw_unix_bytes_while_rejecting_malformed_and_nuls() {
        let paths = parse_uri_list(
            "file:///tmp/caf%C3%A9.img\r\n\
             file:///tmp/bad%2.img\n\
             file:///tmp/bad%ZZ.img\n\
             file:///tmp/nul%00byte.img\n\
             file:///tmp/raw%FFname.img\n",
        );
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], PathBuf::from("/tmp/café.img"));
        assert_eq!(paths[1].as_os_str().as_bytes(), b"/tmp/raw\xffname.img");
    }

    #[test]
    fn read_uri_list_rejects_oversized_payload() {
        let oversized = vec![b'a'; MAX_DND_BYTES + 1];
        let err = read_uri_list(oversized.as_slice()).unwrap_err();
        assert!(err.contains("exceeded"));
    }
}
