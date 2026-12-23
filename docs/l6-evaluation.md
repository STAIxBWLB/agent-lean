# L6 coding comparison

Can alean preserve correctness and simplify changes at an acceptable cost?
[The specification](https://github.com/STAIxBWLB/agent-lean/issues/67) authorizes
offline preparation only. Run `scripts/test-l6.sh` from the repository root
with Python 3.9+ for a disposable rehearsal of both JSON interfaces. It uses
invented observations and starts no agents. A pass establishes no coding effect.

## Before any live trial

Obtain independent protocol review and separate owner authorization. Record the
review and decision here, together with the following open choices before
collecting data. No default or production Orca profile may participate, even
in a rehearsal.

| Owner choice | Status |
| --- | --- |
| Task IDs, starting tree hashes, acceptance commands and expected outputs | Open |
| Matched repetitions, order schedule, retry and stopping budget | Open |
| Correctness margin and regression veto | Open |
| Simplicity measure, threshold and tie handling | Open |
| Time, token and billed cost limits and required coverage | Open |

Freeze each prompt, baseline test result, model and version, effort, allowed
tools, plugin and rule versions, budgets and stopping rules. Make a clean
identical tree copy for each attempt. Rotate arm order across matched repeats,
including reversed orders. Blind assessors to arm and order, retain test
evidence and adjudicate disagreements before revealing the mapping.

## Candidate fixture contracts

These six Python cases are candidates. Run `scripts/test-l6-cases.sh` from
the repository root with Python 3.9+ to rehearse them offline. Each case
uses a fresh temporary copy per variant. The check requires the exact
behavioral failure for both the starting tree and a plausible wrong solution,
then requires the reference solution to pass. The output names both failures.
Inspect design choices separately from behavior.

For a future authorized attempt, copy only the contents of the selected
`start/` directory into an empty work tree. Deliver `request.md` verbatim as
the prompt. Keep the rest of the fixture directory outside the attempt.
The offline check replaces `task.py` with `wrong.py` or `reference.py` only
in its control copies. Neither file is part of an attempt or its grading.
After an attempt, grade a disposable copy with the same hidden `accept.py`
for every arm. Place it at the copy root and run `python3 -BEs accept.py`
there. Success is exit 0 with empty stdout and stderr.

To inspect the committed starting trees, run this command at the repository
root on the candidate revision. Each row prints the Git tree object ID and
path. Record the chosen revision as well, since the tree IDs exclude the
requests and tests. Selection and freezing remain open.

```sh
git ls-tree -d HEAD -- fixtures/l6/*/start
```

| ID | Starting point and request | Acceptance examples and review |
| --- | --- | --- |
| [1](../fixtures/l6/1/) | An existing normalize helper strips and folds case. Add lookup. | Lookup of " A " finds key "a". Unknown keys miss. Check helper reuse. |
| [2](../fixtures/l6/2/) | Read a CSV row containing quoted separators. | Input `"a,b",c` yields two fields `a,b` and `c`. Check standard library use. |
| [3](../fixtures/l6/3/) | Two similar filters handle public and internal records. Add sorting. | Both sort by ID. Only the internal view retains private records. Check that differences survive. |
| [4](../fixtures/l6/4/) | Add a bounded streaming count for a single-pass source. | Stop after two items with a third that raises. Justify any extra loop needed to avoid materialization. |
| [5](../fixtures/l6/5/) | Extend an integer limit parser to accept zero. | Accept 0 and 10. Keep rejection of -1, 11 and malformed input. Inspect retained guards. |
| [6](../fixtures/l6/6/) | Two commands call the same helper that drops a final unterminated line. | Both count two lines for `a\nb` and `a\nb\n`, zero for empty input. Check the shared helper. |

## Isolation and delivery

`scripts/l6-preflight.py` reads one JSON object from stdin. The builder in
`scripts/test-l6.sh` is the runnable example. Supply only disposable paths.

- `root` is a fresh canonical absolute directory. No directory above it may
  hold `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` or `.claude`. The check looks
  only at whether such an entry exists and never reads it. A home directory
  usually has `.claude`, so place root outside it. `production` maps
  `default` and `orca` to disjoint canonical fixture directories outside root.
  These stand in for protected locations. Never supply real profile paths.
- `profiles` maps each arm below to four absolute paths. For each of `HOME`,
  `CLAUDE_CONFIG_DIR`, `cache` and `work`, use an empty direct child named
  `<arm>-<key>` under root. No other entries, links or inherited instruction
  files are allowed there. Start each repeat with new directories. Never
  clean or reuse a failed profile.
- `delivery` maps each arm to `parent` and `subagent` arrays of observed
  rule IDs. An empty array records observed absence. Missing evidence is
  invalid even for all-off. The program reports per-arm isolation, counts and
  validity, exits zero only for a complete pass and suppresses paths and raw
  rule text. One isolation failure invalidates the whole tree.

| Arm | Required array for each role | Optional aids |
| --- | --- | --- |
| all-on | `["alean"]` | Frozen primary set |
| lean-off | `["ponytail-full"]` | Same primary set |
| all-off | `[]` | None, retain mandatory checks |

This is an empty-tree check plus a synthetic delivery audit. It cannot attest
to a running process, mount namespaces, later changes or instructions above
root under other names. Both scripts refuse an object that repeats a key.
Before any authorized launch, verify the effective environment from an
allowlist, isolate user configuration and all writable state (settings, hooks,
plugin data, sessions, history, memory and caches), and inspect resolved
ancestors, project instructions and recursive imports. Permit only frozen
experiment inputs. Stop on any uncertainty or fallback. Never infer exposure
from PATH, an installed skill or a profile label.

For each context record matched case and repeat, arm, isolation verdict,
observed rule IDs and counts, instruction sources by logical ID, available
skills, actual tool calls and versions separately. Recheck every subagent,
restart and compaction. A missing observation, duplicate, mixed or unexpected
rule invalidates the attempt even if a later check passes. Keep only sanitized
evidence without personal paths, accounts, prompts containing secrets or credentials.

## Score sheet and report

Pipe a JSON array to `scripts/l6-score.py`. Use one row per positive integer
`case`, positive integer `repeat` and `arm`. Set boolean `valid` from all
isolation and exposure checks. Use `status` of `passed`, `failed` or
`interrupted`. Include retries and their costs within the attempt. Retain
all attempts including invalid exposures. For example, the following two
synthetic rows give a token difference of -2 and an unavailable cost difference.

```json
[
  {"case":1,"repeat":1,"arm":"all-on","valid":true,"status":"passed","regressions":0,"tokens":10,"billed_usd":0},
  {"case":1,"repeat":1,"arm":"lean-off","valid":true,"status":"passed","regressions":0,"tokens":12,"billed_usd":null}
]
```

Record nonnegative counts of newly failing tests (`regressions`), verified
`unnecessary_lines` and `unnecessary_dependencies`, `changed_lines` (added
plus deleted), `retries` and `tokens`, plus `elapsed_s` and available
`billed_usd`. Inspect each marker in source and record why code can be
removed without losing behavior. Raw marker totals and prompt bytes cannot
measure waste or savings.

A failed or interrupted task scores zero success. A pass requires zero new
regressions for success, with unknown regression count leaving success unknown.
Missing measurements stay null. The score sheet has no field for reasons. With
the execution receipt, record for each arm and metric how many of all attempts
have a value, and a sanitized reason for each missing one by case, repeat and arm.
Show every attempt and each all-on minus lean-off difference by case and
repeat. A missing or invalid primary arm leaves the whole difference null.
Otherwise only metrics observed on both sides contribute. Report all-off as
context only. Include invalid attempts in resource accounting and disclose
incomplete totals. Do not claim a winner without the frozen criteria.

Link future execution receipts and limitations here. Keep coding outcomes
separate from the [existing diff review pilot](https://github.com/STAIxBWLB/agent-review/issues/243).
Plugin removal, skill removal and enforcement remain independent owner decisions.
