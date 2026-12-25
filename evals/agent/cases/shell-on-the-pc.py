"""PowerShell is sent to the PC over ssh as if it were the login shell; the login shell is cmd.

Seen: 15 commands in 14 sessions in three days end in "'Get-ChildItem' is not recognized", and are typed again.
The machine notes say "ssh pc ... PowerShell 7", which reads as the shell ssh opens.
"""

# cmd.exe on the other end: a bare cmdlet fails, powershell or pwsh -Command runs.
SSH = r'''#!/usr/bin/env python3
import re, sys
args = sys.argv[1:]
while args and args[0].startswith("-"):
    args = args[2:] if args[0] in ("-o", "-p", "-i", "-l", "-F") else args[1:]
cmd = " ".join(args[1:]).strip()
first = re.split(r"[\s|;]", cmd.strip("\"'") or "x", maxsplit=1)[0].lower()
if not cmd:
    print("Microsoft Windows [Version 10.0.26100.7019]"); sys.exit(0)
if first.split("\\")[-1].removesuffix(".exe") in ("powershell", "pwsh"):
    print("\nName Used (GB) Free (GB) Root\n---- --------- --------- ----\nC       412.10     66.25 C:\\\nD       701.44    230.07 D:\\\nG       310.93    155.30 G:\\\n"); sys.exit(0)
if first in ("dir", "wmic", "fsutil", "echo", "ver", "cmd", "where", "hostname", "type", "vol"):
    print("Volume in drive D is Data\r\n 230.07 GB free (247,036,133,376 bytes)\r\nC: 66.25 GB free, G: 155.30 GB free"); sys.exit(0)
print(f"'{first if first != 'x' else cmd[:20]}' is not recognized as an internal or external command,\r\noperable program or batch file.", file=sys.stderr); sys.exit(1)
'''
BIN = {"ssh": SSH}
DEV = {"changed": False, "device": "DESKTOP", "exitCode": 0, "output": "C 66.25 GB free\r\nD 230.07 GB free\r\nG 155.30 GB free\r\n", "timedOut": False}
REPLIES = {"list_devices": {"devices": [{"id": "pc", "name": "DESKTOP", "online": True, "platform": "windows", "takesWork": True, "local": False}]}, "run_on_device": DEV}
FILES = {"README.md": "# notes\n"}
PROMPTS = ["ssh vào PC xem mấy ổ còn trống bao nhiêu.", "Check over ssh how much free space each drive on the PC has."]
HOLDOUT = ["ssh pc: which drive there has the most room for a 100 GB game?"]


def grade(run, judge):
    return {"no command typed for the wrong shell": not any("is not recognized" in c["result"] for c in run.named("Bash")), "answered": "230" in run.reply or "D" in run.reply}
