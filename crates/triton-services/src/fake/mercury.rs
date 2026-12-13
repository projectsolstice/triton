//! Deterministic setup data for standalone previews.
use crate::mercury::{DiskInfo, InstallEvent, PartitionInfo, SystemCapabilities};
pub fn mock_disks() -> Vec<DiskInfo> {
    let disk = |name: &str,
                diskseq: u64,
                model: &str,
                serial: &str,
                size_bytes,
                transport: &str,
                partitions| DiskInfo {
        path: format!("/dev/{name}"),
        name: name.into(),
        diskseq: Some(diskseq),
        model: model.into(),
        serial: serial.into(),
        size_bytes,
        removable: false,
        transport: transport.into(),
        rotational: false,
        partitions,
    };
    vec![
        disk(
            "nvme0n1",
            1,
            "Samsung SSD 990 PRO 1TB",
            "S7K0NX0W1",
            1_000_204_886_016,
            "nvme",
            vec![
                PartitionInfo {
                    path: "/dev/nvme0n1p1".into(),
                    size_bytes: 272_629_760,
                    fstype: Some("vfat".into()),
                    label: Some("SYSTEM".into()),
                },
                PartitionInfo {
                    path: "/dev/nvme0n1p2".into(),
                    size_bytes: 999_932_256_256,
                    fstype: Some("ntfs".into()),
                    label: Some("Windows".into()),
                },
            ],
        ),
        disk(
            "nvme1n1",
            2,
            "WD PC SN740 512GB",
            "WD512SN740",
            512_110_190_592,
            "nvme",
            vec![],
        ),
        disk(
            "sda",
            3,
            "Crucial MX500 2TB",
            "CT2MX500",
            2_000_398_934_016,
            "sata",
            vec![],
        ),
    ]
}

pub fn mock_capabilities() -> SystemCapabilities {
    SystemCapabilities {
        has_tpm2: true,
        has_luks_root: true,
        is_uefi: true,
        secure_boot_enabled: false,
    }
}

pub const MOCK_RECOVERY_KEY: &str = "A7K4-9M2P-Q3X8-V5N6-R9B2-C4W7-H6T3-F8D5";

pub fn mock_install_stages() -> Vec<InstallEvent> {
    [
        (
            "validate",
            5,
            "Checking the target disk and installation tools",
            None,
        ),
        ("partition", 15, "Partitioning /dev/nvme1n1", None),
        ("encrypt", 25, "Setting up LUKS2 encryption", None),
        (
            "format",
            35,
            "Formatting the EFI and root filesystems",
            None,
        ),
        ("mount", 45, "Mounting the target filesystems", None),
        ("install", 50, "Installing the Mercury image", None),
        (
            "install",
            62,
            "Writing the system · 640 MiB on disk",
            Some(640 * 1024 * 1024),
        ),
        (
            "install",
            74,
            "Writing the system · 1,280 MiB on disk",
            Some(1280 * 1024 * 1024),
        ),
        (
            "install",
            83,
            "Writing the system · 1,920 MiB on disk",
            Some(1920 * 1024 * 1024),
        ),
        (
            "configure",
            88,
            "Applying settings to the installed system",
            None,
        ),
        (
            "finalize",
            95,
            "Syncing and unmounting the installed system",
            None,
        ),
        ("finalize", 100, "Installation complete", None),
    ]
    .into_iter()
    .map(
        |(stage, percent, message, written_bytes)| InstallEvent::Stage {
            stage: stage.into(),
            percent,
            message: message.into(),
            written_bytes,
        },
    )
    .chain([InstallEvent::Complete {
        disk: "/dev/nvme1n1".into(),
        encrypted: true,
        wifi_profiles_copied: 1,
        recovery_key: Some(MOCK_RECOVERY_KEY.into()),
    }])
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mock_disks_offer_existing_windows_and_blank_install_targets() {
        let disks = mock_disks();
        assert_eq!(disks.len(), 3);
        assert_eq!(disks[0].transport, "nvme");
        assert!(
            disks[0]
                .partitions
                .iter()
                .any(|part| part.fstype.as_deref() == Some("vfat"))
        );
        assert!(
            disks[0]
                .partitions
                .iter()
                .any(|part| part.fstype.as_deref() == Some("ntfs"))
        );
        assert_eq!(disks[1].transport, "nvme");
        assert!(disks[1].partitions.is_empty());
        assert_eq!(disks[2].transport, "sata");
        assert!(!disks[2].rotational);
        assert!(disks[2].size_bytes > disks[0].size_bytes);
    }

    #[test]
    fn mock_capabilities_allow_optional_enrollment() {
        assert_eq!(
            mock_capabilities(),
            SystemCapabilities {
                has_tpm2: true,
                has_luks_root: true,
                is_uefi: true,
                secure_boot_enabled: false,
            }
        );
    }

    #[test]
    fn mock_install_progress_increases_until_completion() {
        let events = mock_install_stages();
        let (last, stages) = events.split_last().expect("installation events");
        let progress: Vec<_> = stages
            .iter()
            .map(|event| match event {
                InstallEvent::Stage { percent, .. } => *percent,
                _ => panic!("expected a progress stage"),
            })
            .collect();
        assert_eq!(progress.first(), Some(&5));
        assert_eq!(progress.last(), Some(&100));
        assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            last,
            &InstallEvent::Complete {
                disk: mock_disks()[1].path.clone(),
                encrypted: true,
                wifi_profiles_copied: 1,
                recovery_key: Some(MOCK_RECOVERY_KEY.into()),
            }
        );
    }
}
