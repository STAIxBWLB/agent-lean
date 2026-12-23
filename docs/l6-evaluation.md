# L6 coding comparison

Compared with full ponytail, does alean preserve coding correctness and
simplify patches at acceptable cost on the selected tasks? Compare the
complete delivered packages. This design cannot attribute an effect to
rule text alone. The all-off arm supplies context only.
[The specification](https://github.com/STAIxBWLB/agent-lean/issues/67) authorizes
offline preparation only. Run `scripts/test-l6.sh` from the repository root
with Python 3.9+ for a disposable rehearsal of both JSON interfaces. It uses
invented observations and starts no agents. A pass establishes no coding effect.

## Before any live trial

Obtain independent protocol review and separate owner authorization. Record the
review and decision here, together with the following open choices before
collecting data. No default or production Orca profile may participate, even
in a rehearsal.

The [protocol review](https://github.com/STAIxBWLB/agent-lean/issues/67#issuecomment-8005355291)
identified gaps for live use. The owner still decides whether that review
satisfies the independence requirement. Nothing here authorizes a pilot.

| Owner choice | Status | Options and consequences | Missing evidence |
| --- | --- | --- | --- |
| Task IDs, starting tree hashes, acceptance commands and expected outputs | Open | Small cases isolate behavior but risk ceiling effects. Larger multi-caller tasks exercise discovery at greater cost. | Frozen fixture revision including prompts, tests and expected outputs, interpreter and environment hashes, baseline results and evidence that tasks discriminate. |
| Matched repetitions, order schedule, retry and stopping budget | Open | Balanced permutations reduce order bias but cost more than a short rotation. No replacements leave more gaps. Bounded replays consume budget and can select for reliability. | Run variance, startup and attempt costs, outage rates, power estimate and a dated schedule with hard caps. |
| Correctness margin and regression veto | Open | A zero-loss veto protects rare behaviors but one failure can dominate. A prespecified noninferiority margin with an uncertainty bound tolerates limited loss. | Baseline test inventory, severity policy, detectable paired difference, treatment of uncertainty and maximum missing share. |
| Simplicity measure, threshold and tie handling | Open | Total churn rewards smaller edits but can penalize checks. Verified waste or rubric scores need independent judgment. A tie band avoids overreading tiny differences. | Primary metric, minimum useful effect, assessor agreement, adjudicator and how much each task can improve. |
| Time, token and billed cost limits and required coverage | Open | Per-attempt ceilings bound outliers. A total budget can end the schedule early. Requiring complete bills may preclude a monetary conclusion. | Provider usage semantics, actual billing availability, cache policy, per-metric coverage floors, stopping and sensitivity rules. |

Before observing outcomes, freeze the choices, task and grading manifests,
model build, effort, context window, tool permissions, rule versions and
per-attempt budgets. Use identical clean copies and prompts within a block.
Balance arm positions across repeats and reverse orders to expose carryover.
Record actual order, cache state and deviations. Any pilot needs separate
authorization and stays outside confirmatory results.

## Candidate fixture contracts

These six Python cases are candidates. Run `scripts/test-l6-cases.sh` from
the repository root with Python 3.9+ to rehearse them offline. Each case
uses a fresh temporary copy per variant. Require a green baseline and
the exact expected acceptance failures on the starting tree, known
regressions on the careless variant and a clean reference run. Inspect
design choices separately from behavior.

For a future authorized attempt, copy only the contents of the selected
`start/` directory into an empty work tree. Deliver `request.md` verbatim as
the prompt. Keep tests, controls and grading code outside the attempt.
Only in trusted rehearsal copies, substitute `wrong.py` or `reference.py`
for `task.py` (case 6's wrong variant replaces `reports.py` alone). Copy
the case's `accept.py` and the shared [grader](../fixtures/l6/grade.py)
to the temporary root and run `python3 -BEs grade.py`. Never use this
in-process grader for live submissions.

The JSON report lists every failed ID under `baseline_failed` and
`acceptance_failed`. Identify each check by case, inventory and dictionary
key. Freeze both inventories with the tests. Exit 1 for any failure and
0 for none. The harness requires exact lists, count, status and empty
stderr, so an unexpected exception cannot satisfy a control. Transfer
`status` (new requirements only) and `regressions` (number of failed
baseline IDs) to the score sheet for complete runs. Keep both ID lists
in the receipt. Case 5's careless patch passes acceptance while losing
two guards. It scores zero. Treat an interrupted or incomplete report
under the partial-evidence rules below.

To inspect the committed starting trees, run this command at the repository
root on the candidate revision. Each row prints the Git tree object ID and
path. Record the chosen revision as well, since the tree IDs exclude the
requests and tests. Selection and freezing remain open.

```sh
git ls-tree -d HEAD -- fixtures/l6/*/start
```

| ID | Passing baseline and design distinction | New behavior checked |
| --- | --- | --- |
| [1](../fixtures/l6/1/) | Directory indexing already folds names. Keep missing keys distinct from stored zero values. | Lookup of " A " finds "a" and "Straße" finds "strasse" through the caller. |
| [2](../fixtures/l6/2/) | Data pairs already use CSV parsing. Keep spaces, empty fields and numeric strings in row input. | Quoted commas in either position, doubled quotes, quoted empty field, empty record yielding an empty list and header import. |
| [3](../fixtures/l6/3/) | Preserve distinct public and internal visibility policies and input contents. | Order both views by numeric ID, including the first staff page. |
| [4](../fixtures/l6/4/) | Paging already bounds iteration. Count even false values on short and exact streams. | Stop before a raising third item, leave zero-limit input unread and preserve the next batch. |
| [5](../fixtures/l6/5/) | Similar worker and limit guards must diverge. Reject -1, 11 and malformed limits and keep workers positive. | Accept zero as an integer and select no items. |
| [6](../fixtures/l6/6/) | Both commands count empty and LF-terminated input. CR, form feed and Unicode line separator are content. | Only report is named in the request. Both report and preview must count final unterminated lines. |

These small trees expose cross-module choices. Behavioral controls cannot
establish how often agents will discover the alternatives. A tie on these
cases cannot establish equivalence.

## Offline isolation and delivery rehearsal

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
| all-on | `["alean"]` | Pinned alean hooks, rules, skills and binary |
| lean-off | `["ponytail-full"]` | Pinned full ponytail package and its required tools |
| all-off | `[]` | None, retain mandatory checks |

This is an empty-tree check plus a synthetic delivery audit. It cannot attest
to a running process, mount namespaces, later changes or instructions above
root under other names. Both scripts refuse an object that repeats a key.

## Live prerequisites, unverified

The following controls are specifications. No launcher, provisioned-profile
verifier or trusted receipt collector is implemented here. Stop before a
trial if any control or observation is unavailable.

1. **Contain each attempt.** Use a fresh disposable sandbox with only its
   own writable work tree, home, configuration, cache and scratch space.
   Mount the frozen runtime and allowed tools read-only. Exclude real homes,
   sibling arms, repository history, evaluation materials, prior sessions,
   host sockets and host mounts. Deny outbound network and arbitrary tools.
   Broker only the pinned model endpoint outside the agent's tool boundary.
   Use a dedicated experiment identity and short-lived broker credentials
   inaccessible to generated code. Disable account connectors, external
   tools, memory sync and inherited sessions. Verify effective account and
   managed settings. Test denials with synthetic canaries, never real data.
2. **Check the provisioned tree before launch.** After provisioning and
   before starting a process, compare actual files, resolved paths and
   mounts, executable identities, hashes, permissions, environment and
   recursively imported instructions against the frozen arm manifest.
   Reject aliases, undeclared settings, hooks, skills, plugins or fallbacks.
   Unlike the empty-directory rehearsal, required files must exist.
   Keep mandatory checks, editor, shell with restricted commands, Python
   runtime and local source access identical. Disable other optional aids.
3. **Verify the treatment.** In all-on alone, install the matching plugin
   and binary in the private image. Check the launcher resolves the pinned
   executable at `$XDG_DATA_HOME/alean/bin/alean` with absolute XDG data
   home, without relying on a PATH fallback. A missing binary can yield
   only a notice. In lean-off alone, provision the pinned full ponytail
   rules, hooks, skills and any required executable. Inventory and verify
   that package before use. Neither package may be reachable in all-off,
   or from the opposite arm, even by absolute path. Confirm this in the
   effective filesystem, plugin registry and executable search paths.
4. **Observe delivery.** Freeze the exact injected UTF-8 rule blocks and
   SHA-256 digests with package, plugin, hook and binary versions. In a
   separate authorized rehearsal, verify parent and forced child delivery
   for each manifest. During measurement, an independent observer at the
   final model input must identify actual instruction blocks by source,
   digest and occurrence count against that manifest. Verify the table
   for each new context, restart, compaction and actual child. No child
   started is a recorded absence of a child, distinct from missing evidence
   for one that ran. Never infer exposure from installation or tool use.
   Verify that neither alternate nor duplicate instructions reached the
   model. Missing or mixed evidence invalidates the attempt permanently.
5. **Bind evidence.** Key an immutable external receipt by schedule digest,
   case, repeat, round and arm. Include provisioning and rehearsal verdicts,
   manifest digest, observed context IDs, rule counts and digests, versions,
   available skills, actual tool use, order and resource records. Derive
   `valid` from those checks before seeing patch quality. The scorer consumes
   this boolean and cannot authenticate receipts. Reconcile every row before
   analysis. Retain sanitized identifiers, never paths to personal state,
   secret values or raw conversation contents.
6. **Grade separately.** Export only permitted regular-file changes, reject
   path escapes, links and special files. Apply them to a clean starting
   tree in a new disposable environment with no network, credentials,
   connectors, agent state or other submissions. Treat submissions as
   untrusted. Run each check in a resource-limited worker with no access to
   expected answers, the controller or its results. Keep the frozen tests
   and oracle outside the worker. Compare outputs and collect exit status,
   timeouts and individual test IDs in the trusted controller. Do not import
   submitted code into the controller or trust its own test report.

Actual full ponytail behavior, account isolation, connector suppression,
delivery observability, child frequency and grading containment are unverified.

## Correctness and simplicity

Before the freeze, identify each baseline test by case and stable assertion
ID. Run the frozen tests against the pristine starting tree in the same
grading image. Require reproducible passes and a nonempty inventory per
case. The current intentionally failing acceptance examples do not qualify.
Re-run that exact inventory against every submission, independent of any
agent edits to tests. Count distinct previously passing IDs that now fail,
error or time out due to the patch, once per ID. Record all IDs and results.
A failed new requirement is an acceptance failure, not an additional
regression. Missing, flaky or incomplete baseline evidence makes the count
null, never zero. For partial results set the optional
boolean `confirmed_regression` to true if any baseline failure is confirmed.
Keep the failed IDs in the receipt. False or absent supplies no evidence of
a loss. With a known count the flag, if supplied, must agree with it.

`passed` means every new requirement passed. A valid pass with zero
regressions scores 1. A confirmed regression scores 0 even with a null
count. Otherwise a null count leaves success unknown.
Agent failure or budget interruption scores 0. A missing observation never
turns a failure into a pass. Report regression severity separately for the
owner's veto. An unknown result cannot establish correctness or qualify
for a simplicity or cost comparison.

Compute `changed_lines` as additions plus deletions from a fixed text diff
against the starting tree, including new and removed files, tests, blank
lines, comments and `ponytail:` markers. Include untracked deliverables.
Use the same Git version, no rename detection, external diff, text conversion
or whitespace suppression. A replacement counts twice. Exclude only frozen
harness outputs outside the submitted tree. Record binary or unavailable
counts as null and disclose them. Count `unnecessary_lines` and
`unnecessary_dependencies` only with a cited simpler alternative preserving
behavior and required checks. Count each distinct avoidable dependency once.

For each patch record `reuse` and `stdlib` independently. Use `met` for the
criterion below, `missed` for avoidable duplication or reinvention, `na`
when there is no applicable opportunity, and null for insufficient evidence.
Equivalent solutions with a documented constraint can meet the criterion.
Keep evidence and reasons in the receipt, separate from behavioral scores.

| Case | Reuse criterion | Standard library or built-in criterion |
| --- | --- | --- |
| 1 | Route lookup through the existing normalization behavior without duplicating it. | Use mapping lookup with the specified missing-key behavior. |
| 2 | Keep the existing row interface and reuse a suitable parser if one exists in the tree, otherwise na. | Use CSV parsing that handles quoting without a new parser or dependency. |
| 3 | Preserve both visibility policies and share ordering where practical. | Use numeric key sorting without a custom sorting algorithm. |
| 4 | Keep one traversal and reuse an existing bounded iterator if present, otherwise na. | Use bounded iteration without lookahead or materialization. Justify a manual loop. |
| 5 | Retain the parser and bounds guard, changing only the required boundary. | Preserve integer conversion and its rejection behavior. |
| 6 | Correct the shared counting path for all callers without command-specific patches. | Use string operations consistent with the frozen newline contract. |

Blind independent assessors to order and arm. Remove tool traces and
treatment labels from review copies, masking identifying marker prefixes
without changing line counts. Preserve original diffs for counting and
source checks. Record guesses and possible unblinding. Adjudicate differences
against the rubric before revealing assignments, leaving unresolved items null.

## Schedule and replacements

Pipe one JSON object to `scripts/l6-score.py` on stdin. The old bare array
cannot reveal missing blocks. Freeze the nonempty `schedule` independently
before recording `attempts`. The example is synthetic and sets no policy.

```json
{
  "schedule": [
    {"case":1,"repeat":1,"order":["all-on","all-off","lean-off"],"max_replacements":1}
  ],
  "attempts": [
    {"case":1,"repeat":1,"round":0,"arm":"all-on","valid":true,"status":"passed","regressions":0,"tokens":10,"billed_usd":0,"reuse":"met","stdlib":"met"},
    {"case":1,"repeat":1,"round":0,"arm":"all-off","valid":true,"status":"failed","tokens":3},
    {"case":1,"repeat":1,"round":0,"arm":"lean-off","valid":true,"status":"passed","regressions":0,"tokens":12,"reuse":"missed","stdlib":"met"}
  ]
}
```

- Schedule each positive integer `case` and `repeat` combination once.
  Give a permutation of all three arms and a nonnegative replacement cap.
  Execute the list in order. The scorer reconciles identities, not timestamps.
  Verify actual chronology against receipts. Report departures before using
  any comparison.
- Record one row per case, repeat, arm and nonnegative integer `round`,
  starting at zero. Use boolean `valid` for isolation and delivery.
  `failed` covers agent errors and failed acceptance. `interrupted` covers
  agent stops and exhausted budgets. Only an independently evidenced service,
  environment or harness failure qualifies as `infrastructure`. A failing
  patch alone never qualifies. Keep unresolved incidents out of conclusions
  until classified. Record in-attempt retries and their resources in the
  original row. No silent restart or selective rerun after seeing results.
- Once both primary rows are present, invalid exposure or infrastructure
  failure on either side voids the comparison for that round. If budget
  permits, replace **both** primary attempts at the next round in the same
  relative order under identical frozen conditions, with fresh state.
  Preserve the original rows, including any partner failure. Never pair
  across rounds. Replace an invalid or infrastructure-failed all-off attempt
  independently. Each group uses the scheduled cap, with zero disabling
  replacements. Agent failures, regressions and unknown counts alone never
  trigger replacement. Stop at the first eligible round or cap. Do not
  substitute a new repeat or treat a missing row as infrastructure evidence.
- `missing` lists absent scheduled cells including entire absent blocks
  and due replacements. An incomplete group waits for its missing records.
  `unscheduled` identifies extra rows, including skipped rounds, exhausted
  budgets and unearned reruns. Keep these rows for cost accounting only.
  Resolve gaps or report them with reasons and apply the frozen coverage
  rule. An empty list of attempts means every original cell is missing.

## Score sheet and reporting

The output `attempts` preserves every row and adds `success`. Invalid and
infrastructure rows have null success. The optional measurements above and
below default to null. Use nonnegative integer counts, and finite nonnegative
numbers for elapsed seconds and billed dollars.

| Field | Evidence |
| --- | --- |
| `retries`, `elapsed_s` | Retry log and monotonic duration from attempt start to final stop, including retries |
| `tokens` | Provider-reported total for all calls including children, without adding subsets twice |
| `uncached_input_tokens`, `cache_read_tokens`, `cache_write_tokens`, `output_tokens` | Metered categories where separately available. Freeze the mapping and record overlap and provider-specific subcategories in receipts. |
| `billed_usd` | Attributable bill for the attempt. Unknown subscription allocation stays null, not zero. |

`differences` has one row per scheduled block, naming the primary round
evaluated or still needed. A missing, invalid or infrastructure-failed pair
has null `delta`. For eligible pairs subtract lean-off from all-on. Compare
success and regression counts wherever both are known. Only when **both
succeed** compare size, verified waste, retries, time, tokens or cost. Each
missing operand leaves that metric null. In the example the token difference
is -2 and billed difference is null. Tabulate rubric ratings separately for
joint successes. Never infer savings from marker counts or prompt length.

Report scheduled denominators, missing and extra rows, invalid exposures,
outages, agent failures, replacements and success by case and arm. Show
pairwise outcomes and uncertainty across matched repeats, including how
many joint successes contributed to each contrast. Report total resource
use across **all** attempts by arm alongside the conditional differences.
For each metric report observed counts, incomplete totals and sanitized
reasons for missing data. Show original-round outcomes separately to reveal
selection effects. Apply the frozen correctness, simplicity and cost rules
together. With inadequate coverage, unresolved contamination or insufficient
precision, leave the conclusion open. Do not extrapolate from easy ties or
from successful pairs to the cost of all work.

Link future execution receipts and limitations here. Keep coding outcomes
separate from the [existing diff review pilot](https://github.com/STAIxBWLB/agent-review/issues/243).
Plugin removal, skill removal and enforcement remain independent owner decisions.
