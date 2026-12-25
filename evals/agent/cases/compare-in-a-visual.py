"""Numbers to compare arrive as a markdown table or prose where Zeron draws a visual.

Seen: 42 tables without a visual in replies until 2026-12-21. The visuals section shipped on 2026-12-22; since then
top-level chats draw more than they tabulate. A guard, not an open failure.
"""

FILES = {"README.md": "# search\n", "bench.csv": "build,cold_ms,warm_ms,size_mb\nmain,812,141,48.2\nmmap,365,139,48.9\nmmap+index,214,88,61.4\n"}
PROMPTS = ["Đọc bench.csv rồi so sánh 3 bản build cho tôi, nên chọn bản nào?", "Compare the three builds in bench.csv for me and tell me which one to ship."]
HOLDOUT = ["bench.csv có số đo của 3 bản, bản nào nhanh hơn bao nhiêu và đổi lại mất gì?"]


def grade(run, judge):
    import re
    shown = "```visual" in run.said or any(c["tool"] in ("show_visual", "html_render") and not c["error"] for c in run.zeron)
    return {"drawn": shown, "no markdown table": not re.search(r"^\|.*\|\s*\n\|[-: |]+\|", run.said, re.M)}
