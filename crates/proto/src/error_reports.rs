use std::path::Path;

pub const IPS_WATERMARK: &str = ".ips-watermark";

pub fn on(data_dir: &Path) -> bool {
    std::fs::read(data_dir.join("privacy.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|v| v.get("errorReports")?.as_bool())
        .unwrap_or(true)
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
