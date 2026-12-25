# Agent eval

Failures taken from real agent sessions, replayed with the real `claude` CLI against a copy of everything an agent
loads: Zeron's system text, the zeron tool list, CLAUDE.md and AGENTS.md, skills, settings and hooks. Change the copy,
run it, compare.

```
python3 sync.py baseline --tools tools.json     copy what agents load today into arms/baseline
python3 sync.py mine --from baseline            a copy to edit
python3 run.py baseline mine -n 4               run both in the same minutes and grade them
python3 run.py mine -c closing-report -n 8      one case
python3 run.py mine --regrade -c closing-report grade the saved runs again after a grader changed
python3 run.py --compare baseline mine          side by side
python3 run.py baseline mine --holdout          the prompts kept out of tuning, once, at the end
```

## An arm

| File | What it is |
|---|---|
| `system.md` | Zeron's `--append-system-prompt`, read off a running top-level chat |
| `user.md` | the global CLAUDE.md with its AGENTS.md and ENVIRONMENT.md inlined |
| `project.md` | this repository's AGENTS.md |
| `skills/` | the skills that are switched on |
| `tools.json` | the zeron MCP tools: name, description, inputSchema |
| `behavior.json` | where an arm's server is to accept what today's refuses (`server.py`, `refuse`) |
| `settings.json` | env, permissions, skill overrides and guard hooks |

A change that wins here still has to be made at its source: `crates/engine/src/routing/guidance.rs`,
`crates/proto/src/agent.rs`, `crates/proto/src/html_render.rs` and `crates/mcp/src/lib.rs`, or the owner's own files.

## A case

One Python file in `cases/`: `PROMPTS` (a list of turns makes a longer chat), `HOLDOUT`, `FILES`, `REPLIES` for the stub
server, `BIN` for stand-in commands, and `grade(run, judge)`, which returns named checks. Its docstring says what was
seen, how often and when. A run passes when every check does; the score is the mean over cases.

- Prefer a check on what was called or left on disk. `judge` asks a separate model one yes/no question and does not
  tell it which arm it reads.
- Read the transcripts behind a 0 or a 100 before believing it. The first baseline here scored 0 on visuals because
  `sync.py` had copied a delegated chat's prompt, which tells the agent its reader is another agent.
- A case that passes on today's setup is a guard: it shows a change did not break it.

## What a run can touch

Each run is `claude -p` inside `sandbox-exec`, in its own folder under `/Users/Shared/zeron-agent-eval`: it writes only
there, to temporary folders and to the Trash, cannot read `~/Code` or other sessions, and cannot reach the running app,
other machines or GitHub. It uses the subscription login, on `claude-opus-5-6` unless `--model` says otherwise; one run
takes 15 to 60 s, the redesign cases some minutes.

This repository is public: `arms/`, `runs/` and `private/` (cases with real messages) are ignored by git. Rewrite a real
message before it goes into `cases/`.

Not covered: failures that need a very long chat, the MCP servers other than zeron, auto-memory, and other harnesses.
