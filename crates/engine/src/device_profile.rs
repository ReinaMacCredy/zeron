use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::commands::Commands;

const PROBE_LIMIT: Duration = Duration::from_secs(8);
const FRESH_FOR: Duration = Duration::from_secs(10 * 60);
const SIZE_BUDGET: Duration = Duration::from_millis(1500);

const TOOLS: &[(&str, &str)] = &[
    ("git", "git --version"),
    ("rustc", "rustc --version"),
    ("cargo", "cargo --version"),
    ("node", "node --version"),
    ("bun", "bun --version"),
    ("python", "python3 --version"),
    ("go", "go version"),
    ("java", "java -version"),
    ("docker", "docker --version"),
    ("cmake", "cmake --version"),
    ("xcodebuild", "xcodebuild -version"),
    ("msbuild", "msbuild -version -nologo"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tool {
    pub name: String,
    pub version: String,
}

pub fn version_in(output: &str) -> Option<String> {
    output
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '(' | ')' | ','))
        .find_map(|word| {
            let word = word.trim_start_matches(['v', 'V']).trim_start_matches("go");
            let numeric = word.starts_with(|c: char| c.is_ascii_digit())
                && word.contains('.')
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
            numeric.then(|| word.trim_end_matches('.').to_string())
        })
}

static TOOLCHAINS: std::sync::Mutex<Option<(Instant, Vec<Tool>)>> = std::sync::Mutex::new(None);

pub async fn toolchains(commands: &Commands, home: &str) -> Vec<Tool> {
    let cached = TOOLCHAINS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some((at, tools)) = cached
        && at.elapsed() < FRESH_FOR
    {
        return tools;
    }
    let probes = TOOLS.iter().map(|(name, command)| async move {
        let command = match (*name, cfg!(windows)) {
            ("python", true) => "python --version",
            _ => command,
        };
        let outcome = commands.run(home, command, PROBE_LIMIT).await.ok()?;
        (outcome.exit_code == Some(0)).then_some(())?;
        Some(Tool {
            name: (*name).to_string(),
            version: version_in(&outcome.output)?,
        })
    });
    let tools: Vec<Tool> = futures::future::join_all(probes)
        .await
        .into_iter()
        .flatten()
        .collect();
    *TOOLCHAINS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), tools.clone()));
    tools
}

pub async fn folder_bytes(path: &Path) -> Option<u64> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        let mut total = 0u64;
        let mut pending = vec![path];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).ok()?.flatten() {
                if started.elapsed() > SIZE_BUDGET {
                    return None;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if let Ok(meta) = entry.metadata() {
                    total += meta.len();
                }
            }
        }
        Some(total)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_read_out_of_what_each_tool_prints() {
        for (printed, version) in [
            ("git version 2.56.1.windows.2", "2.56.1.windows.2"),
            ("rustc 1.91.0 (f8297e351 2026-10-28)", "1.91.0"),
            ("v24.1.0", "24.1.0"),
            ("go version go1.25.3 darwin/arm64", "1.25.3"),
            ("openjdk version \"21.0.5\" 2026-10-15", "21.0.5"),
            ("Python 3.13.1", "3.13.1"),
            ("Docker version 28.0.4, build b8034c0", "28.0.4"),
            ("Xcode 26.2\nBuild version 17C52", "26.2"),
        ] {
            assert_eq!(version_in(printed).as_deref(), Some(version), "{printed}");
        }
        assert_eq!(version_in("command not found"), None);
    }
}
