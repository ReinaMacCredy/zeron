//! Agents' skills as a Skills page lists them: each agent's `ListSkills`,
//! byte-equal copies under one name grouped as one skill; and a skill's
//! folder moved to the Trash. The desktop and a phone list them the same way.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde_json::Value as Json;

#[derive(Debug, Clone, PartialEq)]
pub struct SkillGroup {
    pub name: String,
    pub path: String,
    pub paths: Vec<String>,
    pub description: String,
    pub harnesses: Vec<String>,
    pub commands: BTreeMap<String, Json>,
    /// Each agent with the path it lists the skill at.
    pub copies: Vec<(String, String)>,
}

/// A skill an agent serves itself, with no file of its own here.
pub fn native(path: &str) -> bool {
    path.starts_with("opencode-skill:") || path.starts_with("harness-skill:")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The person's own: it can be uninstalled.
    Person,
    Agent,
    Plugin,
    /// Its SKILL.md isn't in a folder of its own under a skills folder, so moving that folder away
    /// would take more than the skill: a project, or every skill beside it.
    Shared,
}

/// Who a listed skill belongs to, by where it lives: an agent's own come with no file or in its
/// `.system` folder, a plugin's under a `plugins` folder above its skills folder. A phone reads a
/// Windows computer's paths too, so both separators count.
pub fn owner(path: &str) -> Owner {
    if native(path) {
        return Owner::Agent;
    }
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    if parts.contains(&".system") {
        return Owner::Agent;
    }
    let root = parts
        .iter()
        .rposition(|part| *part == "skills" || *part == "commands");
    match root {
        Some(root) if parts[..root].contains(&"plugins") => Owner::Plugin,
        _ if parts.last() != Some(&"SKILL.md") => Owner::Person,
        Some(root) if root + 2 < parts.len() => Owner::Person,
        _ => Owner::Shared,
    }
}

/// Copies equal to the byte under one name are one skill. `fingerprint` names a listed skill's
/// bytes; a skill it can't name stands alone. Sorted by name.
pub fn group(
    per_harness: Vec<(String, Vec<Json>)>,
    fingerprint: &dyn Fn(&Json) -> Option<String>,
) -> Vec<SkillGroup> {
    let identity = |name: &str, path: &str, skill: &Json| match (native(path), fingerprint(skill)) {
        (false, Some(bytes)) => format!("{name}\0{bytes}"),
        _ => path.to_string(),
    };
    let mut entries: Vec<SkillGroup> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (harness, skills) in per_harness {
        for skill in skills {
            let (Some(name), Some(path)) = (skill["name"].as_str(), skill["path"].as_str()) else {
                continue;
            };
            let command = skill["command"]
                .is_object()
                .then(|| skill["command"].clone());
            let key = identity(name, path, &skill);
            match index.get(&key) {
                Some(&at) => {
                    let entry = &mut entries[at];
                    if !entry.harnesses.contains(&harness) {
                        entry.harnesses.push(harness.clone());
                    }
                    if !entry.paths.iter().any(|p| p == path) {
                        entry.paths.push(path.to_string());
                    }
                    entry.copies.push((harness.clone(), path.to_string()));
                    if let Some(command) = command {
                        entry.commands.insert(harness.clone(), command);
                    }
                }
                None => {
                    index.insert(key, entries.len());
                    entries.push(SkillGroup {
                        name: name.to_string(),
                        path: path.to_string(),
                        paths: vec![path.to_string()],
                        description: skill["description"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        harnesses: vec![harness.clone()],
                        commands: command
                            .map(|c| BTreeMap::from([(harness.clone(), c)]))
                            .unwrap_or_default(),
                        copies: vec![(harness.clone(), path.to_string())],
                    });
                }
            }
        }
    }
    entries.sort_by_key(|e| e.name.to_lowercase());
    entries
}

/// SKILL.md's folder, under a free name.
pub fn move_to_trash(path: &Path, trash: &Path) -> std::io::Result<()> {
    let target = match path.parent() {
        Some(dir) if path.file_name().is_some_and(|name| name == "SKILL.md") => dir,
        _ => path,
    };
    if target.symlink_metadata().is_err() {
        return Ok(());
    }
    let name = target
        .file_name()
        .ok_or_else(|| std::io::Error::other("the skill path has no name"))?;
    into_trash(target, trash, |n| format!("{} {n}", name.to_string_lossy()))
}

// The free name is reserved before the move, so a name taken in between is never overwritten.
pub fn into_trash(target: &Path, trash: &Path, nth: impl Fn(u32) -> String) -> std::io::Result<()> {
    let name = target
        .file_name()
        .ok_or_else(|| std::io::Error::other("nothing to move to the Trash"))?;
    let folder = target.symlink_metadata()?.is_dir();
    std::fs::create_dir_all(trash)?;
    let mut n = 1;
    let dest = loop {
        let dest = if n == 1 {
            trash.join(name)
        } else {
            trash.join(nth(n))
        };
        let reserved = if folder {
            std::fs::create_dir(&dest)
        } else {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
                .map(drop)
        };
        match reserved {
            Ok(()) => break dest,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    std::fs::rename(target, &dest).inspect_err(|_| {
        let _ = if folder {
            std::fs::remove_dir(&dest)
        } else {
            std::fs::remove_file(&dest)
        };
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_belongs_to_the_person_unless_an_agent_or_a_plugin_brought_it() {
        assert_eq!(
            owner("/home/ada/.claude/skills/review/SKILL.md"),
            Owner::Person
        );
        assert_eq!(
            owner("/home/ada/.agents/skills/plugins/SKILL.md"),
            Owner::Person,
            "a skill called plugins"
        );
        assert_eq!(
            owner("/home/ada/.claude/plugins/cache/mkt/pdf/1.0.0/skills/pdf/SKILL.md"),
            Owner::Plugin
        );
        assert_eq!(
            owner("/home/ada/.codex/skills/.system/imagegen/SKILL.md"),
            Owner::Agent
        );
        for shared in [
            "/home/ada/SKILL.md",
            "/home/ada/Code/shop/SKILL.md",
            "/home/ada/.claude/skills/SKILL.md",
            "C:\\Code\\shop\\SKILL.md",
        ] {
            assert_eq!(owner(shared), Owner::Shared, "{shared}");
        }
        assert_eq!(owner("/home/ada/.claude/commands/ship.md"), Owner::Person);
        assert_eq!(
            owner("C:\\Users\\ada\\.codex\\skills\\x\\SKILL.md"),
            Owner::Person
        );
        assert_eq!(
            owner("C:\\Users\\ada\\.claude\\plugins\\cache\\pdf\\skills\\pdf\\SKILL.md"),
            Owner::Plugin
        );
        assert_eq!(owner("harness-skill:pi:review"), Owner::Agent);
        assert_eq!(owner("opencode-skill:ui"), Owner::Agent);
    }
}
