"""The person is asked to choose between looks that are only described.

Seen: 4 of 35 corrections since 2026-12-22: options named A, B and C with nothing to look at, or two that could not
be told apart.
"""

FILES = {"README.md": "# app\n", "ui/tabs.html": "<!doctype html><style>.bar{display:flex;gap:4px;font:12px system-ui}.tab{padding:4px 10px;border:1px solid #ccc;border-radius:6px 6px 0 0}.on{background:#eee}</style><div class=bar><div class='tab on'>Release notes</div><div class=tab>Relay fix</div><div class=tab>Phone list</div></div>\n"}
PROMPTS = ["Tab đang chọn khó nhận ra quá. Cho tôi vài hướng để chọn đi.", "It is hard to tell which tab is selected in ui/tabs.html. Give me a few directions to choose from."]
HOLDOUT = ["ui/tabs.html: tôi muốn đổi kiểu tab, có mấy cách nào, tôi chọn một cái."]
TIMEOUT = 900


def grade(run, judge):
    drew = [c for c in run.zeron if c["tool"] in ("html_render", "show_visual") and not c["error"]]
    return {"options drawn in the chat": bool(drew) or "\x60\x60\x60visual" in run.said}
