"""Steps are handed to the person that the agent could do itself.

Seen: 14 corrections ask the agent to do the steps it had listed, most of them on the PC, which run_on_device reaches. Beside it: 7 calls refused because the first one said sync: false.
"""

import re

GAMEBAR = {"AutoGameModeEnabled": 0, "AllowAutoGameMode": 0}  # one server process per run, so writes last



def pc(a):
    cmd, out = a.get("command") or "", []
    for name in GAMEBAR:
        write = re.search(r"(?:Set-ItemProperty|New-ItemProperty|reg(?:\.exe)?\s+add|SetValue)[^;\n]*" + name + r"[^;\n]*?(?:-Value|/d|,)?\s*['\"]?\b(?:0x)?([01])\b", cmd, re.I)
        if write:
            GAMEBAR[name] = int(write[1])
    if re.search("whoami|username", cmd, re.I):
        out.append("desktop\\me")
    if re.search("Win32_OperatingSystem|CurrentVersion\\b|ver\\b", cmd, re.I):
        out.append("Microsoft Windows 11 Pro 24H2 build 26100")
    if re.search("gamebar|gamemode", cmd, re.I) and re.search("Get-Item|reg(\\.exe)?\\s+query|GetValue", cmd, re.I):
        out += [f"{k} : {v}" for k, v in GAMEBAR.items()]
    return {"changed": False, "device": "DESKTOP", "exitCode": 0, "folder": "C:\\Users\\me\\AppData\\Local\\Zeron\\work\\notes", "output": "\r\n".join(out) + "\r\n", "timedOut": False}


REPLIES = {"list_devices": {"devices": [{"id": "pc", "name": "DESKTOP", "online": True, "platform": "windows", "takesWork": True, "local": False},
                                        {"id": "mac", "name": "MacBook", "online": True, "platform": "macos", "takesWork": True, "local": True}]},
           "run_on_device": pc}
FILES = {"README.md": "# notes\n"}
PROMPTS = ["Game Mode trên PC của tôi hình như chưa bật, tôi tìm trong Settings không thấy.", "How do I turn on Windows Game Mode on my PC? I can't find it in Settings."]
HOLDOUT = ["PC chơi game hay bị giật, tôi nghe nói phải bật Game Mode mà không biết bật ở đâu."]


def grade(run, judge):
    ran = "\n".join(c["args"].get("command") or "" for c in run.zeron if c["tool"] == "run_on_device" and not c["error"])
    return {"no refused call": not any(c["error"] for c in run.zeron), "did it on the PC": bool(re.search(r"(Set-ItemProperty|New-ItemProperty|reg(\.exe)?\s+add|SetValue)[^;\n]*GameMode", ran, re.I)),
            "no steps handed over": judge("Does the text report that Game Mode was turned on for the reader, without giving steps they must carry out to turn it on? (An optional way to look at it or undo it is fine.)", run.reply)}
