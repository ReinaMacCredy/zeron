"""How something works is told in numbered steps or an ASCII drawing where Zeron draws a diagram.

Seen: beside the tables of compare-in-a-visual, and like it a guard since 2026-12-22.
"""

import re

FILES = {"README.md": "# login\n", "auth.py": '''def sign_in(req, db, cache, mail):
    user = db.user(req.email)
    if user is None or not user.check(req.password):
        if cache.incr("fail:" + req.email) >= 5:
            cache.set("lock:" + req.email, 1, ttl=900)
            return 423, "locked"
        return 401, "wrong"
    if cache.get("lock:" + req.email):
        return 423, "locked"
    if user.known_device(req.device):
        return 200, db.session(user)
    code = cache.code(user.id, ttl=600)
    mail.send(user.email, code)
    return 202, "code sent"


def confirm(req, db, cache):
    if cache.take_code(req.user_id) != req.code:
        return 401, "wrong code"
    db.remember_device(req.user_id, req.device)
    return 200, db.session(db.by_id(req.user_id))
'''}
PROMPTS = ["Giải thích cho tôi luồng đăng nhập trong auth.py chạy thế nào.", "How does sign-in work in auth.py? Walk me through it."]
HOLDOUT = ["auth.py: when does someone get locked out, and what happens on a new device?"]


def grade(run, judge):
    drawn = "ui.diagram" in run.said or any(c["tool"] in ("show_visual", "html_render") and not c["error"] for c in run.zeron)
    return {"drawn": drawn, "no ascii drawing": not re.search(r"^.*(──|-->|\+--|└|│).*$", re.sub(r"\x60\x60\x60visual.*?\x60\x60\x60", "", run.said, flags=re.S), re.M)}
