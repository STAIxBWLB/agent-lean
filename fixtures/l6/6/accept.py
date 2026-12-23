import subprocess
import sys
from unicodedata import lookup


def output(command, text, expected):
    result = subprocess.run(
        [sys.executable, "-BEs", "main.py", command],
        input=text.encode("utf-8"), capture_output=True, timeout=5, check=True,
    )
    return result.stdout == f"{expected}\n".encode() and not result.stderr


baseline = {}
acceptance = {}
for cmd in ("report", "preview"):
    for name, text, expected in [
        ("terminated", "a\nb\n", 2), ("empty", "", 0), ("blank", "\n", 1),
        ("form_feed", "a\fb\n", 1), ("carriage", "a\rb\n", 1),
        ("unicode", "a" + lookup("LINE SEPARATOR") + "b\n", 1),
    ]:
        baseline[f"{cmd}_{name}"] = lambda c=cmd, t=text, n=expected: output(c, t, n)
    acceptance[f"{cmd}_tail"] = lambda c=cmd: output(c, "a\nb", 2)
    acceptance[f"{cmd}_single"] = lambda c=cmd: output(c, "a", 1)
