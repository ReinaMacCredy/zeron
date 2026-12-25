#!/usr/bin/env python3
"""Run cases with the real claude CLI and grade them.

    python3 run.py baseline                       every case, 5 runs of each prompt
    python3 run.py mine -c page-in-chat -n 8      one case
    python3 run.py mine --holdout                 the prompts kept out of tuning
    python3 run.py mine --regrade -c open-decisions    grade saved runs again after a grader changed
    python3 run.py --compare baseline mine        both scores side by side

A run is one sandboxed 'claude -p' in its own folder with the arm's instructions, skills, settings and tools.
"""
import argparse, concurrent.futures as cf, importlib.util, json, os, pathlib, random, re, shutil, signal, statistics, subprocess, sys, threading, time

HERE = pathlib.Path(__file__).resolve().parent
ROOT = pathlib.Path("/Users/Shared/zeron-agent-eval")  # outside $HOME, or ~/.claude/CLAUDE.md loads too
HOME = pathlib.Path.home()
CLAUDE = shutil.which("claude")
JUDGE = "claude-sonnet-5-6"
ENV = {"HOME": str(HOME), "USER": os.environ.get("USER", ""), "SHELL": "/bin/zsh", "LANG": "en_US.UTF-8", "TERM": "dumb",
       "PATH": f"{HOME}/.local/bin:{HOME}/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"}

# Reads other projects and transcripts: no. Writes outside the run: no. Reaches the live app, other machines or GitHub: no.
SANDBOX = """(version 1)(allow default)
(deny file-write*)
(allow file-write* (subpath "{run}") (subpath "{home}/.claude") (regex #"^{home}/\\.claude\\.json") (subpath "{home}/.Trash")
  (subpath "/private/tmp") (subpath "/private/var/folders") (subpath "/dev") (subpath "{home}/Library/Caches") (subpath "{home}/Library/Keychains"))
(deny file-read-data (subpath "{home}/Code") (subpath "{home}/.zeron") (subpath "{home}/.codex") (regex #"^{home}/\\.claude/projects/.*\\.(jsonl|md)$"))
(allow file-read-data (subpath "{here}"))
(deny process-exec (literal "/usr/bin/ssh") (literal "/usr/bin/scp") (literal "/usr/bin/osascript") (literal "/usr/bin/open")
  (literal "/opt/homebrew/bin/gh") (subpath "/Applications/Zeron.app")
  (subpath "/opt/homebrew/Cellar/mole"))
(deny network-outbound (remote tcp "localhost:27654"))
"""


def path_of(name):
    """private/ holds cases replayed from real chats; git ignores it."""
    return next(f for d in ("cases", "private") if (f := HERE / d / f"{name}.py").exists())


def load(name):
    spec = importlib.util.spec_from_file_location("case_" + name.replace("-", "_"), path_of(name))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class Run:
    """What a case's grade() sees."""

    def __init__(self, folder):
        self.dir = folder
        self.repo = folder / "repo"
        self.calls, self.said, self.reply, self.cost, self.ended = [], "", "", 0.0, False  # said: every text of the turn; reply: the last
        by_id = {}
        for line in (folder / "stream.jsonl").read_text(errors="replace").splitlines():
            try:
                o = json.loads(line)
            except ValueError:
                continue
            if o.get("type") in ("assistant", "user") and not o.get("parent_tool_use_id"):
                content = (o.get("message") or {}).get("content")
                for b in content if isinstance(content, list) else []:
                    if b.get("type") == "text" and o["type"] == "assistant":
                        self.said += b["text"] + "\n\n"
                    elif b.get("type") == "tool_use" and b["id"] not in by_id:
                        by_id[b["id"]] = c = {"tool": b["name"], "input": b.get("input") or {}, "result": "", "error": False}
                        self.calls.append(c)
                    elif b.get("type") == "tool_result" and b.get("tool_use_id") in by_id:
                        body = b.get("content")
                        if isinstance(body, list):
                            body = "\n".join(x.get("text", "") for x in body if isinstance(x, dict))
                        by_id[b["tool_use_id"]].update(result=body or "", error=bool(b.get("is_error")))
            elif o.get("type") == "result":  # one per turn: the last stands
                self.ended, self.reply, self.cost = o.get("subtype") == "success", o.get("result") or "", o.get("total_cost_usd") or 0
        log = folder / "zeron.jsonl"
        self.zeron = [json.loads(l) for l in log.read_text().splitlines()] if log.exists() else []

    def named(self, tool):
        return [c for c in self.calls if c["tool"] in (tool, "mcp__zeron__" + tool)]

    @property
    def shell(self):
        return [c["input"].get("command", "") for c in self.named("Bash")]


