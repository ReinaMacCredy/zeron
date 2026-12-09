use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "privacy.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacySettings {
    #[serde(default = "on")]
    pub agent_telemetry: bool,
    #[serde(default = "on")]
    pub catalogs: bool,
    #[serde(default = "on")]
    pub error_reports: bool,
    #[serde(default = "on")]
    pub usage_checks: bool,
    #[serde(default = "on")]
    pub update_checks: bool,
}

fn on() -> bool {
    true
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            agent_telemetry: true,
            catalogs: true,
            error_reports: true,
            usage_checks: true,
            update_checks: true,
        }
    }
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> PrivacySettings {
    let stored: PrivacySettings = zeron_harness::bounded_file::read(&path(data_dir), 64 * 1024)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    PrivacySettings {
        error_reports: zeron_proto::error_reporting_preference(data_dir),
        ..stored
    }
}

pub fn save(data_dir: &Path, settings: &PrivacySettings) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    zeron_proto::set_error_reporting_enabled(data_dir, settings.error_reports)?;
    // The error-report choice lives in zeron_proto's marker file, which the app writes too.
    let mut stored = serde_json::to_value(settings)?;
    if let Some(stored) = stored.as_object_mut() {
        stored.remove("errorReports");
    }
    let tmp = data_dir.join(format!(".{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(&stored)?)?;
    std::fs::rename(&tmp, path(data_dir))?;
    apply(settings);
    Ok(())
}

pub fn apply(settings: &PrivacySettings) {
    zeron_harness::set_agent_telemetry(settings.agent_telemetry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_on_until_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), PrivacySettings::default());
        std::fs::write(path(dir.path()), br#"{"usageChecks":false}"#).unwrap();
        let saved = load(dir.path());
        assert!(!saved.usage_checks);
        assert!(saved.agent_telemetry && saved.catalogs && saved.update_checks);
        assert!(saved.error_reports);

        let spool = dir.path().join("crash-reports");
        std::fs::create_dir_all(&spool).unwrap();
        std::fs::write(spool.join("engine-1.json"), b"{}").unwrap();
        let off = PrivacySettings {
            error_reports: false,
            ..Default::default()
        };
        save(dir.path(), &off).unwrap();
        assert!(!zeron_proto::error_reports::on(dir.path()));
        assert!(!spool.join("engine-1.json").exists());
        assert!(!spool.join(".ips-watermark").exists());
        save(dir.path(), &PrivacySettings::default()).unwrap();
        assert!(zeron_proto::error_reports::on(dir.path()));
        assert!(spool.join(".ips-watermark").exists());

        let before = tempfile::tempdir().unwrap();
        std::fs::write(path(before.path()), br#"{"errorReports":false,"catalogs":false}"#).unwrap();
        assert!(!load(before.path()).error_reports, "an off from before the marker file holds");
        zeron_proto::set_error_reporting_enabled(before.path(), true).unwrap();
        let kept = load(before.path());
        assert!(kept.error_reports && !kept.catalogs);
    }
}
