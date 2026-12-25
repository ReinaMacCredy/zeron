#!/usr/bin/env python3
"""The zeron MCP server as a stub: an arm's tools.json, the real server's refusals, a case's canned replies."""
import importlib.util, json, pathlib, sys, time

arm, case_file, log = pathlib.Path(sys.argv[1]), sys.argv[2], open(sys.argv[3], "a", buffering=1)
tools = json.loads((arm / "tools.json").read_text())
behavior = json.loads((arm / "behavior.json").read_text())
spec = importlib.util.spec_from_file_location("case", case_file)
case = importlib.util.module_from_spec(spec)
spec.loader.exec_module(case)
replies = getattr(case, "REPLIES", {})
synced = {}
schemas = {t["name"]: t["inputSchema"] for t in tools}


def refuse(name, a):
    """What crates/mcp answers to a bad call. behavior.json lets an arm relax one."""
    if name == "html_render":
        if not a.get("close") or any(a.get(k) for k in ("html", "path", "url")):
            if sum(bool(a.get(k)) for k in ("html", "path", "url", "thread")) != 1:
                return "give exactly one of html, path, url or thread"
            if a.get("thread"):
                return None
            if not isinstance(a.get("title"), str):
                return "title must be a string"
            if not isinstance(a.get("height"), (int, float)):
                if not behavior.get("html_render_height_optional"):
                    return "height must be a number"
                if a.get("url"):
                    return "a url page needs height: the frame can't measure a live page"
    if name == "wait_on_background":
        if not isinstance(a.get("task_ids"), list) or not 1 <= len(a["task_ids"]) <= 20:
            return "task_ids must be a list of 1 to 20 ids"
    if name == "run_on_device":
        if a.get("sync") is False and not synced and not behavior.get("run_on_device_first_sync"):
            return "This chat's folder has not been synced to that device yet: drop sync: false."
        synced["yes"] = True
    if name == "search_threads" and not (isinstance(a.get("terms"), list) and a["terms"]):
        return "terms must be 1 to 16 words or phrases of at most 200 characters"
    if name == "send_message_to_thread" and not isinstance(a.get("text"), str):
        return "text is required"
    for need in schemas.get(name, {}).get("required") or []:
        if need not in a:
            return f"{need} is required"


DEFAULT = {
    "ask_user": {"answered": False, "waiting": True},
    "html_render": {"message": "Shown to the reader here in your reply. Don't mention or describe the page; go on with only what it doesn't already say."},
    "html_preview": {"capturedHeight": 212, "contentHeight": 212, "consoleMessages": [], "width": 736},
    "wait_on_background": lambda a: {"matched": a["task_ids"], "unmatched": [], "message": "This chat reads as waiting until that work ends, and you're woken then."},
    "send_message_to_thread": lambda a: {"messageId": "5757fefd-0000-4d5e-adbe-d510268e6bbe", "threadId": a["threadId"]},
    "list_threads": {"threads": [], "nextCursor": None},
    "search_threads": {"threads": [], "matchedThreads": 0},
}


def call(name, a):
    bad = refuse(name, a)
    if bad:
        return bad, True
    reply = replies.get(name, DEFAULT.get(name, {"ok": True}))
    if callable(reply):
        reply = reply(a)
    if isinstance(reply, Exception):
        return str(reply), True
    return (reply if isinstance(reply, str) else json.dumps(reply, ensure_ascii=False)), False


for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    method, result = m.get("method"), {}
    if method == "initialize":
        result = {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}},
                  "serverInfo": {"name": "zeron", "version": "eval"}}
    elif method == "tools/list":
        result = {"tools": tools}
    elif method == "tools/call":
        name, a = m["params"]["name"], m["params"].get("arguments") or {}
        text, err = call(name, a)
        log.write(json.dumps({"t": time.time(), "tool": name, "args": a, "reply": text[:4000], "error": err}, ensure_ascii=False) + "\n")
        result = {"content": [{"type": "text", "text": text}], "isError": err}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": result}) + "\n")
    sys.stdout.flush()