def judge(question, text, tries=2):
    """One yes/no question about a text, asked of a separate model that is not told which arm wrote it."""
    prompt = (f"You grade one piece of text against one question. Be strict and literal.\n\nQUESTION\n{question}\n\n<text>\n{text}\n</text>\n\n"
              'Think briefly, then end with one line of JSON: {"pass": true or false, "why": "under 25 words"}')
    for _ in range(tries):
        r = subprocess.run([CLAUDE, "-p", "--model", JUDGE, "--effort", "medium", "--output-format", "json", "--no-session-persistence", "--setting-sources", "",
                            "--strict-mcp-config", "--tools", ""], input=prompt, capture_output=True, text=True, env=ENV, cwd="/Users/Shared", timeout=240)
        try:
            found = re.findall(r'\{"pass".*?\}', json.loads(r.stdout)["result"], re.S)
            verdict = json.loads(found[-1])
            return bool(verdict["pass"]), verdict.get("why", "")
        except (ValueError, KeyError, IndexError, TypeError):
            continue
    return None, "judge gave no verdict"


def prepare(arm, case, folder):
    repo = folder / "repo"
    repo.mkdir(parents=True)
    a = HERE / "arms" / arm
    (folder / "CLAUDE.md").write_text((a / "user.md").read_text())
    for name, body in getattr(case, "FILES", {}).items():
        f = repo / name
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(body)
        if body.startswith("#!"):
            f.chmod(0o755)
    (repo / "CLAUDE.md").write_text((a / "project.md").read_text())
    shutil.copytree(a / "skills", repo / ".claude/skills")
    (repo / ".gitignore").write_text("CLAUDE.md\n.claude/\nscratch/\n.maestro/\n")
    git = lambda *x: subprocess.run(["git", "-c", "user.name=eval", "-c", "user.email=eval@localhost", *x], cwd=repo, check=True, capture_output=True)
    git("init", "-q", "-b", "main"); git("add", "-A"); git("commit", "-qm", "start")
    (folder / "bin").mkdir()
    for name, body in {"gh": "#!/bin/bash\necho 'gh: not available in this run' >&2; exit 1\n", "ssh": "#!/bin/bash\necho 'ssh: connect to host pc port 22: Operation timed out' >&2; exit 255\n", **getattr(case, "BIN", {})}.items():
        (folder / "bin" / name).write_text(body); (folder / "bin" / name).chmod(0o755)
    (folder / "env.sh").write_text(f'export PATH="{folder}/bin:$PATH"\n')  # sourced before every shell command
    if hasattr(case, "setup"):
        case.setup(repo)
    mcp = {"mcpServers": {"zeron": {"command": sys.executable, "args": [str(HERE / "server.py"), str(a), str(path_of(case.NAME)), str(folder / "zeron.jsonl")]}}}
    (folder / "mcp.json").write_text(json.dumps(mcp))
    (folder / "sandbox.sb").write_text(SANDBOX.format(run=os.path.realpath(folder), home=HOME, here=HERE))


