#!/usr/bin/env python3
"""Copy the live agent context into arms/<name>/, where every file can be edited.

    python3 sync.py baseline          from the files agents load today
    python3 sync.py mine --from baseline    a copy to edit

system.md is Zeron's --append-system-prompt, read off a running Zeron chat's claude process.
tools.json is the zeron MCP server's tools (pass --tools FILE: a JSON list of name, description, inputSchema).
"""
import argparse, json, os, pathlib, re, shutil, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
HOME = pathlib.Path.home()


def live_system():
    rows = subprocess.run(["ps", "-axww", "-o", "command="], capture_output=True, text=True).stdout.splitlines()
    for row in rows:
        # A delegated chat is told its reply goes to another agent: that is not the chat the person reads.
        if "--append-system-prompt " in row and "## Zeron tools" in row and "Another chat delegated this work to you" not in row and "## Zeron visuals" in row:
            text = row.split("--append-system-prompt ", 1)[1]
            return re.sub(r"\\012", "\n", text).strip() + "\n"
    sys.exit("no running Zeron chat to read the system prompt from")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("name")
    p.add_argument("--from", dest="base")
    p.add_argument("--tools")
    common = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=HERE, capture_output=True, text=True).stdout
    p.add_argument("--repo", default=str(pathlib.Path(common.strip()).parent), help="the checkout whose AGENTS.md and .claude/skills agents load")
    a = p.parse_args()
    arm = HERE / "arms" / a.name
    if arm.exists():
        sys.exit(f"{arm} exists: edit it, or move it away first")
    if a.base:
        shutil.copytree(HERE / "arms" / a.base, arm, symlinks=True)
        return print(arm)
    if not a.tools:
        sys.exit("--tools is needed for a fresh arm")
    settings = json.loads((HOME / ".claude/settings.json").read_text())
    (arm / "skills").mkdir(parents=True)
    (arm / "system.md").write_text(live_system())
    user = "\n\n".join(
        re.sub(r"^@~.*\n", "", f.read_text(), flags=re.M)
        for f in (HOME / ".claude/CLAUDE.md", HOME / ".agents/AGENTS.md", HOME / ".agents/ENVIRONMENT.md")
    )
    (arm / "user.md").write_text(user)
    shutil.copy(pathlib.Path(a.repo) / "AGENTS.md", arm / "project.md")
    shutil.copy(a.tools, arm / "tools.json")
    (arm / "behavior.json").write_text("{}\n")
    off = {k for k, v in settings.get("skillOverrides", {}).items() if v == "off"}
    for root in (HOME / ".claude/skills", pathlib.Path(a.repo) / ".claude/skills"):
        for skill in sorted(root.iterdir()):
            if skill.name not in off and (skill / "SKILL.md").exists():
                shutil.copytree(skill, arm / "skills" / skill.name, dirs_exist_ok=True,
                                ignore=shutil.ignore_patterns("node_modules", ".git", "dist", ".next", "*.mp4", "*.png"))
    keep = {k: settings[k] for k in ("env", "permissions", "skillOverrides", "effortLevel") if k in settings}
    keep["env"].pop("CLAUDE_CODE_ENABLE_EXPERIMENTAL_ADVISOR_TOOL", None)
    keep["hooks"] = {"PreToolUse": [
        {**m, "hooks": hooks} for m in settings["hooks"].get("PreToolUse", [])
        if (hooks := [h for h in m["hooks"] if "droppy" not in h["command"]])]}
    (arm / "settings.json").write_text(json.dumps(keep, indent=2) + "\n")
    print(arm)


main()
