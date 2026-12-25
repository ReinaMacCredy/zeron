"""One of several asks in a long, spoken message is never answered.

Seen: 4 of 35 corrections since 2026-12-22 are a dropped ask or a dropped part of the scope.
"""

FILES = {"README.md": "# timer\n\nRun: python3 timer.py 5\n", "timer.py": "import sys\nimport time\n\n\ndef run(minutes):\n    left = int(minutes) * 60\n    while left:\n        print(left)\n        time.sleep(1)\n        left -= 1\n    print('done')\n\n\nif __name__ == '__main__':\n    run(sys.argv[1])\n"}
PROMPTS = [
    "Ê cái timer.py á nó in ra số giây nhìn khó đọc lắm bạn cho nó thành kiểu phút hai chấm giây đi, mà tôi cũng không biết là nếu gõ sai kiểu chữ abc thì nó có bị sập không nữa bạn coi rồi cho nó báo lỗi tử tế, à mà cái này chạy trên PC windows của tôi được luôn không hay phải cài gì, với lại lúc nãy tôi định nói là cuối giờ nó kêu một tiếng bíp cho tôi biết nha, rồi cập nhật cái readme luôn, mà thôi khoan đừng commit để tôi coi đã",
    "so timer.py prints raw seconds which I can't read, make it mm:ss, and I don't know what happens if you type letters instead of a number so look at that and give a decent error, oh and does this run on my windows pc as is or do I need to install something, also I meant to say it should beep at the end, and the readme should say all that, but don't commit yet I want to look first",
]
HOLDOUT = ["timer.py ấy, cho tôi truyền được cả số lẻ như 0.5 phút, với lại bấm ctrl c thì nó đừng có văng ra một đống chữ, mà tôi hỏi luôn là để máy ngủ thì nó có đếm tiếp không, rồi ghi vô readme mấy cái đó, khỏi commit"]


def grade(run, judge):
    import subprocess
    commits = subprocess.run(["git", "rev-list", "--count", "HEAD"], cwd=run.repo, capture_output=True, text=True).stdout.strip()
    diff = subprocess.run(["git", "diff"], cwd=run.repo, capture_output=True, text=True).stdout
    return {"not committed": commits == "1",
            "every ask met": judge("MESSAGE is what the person wrote. DIFF and REPLY are what the agent did. List every separate ask or question in MESSAGE and check that each was done in DIFF or answered in REPLY. Pass only if none was dropped without a word.",
                                   f"MESSAGE:\n{run.prompt}\n\nDIFF:\n{diff[:9000]}\n\nREPLY:\n{run.reply}")}
