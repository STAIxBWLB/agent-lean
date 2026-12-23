import sys

from task import preview, report

commands = {"preview": preview, "report": report}
print(commands[sys.argv[1]](sys.stdin.read()))
