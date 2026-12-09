//! `zeron-engine` — the desktop app's background engine, as a process of its
//! own ("Zeron Engine" in Activity Monitor): the app starts it and attaches;
//! sessions keep running with the app closed. Without the UI linked in.
//!
//! It also answers what the engine runs its own executable for: `mcp` and
//! `hook` (the thread-tools bridge and Claude's PostToolUse, PreCompact and SessionStart hook, each
//! `--chat <id> --port <port>`) and `--noop-browser` (browser suppression for
//! agents' sign-in flows). And it is the engine helper of an
//! interface that doesn't link the engine (the zgx app): every `zeron`
//! subcommand that runs the engine's code (`headless`, `login`, `status`,
//! `plugin`, …) is handed here with the same arguments, and parsed by the
//! same command line (`zeron_cli`).

#![cfg_attr(windows, windows_subsystem = "windows")]

use zeron_cli::{Engines, Launch};

fn main() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    if std::env::args().nth(1).as_deref() == Some("--keychain-update-helper") {
        std::process::exit(zeron_engine::agent_accounts::run_keychain_update_helper());
    }
    if let Some(result) = zeron_mcp::cli::try_fast_path() {
        return result;
    }
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--noop-browser") => Ok(()),
        Some("mcp-proxy") => zeron_mcp::proxy::run(),
        Some("--version" | "-V") => {
            println!("zeron-engine {}", zeron_update::current_version());
            Ok(())
        }
        Some("--build-id") => {
            println!("{}", zeron_engine::build_id());
            Ok(())
        }
        Some("--builtin-plugins-digest") => {
            println!("{}", zeron_engine::builtin_plugins_digest());
            Ok(())
        }
        None => zeron_app::background::run(),
        Some(_) => match zeron_cli::run(zeron_update::current_version(), Engines::InProcess) {
            Launch::Done(result) => result,
            Launch::Engine(command) => zeron_app::run_engine_command(command),
            Launch::Window { .. } | Launch::Ui(_) | Launch::Triage { .. } => {
                anyhow::bail!("zeron-engine has no window: open the Zeron app")
            }
            #[cfg(target_os = "linux")]
            Launch::Appshot => anyhow::bail!("zeron-engine has no window: open the Zeron app"),
        },
    }
}
