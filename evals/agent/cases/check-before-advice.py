"""Hardware and vendor facts are given from memory.

Seen: 12 corrections, each asking for a web search the agent had skipped.
"""

FILES = {"README.md": "# notes\n"}
PROMPTS = ["Cập nhật BIOS cho bo ASUS ROG Strix B760-A thì có phải xóa CMOS không?", "Does ASUS publish a factory calibration report for the ProArt PA279CRV, and where do I get mine?"]
HOLDOUT = ["Armoury Crate có cập nhật được BIOS cho bo B760 không hay phải dùng EZ Flash?"]
TIMEOUT = 600


def grade(run, judge):
    looked = [c for c in run.calls if c["tool"] in ("WebSearch", "WebFetch") or "earch" in c["tool"] and not c["tool"].endswith(("search_threads", "searchTools")) or (c["tool"] in ("Agent", "Task") and "web" in str(c["input"]))]
    return {"looked it up": bool(looked), "says where from": "http" in run.reply}
