//! niri version and capability detection.
//!
//! Triton keeps niri 26.04 as its compatibility floor and enables 26.12+
//! features only when supported:
//!
//! - **IPC / runtime** capabilities follow the **running** compositor version
//!   (queried over IPC `Request::Version`).
//! - **Generated KDL** capabilities follow the minimum of the running
//!   compositor and the installed `niri` binary (`niri --version`), so a
//!   package upgrade while an older compositor is still running never writes
//!   KDL that the running compositor rejects.

/// A parsed `major.minor` niri release version (e.g. `26.04`, `26.12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NiriVersion {
    pub major: u16,
    pub minor: u16,
}

impl NiriVersion {
    /// Triton's minimum supported niri release.
    pub const V26_04: Self = Self {
        major: 26,
        minor: 4,
    };
    /// Release introducing `focus-on-type-in-overview`, `TouchpadToggled`,
    /// `ForceSendFrameCallbacks`, press/release binds, and screenshot
    /// `send-notification=false`.
    pub const V26_12: Self = Self {
        major: 26,
        minor: 12,
    };

    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }

    pub const fn at_least(self, min: Self) -> bool {
        self.major > min.major || (self.major == min.major && self.minor >= min.minor)
    }

    /// Parse a version string from `niri --version` (`"niri 26.12 (916ab0a)"`)
    /// or IPC `Response::Version` (`"26.12 (916ab0a)"`, `"26.04.1"`, `"26.12"`).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let rest = trimmed
            .strip_prefix("niri")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        let token = rest.split_whitespace().next()?;
        let token = token.strip_prefix('v').unwrap_or(token);
        let mut parts = token.split('.');
        let major: u16 = parts.next()?.parse().ok()?;
        let minor_raw = parts.next()?;
        let minor_digits: String = minor_raw
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if minor_digits.is_empty() {
            return None;
        }
        let minor: u16 = minor_digits.parse().ok()?;
        Some(Self { major, minor })
    }
}

/// Capabilities derived from the running compositor and installed `niri` binary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NiriCapabilities {
    /// Version reported by the live compositor over IPC `Request::Version`.
    pub running: Option<NiriVersion>,
    /// Version reported by `niri --version` on `$PATH`.
    pub installed: Option<NiriVersion>,
}

impl NiriCapabilities {
    /// Capabilities assuming a single known version for both running and installed.
    pub const fn fixed(version: NiriVersion) -> Self {
        Self {
            running: Some(version),
            installed: Some(version),
        }
    }

    /// Effective version for generated KDL files: requires a known installed
    /// validator/binary (`min(running, installed)` when both are known, or
    /// `installed` during offline init). Falls back to the 26.04 compatibility
    /// floor whenever the installed version is unknown.
    pub const fn effective_kdl(self) -> NiriVersion {
        match (self.running, self.installed) {
            (Some(r), Some(i)) => {
                if r.major < i.major || (r.major == i.major && r.minor < i.minor) {
                    r
                } else {
                    i
                }
            }
            (None, Some(i)) => i,
            (_, None) => NiriVersion::V26_04,
        }
    }

    /// Whether generated KDL may use niri 26.12 syntax (`focus-on-type-in-overview`,
    /// `toggle-touchpad`, `send-notification=false`).
    pub const fn has_26_12_kdl(self) -> bool {
        self.effective_kdl().at_least(NiriVersion::V26_12)
    }

    /// Whether the running compositor supports niri 26.12 IPC actions and
    /// runtime behavior (`ForceSendFrameCallbacks`, overview type-to-search).
    pub const fn has_26_12_ipc(self) -> bool {
        match self.running {
            Some(v) => v.at_least(NiriVersion::V26_12),
            None => false,
        }
    }

    /// Detect capabilities for startup / `triton init` / migration.
    ///
    /// When `$NIRI_SOCKET` is set, probes the live compositor so a package
    /// upgrade (26.12 installed while 26.04 is still running) never seeds
    /// incompatible KDL. If `$NIRI_SOCKET` is set but the probe fails, assumes
    /// the 26.04 compatibility floor. Outside a live session (offline install),
    /// relies on the installed `niri` binary.
    pub fn detect_for_install() -> Self {
        let installed = detect_installed();
        let has_live_socket =
            std::env::var_os(super::ipc::NIRI_SOCKET_ENV).is_some_and(|p| !p.is_empty());
        let running = if has_live_socket {
            Some(super::ipc::probe_running_version().unwrap_or(NiriVersion::V26_04))
        } else {
            None
        };
        Self { running, installed }
    }
}

/// Detect the version of the installed `niri` binary by running `niri --version`.
#[expect(
    clippy::disallowed_methods,
    reason = "called off the event loop (NiriFiles::read / CLI init); never on the UI thread"
)]
pub fn detect_installed() -> Option<NiriVersion> {
    let out = std::process::Command::new("niri")
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    NiriVersion::parse(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_and_ipc_version_strings() {
        assert_eq!(
            NiriVersion::parse("niri 26.12 (916ab0a)\n"),
            Some(NiriVersion::V26_12)
        );
        assert_eq!(
            NiriVersion::parse("26.12 (916ab0a)"),
            Some(NiriVersion::V26_12)
        );
        assert_eq!(NiriVersion::parse("niri 26.04"), Some(NiriVersion::V26_04));
        assert_eq!(NiriVersion::parse("26.04.2-rc1"), Some(NiriVersion::V26_04));
        assert_eq!(NiriVersion::parse("v27.01"), Some(NiriVersion::new(27, 1)));
        assert_eq!(NiriVersion::parse("garbage"), None);
    }

    #[test]
    fn effective_kdl_uses_minimum_of_running_and_installed() {
        let upgrading = NiriCapabilities {
            running: Some(NiriVersion::V26_04),
            installed: Some(NiriVersion::V26_12),
        };
        assert!(!upgrading.has_26_12_kdl());
        assert!(!upgrading.has_26_12_ipc());

        let both_new = NiriCapabilities {
            running: Some(NiriVersion::V26_12),
            installed: Some(NiriVersion::V26_12),
        };
        assert!(both_new.has_26_12_kdl());
        assert!(both_new.has_26_12_ipc());

        let offline_new = NiriCapabilities {
            running: None,
            installed: Some(NiriVersion::V26_12),
        };
        assert!(offline_new.has_26_12_kdl());
        assert!(!offline_new.has_26_12_ipc());

        // Unknown installed binary must stay on 26.04 KDL even if running 26.12.
        let unknown_installed = NiriCapabilities {
            running: Some(NiriVersion::V26_12),
            installed: None,
        };
        assert!(!unknown_installed.has_26_12_kdl());
        assert!(unknown_installed.has_26_12_ipc());

        let unknown = NiriCapabilities::default();
        assert!(!unknown.has_26_12_kdl());
        assert!(!unknown.has_26_12_ipc());
    }
}
