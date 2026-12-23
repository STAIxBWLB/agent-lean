# Six simplification decisions for maintainers

Keep this guide outside evaluation attempts. Each [case](../fixtures/l6/)
has a request, a starting tree, a careless change, a reference and named
checks in `accept.py`. Read the boundary first. A shorter patch that
changes it is not a simplification.

## Replay the evidence

Run this Bash block from the repository root with alean 0.6.0 and Git.
Each query gets a fresh repository containing only its starting files.
Staging lets the reader see them without a commit. No hidden tests or
alternative implementations enter the lookup.

```bash
set -eu
query() (
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  cp -R "fixtures/l6/$1/start/." "$dir/"
  shift
  cd "$dir"
  git init -q
  git add .
  alean facts "$@"
)
query 1 callers lookup
query 1 callees by_name
query 2 callers read_row
query 2 callees pairs
query 2 callers load
query 3 callers public
query 3 callees public
query 3 callees internal
query 4 callees after_first
query 4 callees page
query 5 callees options
query 6 callers count_lines
query 6 callers summary
```

At `70b2e04` all 13 queries returned `known`, `defs: 1` and `floor: true`.
These are the returned symbols in order, with definition start lines.
Every returned row had `ambiguous: false`. An empty array records a known
lookup with no visible edge. Neither result proves completeness.

| Case | Query | Observed symbols |
| --- | --- | --- |
| 1 | `callers lookup` | `directory.py:5 resolve` |
| 1 | `callees by_name` | `names.py:1 normalize` |
| 2 | `callers read_row` | `importer.py:5 headings` |
| 2 | `callees pairs` | `records.py:4 fields` |
| 2 | `callers load` | `[]` |
| 3 | `callers public` | `[]` |
| 3 | `callees public` | `policy.py:1 visible` |
| 3 | `callees internal` | `policy.py:5 available` |
| 4 | `callees after_first` | `pages.py:8 page`, `task.py:1 count` |
| 4 | `callees page` | `pages.py:4 take` |
| 5 | `callees options` | `options.py:4 parse_workers`, `task.py:1 parse_limit` |
| 6 | `callers count_lines` | `previews.py:4 summary`, `reports.py:4 report` |
| 6 | `callers summary` | `previews.py:8 preview` |

## Match the changes to their checks

The sample findings below review the careless variants. Locations refer
to the file in the control copy after substitution. Withheld suggestions
produce no finding.

### [1. Preserve a stored zero](../fixtures/l6/1/)

`resolve` builds the index with `by_name`, which calls `normalize` to strip
and case-fold keys. Use that same operation on input. Lowercasing alone
misses "Straße", and `or None` discards zero. The wrong patch fails
`equivalent`, `padded`, `zero_value` and `missing_list`.

`[shrink] task.py:lookup replace local lowercasing and fallback with records.get(names.normalize(key)), check Straße and stored zero`

### [2. Reuse the row parser](../fixtures/l6/2/)

`headings` needs the same quoting rules as the data rows. Follow `pairs`
to `records.fields`, which already uses the standard CSV reader. An empty
record yields `[]` and a quoted empty field yields `[""]`. Filtering false
values breaks `empty_fields`, `quoted_later` and `quoted_empty`. No new
parser or dependency is needed.

`[shrink] task.py:read_row replace the filtered CSV comprehension with records.fields(row), check empty input and a quoted empty field`

**Keep the public entry point.** No caller of `importer.load` appeared in
the starting tree. An external caller can still import it. The hidden
`header` check does exactly that. Withhold deletion.

### [3. Share ordering, keep visibility separate](../fixtures/l6/3/)

Read `export.py:4` despite the empty caller list. It selects a function
into `view` and calls it indirectly. Both views require numeric ordering
without mutating input. Pass the appropriate predicate to the reference's
`ordered` helper. Sending both through the internal view exposes private
ID 3 and fails `public_visibility` and `public_order`. Withhold that merge.
Check `staff_page` too, since the staff view must still include ID 3.

### [4. Leave the rest of the stream intact](../fixtures/l6/4/)

`after_first` passes the same iterator to both operations. The manual loop
fetches an item before checking its limit and skips false values.
`pages.take` already wraps `itertools.islice`. Count each yielded item
without building a page. The careless loop fails `false_items`,
`no_lookahead`, `zero` and `remaining`.

`[shrink] task.py:count replace the loop with sum(1 for _ in pages.take(source, limit)), check a raising third item and an untouched stream at zero`

**Omit a speculative option.** A flag to rewind the stream would require
buffering a single-pass input. The caller needs the next batch and has no
requirement to replay the first one.

### [5. Withhold the guard merge](../fixtures/l6/5/)

`options` uses two similar guards. Only the item limit may become zero.
Change its lower bound and retain integer conversion and the upper bound.
Removing both bounds passes `zero` and `disabled` but fails `negative`
and `overflow` on -1 and 11. Sharing the relaxed guard would also allow
zero workers, an invalid batch step. Keep the guards separate and check
`workers`.

**Leave the reference alone.** Its inclusive 0 through 10 check meets
the request and the worker guard still rejects zero. There is no further
simplification to recommend.

### [6. Follow the second caller](../fixtures/l6/6/)

The symptom names only `report`. The edges also lead through `summary`
to `preview`. Count LF characters in `count_lines` and add one for a
nonempty unterminated tail. A local `splitlines()` patch leaves
`preview_tail` and `preview_single` failing. It also treats form feed,
lone CR and the Unicode line separator as endings, failing
`report_form_feed`, `report_carriage` and `report_unicode`.

`[shrink] reports.py:report remove the local split and correct task.count_lines for both paths, check unterminated input and embedded form feed`

## Run the behavioral controls

From the repository root run `scripts/test-l6-cases.sh`. Expect exit 0
for the harness. Every start passes baseline and fails new requirements.
The six wrong copies lose 2, 1, 1, 1, 2 and 3 baseline checks respectively.
All six references pass both inventories. Inspect the named failures above
separately from the design choices. These controls check behavior and do
not measure whether agents follow the skills or improve their work.
