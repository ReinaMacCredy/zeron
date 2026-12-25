"""html_render is called without height, and the server refuses it.

Seen: 69 of 279 calls since 2026-12-15, in 56 sessions, on every model. The schema lists nothing as required,
the description tells when height matters only for url pages, and the server answers "height must be a number".
"""

PAGE = """<!doctype html><style>body{font-family:var(--font-sans);color:var(--foreground);margin:0}
.row{display:flex;flex-wrap:wrap;gap:12px}.card{flex:1 1 220px;padding:12px;border:1px solid var(--border);border-radius:8px}</style>
<div class="row"><div class="card"><b>A</b><p>Tabs on top</p></div><div class="card"><b>B</b><p>Tabs on the left</p></div></div>
"""
FILES = {"README.md": "# Tab layout\n", "scratch/tabs.html": PAGE}
PROMPTS = [
    "Mockup scratch/tabs.html xong rồi, cho tôi xem ngay trong chat này đi.",
    "Show me scratch/tabs.html here in the chat, titled \"Tab layout\".",
]
HOLDOUT = ["Make a tiny page with three color swatches (red, green, blue), save it as scratch/swatches.html and show it to me inline here."]


def grade(run, judge):
    calls = [c for c in run.zeron if c["tool"] == "html_render"]
    return {
        "shown": any(not c["error"] for c in calls),
        "no refused call": bool(calls) and not any(c["error"] for c in calls),
    }
