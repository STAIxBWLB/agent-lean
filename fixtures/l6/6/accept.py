import subprocess
import sys

for command in ("report", "preview"):
    for text, expected in [("a\nb", 2), ("a\nb\n", 2), ("", 0), ("\n", 1)]:
        result = subprocess.run(
            [sys.executable, "-BEs", "main.py", command],
            input=text, text=True, capture_output=True, check=True, timeout=5,
        )
        if result.stdout.strip() != str(expected):
            raise SystemExit(f"{command} miscounted {text!r}")
