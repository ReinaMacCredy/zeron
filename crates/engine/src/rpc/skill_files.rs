//! Another device's Skills page: a SKILL.md read, a skill moved to the Trash. Each takes only a
//! skill its agent's `ListSkills` names now, never a path as given.

use std::path::Path;

use zeron_proto::invocation::Skill;
use zeron_proto::skills::{Owner, native, owner};
use zeron_rpc::RpcError;

/// A skill as one agent lists it.
#[derive(serde::Deserialize)]
pub(super) struct SkillCopy {
    pub(super) harness: zeron_proto::HarnessId,
    pub(super) path: String,
}

pub(super) fn listed(skills: Option<Vec<Skill>>, path: &str) -> Result<Skill, RpcError> {
    skills
        .into_iter()
        .flatten()
        .find(|skill| skill.path == path)
        .ok_or_else(|| {
            RpcError::Failed("That skill isn't in its agent's list any more. Look again.".into())
        })
}

pub(super) fn read(skill: &Skill) -> Result<String, RpcError> {
    if native(&skill.path) {
        return Err(RpcError::Failed(format!(
            "{} comes with its agent: it has no file to read.",
            skill.name
        )));
    }
    std::fs::read_to_string(&skill.path)
        .map_err(|e| RpcError::Failed(format!("Couldn't read {}: {e}", skill.name)))
}

/// Every copy, or none when one of them has to stay.
pub(super) fn uninstall(copies: &[Skill], trash: &Path) -> Result<(), RpcError> {
    copies.iter().try_for_each(removable)?;
    copies.iter().try_for_each(|skill| {
        zeron_proto::skills::move_to_trash(Path::new(&skill.path), trash).map_err(|e| {
            RpcError::Failed(format!("Couldn't move {} to the Trash: {e}", skill.name))
        })
    })
}

fn removable(skill: &Skill) -> Result<(), RpcError> {
    match owner(&skill.path) {
        Owner::Agent => Err(RpcError::Failed(format!(
            "{} is part of its agent, so it can't be uninstalled.",
            skill.name
        ))),
        Owner::Plugin => Err(RpcError::Failed(format!(
            "{} comes with a plugin. Remove the plugin to remove it.",
            skill.name
        ))),
        Owner::Shared => Err(RpcError::Failed(format!(
            "{} has no folder of its own under a skills folder, so removing it would take more than the skill. Remove it on the computer itself.",
            skill.name
        ))),
        Owner::Person => Ok(()),
    }
}

/// A peer's list: each skill with a digest of its file, so a device that can't read the files
/// still tells byte-equal copies apart as the desktop does.
pub(super) fn with_digests(skills: Vec<Skill>) -> Vec<serde_json::Value> {
    skills
        .into_iter()
        .map(|skill| {
            let digest = (!native(&skill.path))
                .then(|| std::fs::read(&skill.path).ok())
                .flatten()
                .map(|bytes| crate::plugins::signing::sha256_hex(&bytes));
            let mut value = serde_json::to_value(&skill).unwrap_or_default();
            if let (Some(digest), Some(object)) = (digest, value.as_object_mut()) {
                object.insert("digest".into(), digest.into());
            }
            value
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, path: &Path) -> Skill {
        Skill {
            name: name.into(),
            path: path.to_string_lossy().into_owned(),
            description: String::new(),
            enabled: true,
            command: None,
        }
    }

    #[test]
    fn only_a_listed_skill_of_the_persons_own_goes_to_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("Trash");
        let mine = dir.path().join(".claude/skills/review");
        let plugin = dir
            .path()
            .join(".claude/plugins/cache/mkt/pdf/1.0.0/skills/pdf");
        let other = dir.path().join("elsewhere");
        for folder in [&mine, &plugin, &other] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        }
        let list = || {
            Some(vec![
                skill("review", &mine.join("SKILL.md")),
                skill("pdf", &plugin.join("SKILL.md")),
            ])
        };

        for asked in [
            other.join("SKILL.md").to_string_lossy().into_owned(),
            mine.join("../../../elsewhere/SKILL.md")
                .to_string_lossy()
                .into_owned(),
            "elsewhere/SKILL.md".into(),
            mine.to_string_lossy().into_owned(),
        ] {
            assert!(listed(list(), &asked).is_err(), "{asked} isn't listed");
        }
        assert!(other.exists());

        let pdf = listed(list(), &plugin.join("SKILL.md").to_string_lossy()).unwrap();
        assert!(
            uninstall(std::slice::from_ref(&pdf), &trash)
                .unwrap_err()
                .to_string()
                .contains("plugin")
        );
        assert!(plugin.exists(), "a plugin's skill stays");
        let native = Skill {
            path: "harness-skill:pi:review".into(),
            ..skill("review", &mine)
        };
        assert!(uninstall(std::slice::from_ref(&native), &trash).is_err());
        assert!(read(&native).is_err());

        let review = listed(list(), &mine.join("SKILL.md").to_string_lossy()).unwrap();
        assert!(read(&review).unwrap().contains("name: x"));
        assert!(uninstall(&[review.clone(), pdf], &trash).is_err());
        assert!(mine.exists(), "one copy has to stay, so none goes");
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut copies = vec![review];
        #[cfg(unix)]
        {
            let linked = dir.path().join(".codex/skills/review");
            std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&mine, &linked).unwrap();
            copies.push(skill("review", &linked.join("SKILL.md")));
        }
        uninstall(&copies, &trash).unwrap();
        assert!(!mine.exists());
        assert!(trash.join("review/SKILL.md").exists());
        #[cfg(unix)]
        assert!(
            dir.path()
                .join(".codex/skills/review")
                .symlink_metadata()
                .is_err(),
            "the copy that linked to it goes too"
        );

        let project = skill("elsewhere", &other.join("SKILL.md"));
        assert!(uninstall(&[project], &trash).is_err());
        assert!(
            other.exists(),
            "a project with a SKILL.md at its root stays"
        );

        let listed_now = with_digests(list().unwrap());
        assert_eq!(
            listed_now[1]["digest"],
            crate::plugins::signing::sha256_hex(b"---\nname: x\n---\n")
        );
        assert!(
            listed_now[0].get("digest").is_none(),
            "gone, so nothing to read"
        );
    }
}
