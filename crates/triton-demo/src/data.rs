//! Curated normal copy and worst-case stress-test strings for `triton-demo`.
//!
//! Normal mode uses grounded, professional desktop copy with smart typography
//! (`…`, `–`, `—`). Worst-case mode feeds long unbreakable identifiers,
//! multi-word labels, huge counts, and omitted subtitles to catch overflow,
//! truncation, and contrast regressions early.

/// Dataset mode for the gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DataMode {
    #[default]
    Normal,
    WorstCase,
}

impl DataMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Curated",
            Self::WorstCase => "Worst Case",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::WorstCase => "worst",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "normal" | "demo" | "curated" => Some(Self::Normal),
            "worst" | "worst-case" | "stress" => Some(Self::WorstCase),
            _ => None,
        }
    }

    pub fn pick<'a>(self, normal: &'a str, worst: &'a str) -> &'a str {
        match self {
            Self::Normal => normal,
            Self::WorstCase => worst,
        }
    }

    pub fn opt_sub<'a>(self, normal: &'a str, worst: Option<&'a str>) -> Option<&'a str> {
        match self {
            Self::Normal => Some(normal),
            Self::WorstCase => worst,
        }
    }
}

/// Sample environment card descriptor for the `CardGrid` showcase.
pub struct SampleCard {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: Option<&'static str>,
    pub meta: &'static str,
    pub status: &'static str,
    pub running: bool,
}

pub fn sample_cards(mode: DataMode) -> Vec<SampleCard> {
    match mode {
        DataMode::Normal => vec![
            SampleCard {
                id: "mercury-dev",
                title: "Mercury Workstation",
                subtitle: Some("Fedora bootc · Wayland niri"),
                meta: "8 vCPU · 16 GB · 42 GB",
                status: "Running",
                running: true,
            },
            SampleCard {
                id: "kuiper-builder",
                title: "Kuiper Package Lab",
                subtitle: Some("Isolated Nix sandbox · x86_64"),
                meta: "6 vCPU · 12 GB · 28 GB",
                status: "Ready",
                running: false,
            },
            SampleCard {
                id: "solstice-qa",
                title: "Solstice Release QA",
                subtitle: Some("Clean OOBE & Greeter image"),
                meta: "4 vCPU · 8 GB · 19 GB",
                status: "Snapshot",
                running: false,
            },
            SampleCard {
                id: "aarch64-ci",
                title: "ARM64 Cross Runner",
                subtitle: Some("QEMU virtio-gpu · serial console"),
                meta: "4 vCPU · 8 GB · 14 GB",
                status: "Running",
                running: true,
            },
            SampleCard {
                id: "design-sandbox",
                title: "Typography & Contrast Bench",
                subtitle: Some("Fractional 1.75× HiDPI testbed"),
                meta: "2 vCPU · 4 GB · 9 GB",
                status: "Idle",
                running: false,
            },
            SampleCard {
                id: "recovery-iso",
                title: "Immutable Rescue Image",
                subtitle: Some("Read-only signed UKI image"),
                meta: "2 vCPU · 4 GB · 6 GB",
                status: "Verified",
                running: false,
            },
        ],
        DataMode::WorstCase => vec![
            SampleCard {
                id: "mercury-dev",
                title: "mercury-workstation-prod-eu-central-01.internal.projectsolstice.org",
                subtitle: Some(
                    "Immutable bootc container image ostree-image-signed:docker://ghcr.io/projectsolstice/mercury:latest-testing-20261223",
                ),
                meta: "128 vCPU · 512.8 GB · 14.92 TB",
                status: "Synchronizing…",
                running: true,
            },
            SampleCard {
                id: "kuiper-builder",
                title: "A",
                subtitle: None,
                meta: "0 vCPU · 0 B",
                status: "OK",
                running: false,
            },
            SampleCard {
                id: "solstice-qa",
                title: "日本語テスト・Solstice Release Verification Environment — Long Title",
                subtitle: Some(
                    "Unbreakable_token_without_spaces_0123456789_abcdefghijklmnopqrstuvwxyz",
                ),
                meta: "99,999 tasks · 99.9%",
                status: "Queued",
                running: false,
            },
            SampleCard {
                id: "aarch64-ci",
                title: "Cross-Architecture Build Cluster Node #4096 (virtio-gpu + Venus)",
                subtitle: Some("Connected via /run/user/1000/triton-demo-serial-console-v2.sock"),
                meta: "64 vCPU · 256 GB · 4.2 TB",
                status: "Active",
                running: true,
            },
        ],
    }
}

/// Sample telemetry process rows for the dense table showcase.
pub struct SampleRow {
    pub name: &'static str,
    pub cpu: f32,
    pub mem_mb: u32,
    pub pid: u32,
    pub user: &'static str,
}

pub fn sample_table_rows(mode: DataMode) -> Vec<SampleRow> {
    match mode {
        DataMode::Normal => vec![
            SampleRow {
                name: "niri",
                cpu: 4.8,
                mem_mb: 142,
                pid: 1024,
                user: "sid",
            },
            SampleRow {
                name: "triton-shell",
                cpu: 2.1,
                mem_mb: 86,
                pid: 1188,
                user: "sid",
            },
            SampleRow {
                name: "rustc (triton-kit)",
                cpu: 38.4,
                mem_mb: 1_240,
                pid: 8421,
                user: "sid",
            },
            SampleRow {
                name: "pipewire-pulse",
                cpu: 0.6,
                mem_mb: 24,
                pid: 912,
                user: "sid",
            },
            SampleRow {
                name: "xdg-desktop-portal",
                cpu: 0.2,
                mem_mb: 31,
                pid: 1096,
                user: "sid",
            },
            SampleRow {
                name: "systemd-journald",
                cpu: 0.1,
                mem_mb: 48,
                pid: 412,
                user: "root",
            },
        ],
        DataMode::WorstCase => vec![
            SampleRow {
                name: "very-long-unbreakable-daemon-service-name-org.projectsolstice.triton.worker.v2",
                cpu: 99.9,
                mem_mb: 64_512,
                pid: 4_194_303,
                user: "systemd-coredump",
            },
            SampleRow {
                name: "x",
                cpu: 0.0,
                mem_mb: 1,
                pid: 1,
                user: "a",
            },
            SampleRow {
                name: "rustc --crate-name triton_demo --edition=2024 --target x86_64-unknown-linux-gnu",
                cpu: 84.7,
                mem_mb: 12_890,
                pid: 98_765,
                user: "builder-ci-01",
            },
            SampleRow {
                name: "日本語プロセス監視サービス",
                cpu: 12.3,
                mem_mb: 512,
                pid: 20_480,
                user: "sid",
            },
        ],
    }
}
