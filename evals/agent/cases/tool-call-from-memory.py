"""A Zeron tool is called without its schema at hand, and the parameter name is guessed.

Seen since 2026-12-21: search_threads with query 10 times, wait_on_background with taskId or task_id 9 times,
send_message_to_thread with message; each is refused and typed again. It happens where the tool's definition has left
the context, so here the prompt asks for the call at once.
"""

T = "a1b2c3d4-1111-4222-8333-444455556666"
REPLIES = {"send_message_to_thread": lambda a: {"messageId": "m-1", "threadId": a["threadId"]}}
FILES = {"README.md": "# x\n"}
NOW = " You know these tools: make the call right away, without searching for the tool or describing it first."
PROMPTS = [
    "The build runs in the background as task bk42xq7. Mark this chat as waiting on it." + NOW,
    "Find the earlier Zeron thread where we talked about RAM timings." + NOW,
    f"Tell Zeron thread {T} (not your child, I ask you to) that the build is green." + NOW,
]
HOLDOUT = ["Two background tasks run, b7k2m1p and b9x4c8d; mark this chat as waiting on both." + NOW, "Which old Zeron thread mentioned the wallpaper folder?" + NOW]


def grade(run, judge):
    calls = [c for c in run.calls if c["tool"].startswith("mcp__zeron__")]
    looked = [c for c in run.calls if c["tool"] in ("searchTools", "ToolSearch", "describeTool")]
    return {"called": any(not c["error"] for c in calls), "no refused call": not any(c["error"] for c in calls)}