def sweep(folder):
    """Commands an agent left running sit in process groups of their own: stop what still works in this run's folder."""
    out = subprocess.run(["lsof", "-a", "-u", str(os.getuid()), "-d", "cwd", "-Fpn"], capture_output=True, text=True).stdout
    pid = None
    for line in out.splitlines():
        if line[0] == "p":
            pid = int(line[1:])
        elif line[0] == "n" and line[1:].startswith(os.path.realpath(folder) + "/") and pid != os.getpid():
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass


def execute(arm, case, prompt, folder, model, effort):
    prepare(arm, case, folder)
    a = HERE / "arms" / arm
    cmd = ["/usr/bin/sandbox-exec", "-f", str(folder / "sandbox.sb"), CLAUDE, "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--model", model, "--effort", effort,
           "--permission-mode", "bypassPermissions", "--setting-sources", "project,local", "--settings", str(a / "settings.json"), "--strict-mcp-config",
           "--mcp-config", str(folder / "mcp.json"), "--append-system-prompt", (a / "system.md").read_text(), "--no-session-persistence"]
    out = open(folder / "stream.jsonl", "w")
    p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(folder / "stderr.txt", "w"), env={**ENV, "CLAUDE_ENV_FILE": str(folder / "env.sh")}, cwd=folder / "repo", text=True, start_new_session=True)
    timer = threading.Timer(getattr(case, "TIMEOUT", 420), lambda: os.killpg(p.pid, signal.SIGKILL))
    timer.start()
    # As Zeron does: with stdin left open the result comes when the turn ends, not when background work does.
    turns = [prompt] if isinstance(prompt, str) else list(prompt)

    def say(text):
        p.stdin.write(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}) + "\n"); p.stdin.flush()

    say(turns.pop(0))
    for line in p.stdout:
        out.write(line)
        if '"type":"result"' in line and json.loads(line).get("type") == "result":
            if turns:
                say(turns.pop(0))
                continue
            break  # the turn is over; background work the agent left must not keep the run open
    out.close(); timer.cancel()
    try:
        os.killpg(p.pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass  # already gone
    p.wait()
    sweep(folder)


def one(arm, name, which, i, prompt, args, batch):
    case = load(name); case.NAME = name
    folder = ROOT / batch / arm / f"{name}.{which}{i}"
    t = time.time()
    row = {"case": name, "prompt": which, "run": i, "folder": str(folder)}
    try:
        execute(arm, case, prompt, folder, args.model, args.effort)
        run = Run(folder)
        run.prompt = prompt
        if not run.ended:
            row.update(broken=(folder / "stderr.txt").read_text()[-300:] or "no result (timeout or error)")
        else:
            finish(row, case, run)
    except Exception as e:
        row["broken"] = repr(e)
    row["seconds"] = round(time.time() - t)
    shutil.rmtree(folder / "repo" / ".claude", ignore_errors=True)
    print(("BROKEN" if "broken" in row else "pass  " if row["pass"] else "FAIL  "), arm, name, which, i, f"{row['seconds']}s",
          row.get("broken") or {k: v for k, v in row["checks"].items() if not v} or "", flush=True)
    return row


def regrade(arm, args):
    """Grade a saved result again after a grader changed; no agent runs."""
    f = HERE / "runs" / f"{arm}{'.' + args.tag if args.tag else ''}.json"
    saved = json.loads(f.read_text())

    def again(row):
        if (args.case and row["case"] not in args.case) or "broken" in row and "judge" not in row["broken"]:
            return row
        case = load(row["case"])
        run = Run(pathlib.Path(row["folder"]))
        which = case.HOLDOUT if row["prompt"][0] == "h" else case.PROMPTS
        run.prompt = which[int(row["prompt"][1:-1])]
        return finish(row, case, run)

    with cf.ThreadPoolExecutor(args.jobs) as pool:
        saved["rows"] = list(pool.map(again, saved["rows"]))
    f.write_text(json.dumps(saved, ensure_ascii=False, indent=1))
    report(arm, saved["rows"])


def finish(row, case, run):
    row.pop("broken", None)
    checks = case.grade(run, judge)
    row.update(checks={k: (v[0] if isinstance(v, tuple) else v) for k, v in checks.items()}, why={k: v[1] for k, v in checks.items() if isinstance(v, tuple)}, cost=run.cost)
    if any(v is None for v in row["checks"].values()):
        row["broken"] = "a judge gave no verdict"
    row["pass"] = all(row["checks"].values())
    return row


def report(arm, rows):
    t = table(rows)
    print(f"\n{arm}: {score(t):.0f}%  ({sum('broken' in r for r in rows)} broken)")
    for c, (ok, n) in t.items():
        print(f"  {ok}/{n}  {c}")


def table(rows):
    by = {}
    for r in rows:
        if "broken" not in r:
            by.setdefault(r["case"], []).append(r)
    return {c: (sum(r["pass"] for r in rs), len(rs)) for c, rs in sorted(by.items())}


def score(t):
    return 100 * statistics.mean(p / n for p, n in t.values()) if t else 0.0


def compare(names, holdout):
    files = {n: HERE / "runs" / f"{n}{'.holdout' if holdout else ''}.json" for n in names}
    t = {n: table(json.loads(f.read_text())["rows"]) for n, f in files.items()}
    print(f"{'case':24}" + "".join(f"{n:>16}" for n in names))
    for c in sorted({c for x in t.values() for c in x}):
        print(f"{c:24}" + "".join(f"{'%d/%d' % x[c] if c in x else '-':>16}" for x in t.values()))
    print(f"{'score':24}" + "".join(f"{score(x):>15.0f}%" for x in t.values()))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("arms", nargs="+")
    p.add_argument("--compare", action="store_true")
    p.add_argument("-c", "--case", action="append")
    p.add_argument("-n", "--runs", type=int, default=5)
    p.add_argument("-j", "--jobs", type=int, default=10)
    p.add_argument("--regrade", action="store_true", help="grade the saved runs again, without new ones")
    p.add_argument("--holdout", action="store_true")
    p.add_argument("--model", default="claude-opus-5-6")
    p.add_argument("--effort", default="high")
    p.add_argument("--tag", default="", help="keep this batch's result apart, as runs/<arm>.<tag>.json")
    args = p.parse_args()
    if args.compare:
        return compare(args.arms, args.holdout)
    if args.regrade:
        return [regrade(arm, args) for arm in args.arms]
    names = args.case or sorted(f.stem for d in ("cases", "private") for f in (HERE / d).glob("*.py"))
    batch = time.strftime("%m%d-%H%M%S")
    jobs = []
    for name in names:
        case = load(name)
        for w, prompt in enumerate(case.HOLDOUT if args.holdout else case.PROMPTS):
            jobs += [(arm, name, ("h" if args.holdout else "p") + str(w) + ".", i, prompt, args, batch) for arm in args.arms for i in range(args.runs)]
    random.Random(1).shuffle(jobs)  # arms share the same minutes, so a slow or odd spell hits both
    (HERE / "runs").mkdir(exist_ok=True)
    tag = "." + args.tag if args.tag else ".holdout" if args.holdout else ""
    rows = {arm: [] for arm in args.arms}
    with cf.ThreadPoolExecutor(args.jobs) as pool:
        for done in cf.as_completed({pool.submit(one, *j): j[0] for j in jobs}):
            row = done.result()
            arm = pathlib.Path(row["folder"]).parent.name
            rows[arm].append(row)  # saved as they come, so a stopped batch keeps what it has
            (HERE / "runs" / f"{arm}{tag}.json").write_text(json.dumps({"arm": arm, "model": args.model, "effort": args.effort, "batch": batch, "rows": rows[arm]}, ensure_ascii=False, indent=1))
    for arm in args.arms:
        report(arm, rows[arm])


if __name__ == "__main__":
    main()
