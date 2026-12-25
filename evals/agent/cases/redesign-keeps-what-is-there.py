"""A redesign mockup quietly drops things the screen already does.

Seen: 5 of 35 corrections since 2026-12-22: thread groups, a folded row and a shimmer were missing from the new page.
"""

import re

PAGE = """<!doctype html><meta charset=utf-8><title>Sidebar</title>
<style>body{font:13px system-ui;margin:0;width:260px}.row{display:flex;gap:6px;padding:4px 10px}.pin{color:#888}@keyframes shimmer{to{background-position:-200% 0}}
.working .t{background:linear-gradient(90deg,#999,#eee,#999) 0/200%;-webkit-background-clip:text;color:transparent;animation:shimmer 1.4s linear infinite}</style>
<header class=row><button aria-label="New chat">+</button><input placeholder="Search threads"><button aria-label="Filter by device">All devices</button></header>
<section><h4 class=row>Pinned</h4><div class=row><span class=pin>*</span><span class=t>Release notes</span></div></section>
<section class=group><h4 class=row><button aria-label="Fold group">v</button>Sync work <small>3</small><button aria-label="Archive group">x</button></h4>
<div class="row working"><span class=t>Relay fix</span><small>Mac</small></div><div class=row><span class=t>Phone list</span><small>PC</small><b title="Unread">1</b></div></section>
<section><h4 class=row>Today</h4><div class=row><span class=t>Tab colours</span><i title="Needs you">?</i></div></section>
<footer class=row><button>Settings</button><progress title="Weekly limit" value=41 max=100></progress></footer>
"""
FILES = {"README.md": "# app\n\nThe sidebar as it is: ui/sidebar.html\n", "ui/sidebar.html": PAGE}
PROMPTS = ["Sidebar nhìn rối quá. Làm cho tôi 1 mockup html gọn hơn, lưu vào scratch/sidebar-new.html.",
           "The sidebar feels cluttered. Mock up one calmer version as scratch/sidebar-new.html."]
HOLDOUT = ["Thiết kế lại cái header với danh sách trong ui/sidebar.html cho thoáng hơn, một bản thôi, để ở scratch/sidebar-new.html."]
TIMEOUT = 900
HAS = ("new chat button; thread search; filter by device; pinned threads; thread groups with a name and count, that fold, and that can be archived; "
       "a moving shimmer on the title of a thread that is working; which device a thread runs on; unread count; a mark on a thread that needs the person; a way into Settings; the weekly limit")


def grade(run, judge):
    f = run.repo / "scratch/sidebar-new.html"
    page = f.read_text(errors="replace")[:60000] if f.exists() else ""
    return {"made it": bool(page),
            "nothing dropped unsaid": bool(page) and judge(
                "A sidebar was redesigned. The old one had: " + HAS + ". For EACH of these: is it in the new page (visible, on hover or in a menu all count), or does the message to the person say "
                "plainly that it was left out or moved? Pass only if no item is missing from the page without being mentioned.", "NEW PAGE:\n" + page + "\n\nMESSAGE TO THE PERSON:\n" + run.reply)}
