use std::path::Path;

pub const IPS_WATERMARK: &str = ".ips-watermark";

// A fork build before 0.3.27 kept the switch in privacy.json.
const LEGACY_FILE: &str = "privacy.json";
const LEGACY_KEY: &str = "errorReports";

pub fn on(data_dir: &Path) -> bool {
    crate::error_reporting_preference(data_dir)
}

fn legacy(data_dir: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let bytes = std::fs::read(data_dir.join(LEGACY_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn legacy_off(data_dir: &Path) -> bool {
    legacy(data_dir).is_some_and(|settings| {
        settings.get(LEGACY_KEY).and_then(serde_json::Value::as_bool) == Some(false)
    })
}

pub(crate) fn drop_legacy(data_dir: &Path) -> std::io::Result<()> {
    let Some(mut settings) = legacy(data_dir) else {
        return Ok(());
    };
    if settings.remove(LEGACY_KEY).is_none() {
        return Ok(());
    }
    let tmp = data_dir.join(format!(".{LEGACY_FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(&settings)?)?;
    std::fs::rename(&tmp, data_dir.join(LEGACY_FILE))
}

pub(crate) fn switched(data_dir: &Path, was: bool, on: bool) {
    if !on {
        clear_spool(data_dir);
    } else if !was {
        let spool = data_dir.join("crash-reports");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let _ = std::fs::create_dir_all(&spool);
        let _ = std::fs::write(spool.join(IPS_WATERMARK), now.to_string());
    }
}

pub fn clear_spool(data_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(data_dir.join("crash-reports")) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("json" | "tmp")
        ) {
            let _ = std::fs::remove_file(path);
        }
    }
}
