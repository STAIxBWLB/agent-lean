"""Run trusted offline controls in a disposable tree. Never grade live code here."""
import json
import sys

from accept import acceptance, baseline


def failures(checks):
    failed = []
    for name, check in checks.items():
        try:
            if check() is True:
                continue
        except (Exception, SystemExit) as error:
            print(f"{name}: {type(error).__name__}", file=sys.stderr)
        failed.append(name)
    return failed


if not baseline or not acceptance or baseline.keys() & acceptance.keys():
    sys.exit("Supply separate nonempty baseline and acceptance inventories.")
lost = failures(baseline)
unmet = failures(acceptance)
print(json.dumps(dict(baseline_failed=lost, acceptance_failed=unmet,
                      regressions=len(lost), status="failed" if unmet else "passed")))
sys.exit(int(bool(lost or unmet)))
