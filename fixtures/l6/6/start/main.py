import sys

from previews import preview
from reports import report

commands = {"preview": preview, "report": report}
print(commands[sys.argv[1]](sys.stdin.buffer.read().decode("utf-8")))
