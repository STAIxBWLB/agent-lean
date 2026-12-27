#!/usr/bin/env python3
"""Count observed alean use in the last N rolling days (default 14).

One call per recognizable simple command in a shell tool request, even in
pipelines or conditional lists. This counts requests, not proof of execution.
Deduplicate copied tool IDs across sessions. Pair visible lean JSON by tool
ID and subcommand in order. For cut replies use only complete header fields.
A missing status stays unobserved, a cut reason becomes other. Count direct
2>/dev/null redirects per command. For explicit delta --quality, a known
comparison also needs a known quality result. Shell parsing is approximate: no expansion,
dynamic scripts or tracking cd. Attribute to the nearest Git root of the
resolved session directory; missing checkouts share the 'other' bucket.

Read Claude and Orca Claude message.content Bash tool_use/tool_result pairs
(id/tool_use_id), and Codex payload shell calls and outputs (call_id).
Use ISO timestamp and cwd, and hub type/at/query/state/reason/ms fields. Include lean_evidence
from the current and observed repositories, or pass --events for other
events.jsonl files. Each event counts once and ms is summed per row.
"""
import argparse
from collections import Counter
from datetime import datetime
from functools import lru_cache
import json
import os
from pathlib import Path
import re
import shlex
import time

VERBS = ('callers', 'callees', 'at', 'pr-context')
COMMANDS = ('clones', 'delta', 'debt', 'rw', 'engine', 'block', 'manifest', 'hook', 'version')
REASONS = ('symbol-not-found', 'file-not-read', 'file-unreadable', 'truncated', 'git-not-found',
           'not-a-git-work-tree', 'unknown-revision', 'git-failed',
           'expected a readable directory', 'cannot read directory', 'cannot read source',
           'cannot list directory', 'cannot read file type', 'cannot inspect source',
           'token-limit', 'vocabulary-limit', 'python-indent-limit',
           'nesting-limit', 'not-computed', 'engine-missing', 'acks-unreadable', 'engine-failed',
           'engine-timeout', 'engine-output-too-large', 'engine-output-unexpected', 'engine-partial',
           'launcher', 'version', 'timeout', 'output_limit', 'exit', 'format',
           'producer', 'stale', 'busy')


def obj(value):
    return value if isinstance(value, dict) else {}


def decode(line):
    try:
        return obj(json.loads(line))
    except (ValueError, RecursionError):
        return {}


@lru_cache(maxsize=4096)
def checkout(cwd):
    if cwd.startswith('/') and '\0' not in cwd:
        try:
            directory = Path(cwd).resolve()
        except (OSError, RuntimeError):
            return None
        for parent in (directory, *directory.parents):
            if (parent / '.git').exists():
                if parent.parent.name == '.worktrees':
                    parent = parent.parent.parent
                if parent.name and parent.name.isprintable():
                    return parent
                break
    return None


def commands(command):
    if not isinstance(command, str) or 'alean' not in command:
        return
    # Recognize operators before removing quotes. Never rescan quoted text
    # or a here-document body as commands, even when they contain newlines.
    words = []
    heredocs = []
    for line in command.splitlines():
        if heredocs:
            delimiter, strip_tabs = heredocs[0]
            if (line.lstrip('\t') if strip_tabs else line) == delimiter:
                heredocs.pop(0)
            continue
        for match in TOKEN.finditer(line):
            token = match[0]
            if token.startswith('#'):
                break
            if token in ('"', "'"):
                return  # Unfinished quote: don't count subsequent lines as commands.
            if token.startswith('<<') and not token.startswith('<<<'):
                if match[1] is None:
                    return
                heredocs.append((match[1], token.startswith('<<-')))
            elif token[0] in ';&|()':
                yield from simple(words)
                words = []
            else:
                words.append(token)
        if words and words[-1] == '\\':
            words.pop()
        else:
            yield from simple(words)
            words = []


TOKEN = re.compile(
    r"""#[^\n]*|<<<|<<-?[ \t]*['"]?([\w.-]+)['"]?|[;&|()]+|"""
    r"""<|(?:[^\s<;&|()'"\\]|\\[^\n]|'(?:[^']*)'|"(?:\\.|[^"\\])*")+|[^\s]"""
)


def simple(words):
    while words and (words[0] in ('time', 'command', 'env', 'if', 'elif', 'then', 'else',
                                 'while', 'until', 'do', '!', '{')
                     or re.match(r'\w+=', words[0])):
        words.pop(0)
    if len(words) < 2 or words[0].strip("'\"").split('/')[-1] != 'alean':
        return
    name = words[1].strip("'\"")
    if name == 'facts':
        # Global options take one value, which may itself look like a verb.
        i = 2
        while i < len(words):
            option, equals, _ = words[i].strip("'\"").partition('=')
            if option not in ('--root', '--rev'):
                break
            i += 1 if equals else 2
        verb = words[i].strip("'\"") if i < len(words) else ''
        if verb not in VERBS:
            return
        name = 'facts ' + verb
    elif name not in COMMANDS:
        if '--clones' not in words:
            return
        name = 'clones'
    quiet = bool(re.search(r'(?:^| )2>>? */dev/null(?: |$)', ' '.join(words)))
    quality = name == 'delta' and any(w.strip("'\"") == '--quality' for w in words[2:])
    yield name, quiet, quality


def tools(record):
    blocks = obj(record.get('message')).get('content')
    for block in blocks if isinstance(blocks, list) else []:
        b = obj(block)
        if b.get('type') == 'tool_use' and b.get('name') == 'Bash':
            yield b.get('id'), obj(b.get('input')).get('command'), None
        if b.get('type') == 'tool_result':
            yield b.get('tool_use_id'), None, b.get('content')
    p = obj(record.get('payload'))
    kind, key = p.get('type'), p.get('call_id')
    if kind in ('function_call_output', 'custom_tool_call_output'):
        yield key, None, p.get('output')
    elif kind == 'function_call' and p.get('name') in ('exec_command', 'shell', 'shell_command'):
        args = p.get('arguments')
        args = decode(args) if isinstance(args, str) else obj(args)
        yield key, args.get('cmd', args.get('command')), None
    elif kind == 'local_shell_call':
        yield key, obj(p.get('action')).get('command'), None
    elif kind == 'custom_tool_call' and p.get('name') == 'exec':
        # Literal cmd fields in Codex exec wrappers only.
        source = p.get('input')
        if isinstance(source, str):
            for match in re.finditer(r"""exec_command\(\s*\{\s*["']?cmd["']?\s*:\s*(["'])((?:\\.|(?!\1).)*)\1""", source):
                yield key, match[2].replace(r'\n', '\n').replace(r'\"', '"'), None


MEMBER = re.compile(r'\s*"([a-z0-9_]+)"\s*:\s*')
COMMA = re.compile(r'\s*,')
QUERY_START = re.compile(r'\{\s*"verb"\s*:\s*"([a-z-]+)"')


def answer_prefix(content, start, decoder):
    """Read complete members of a cut v1 reply. Never search free text for keys."""
    value = {}
    pos = start + 1
    # The widest v1 reply (clones) has 24 fields, with groups before status.
    for _ in range(24):
        field = MEMBER.match(content, pos)
        if not field:
            break
        key = field[1]
        if key in value:
            break
        # A new reply can follow a cut immediately after a colon.
        if content.startswith('{', field.end()):
            first = MEMBER.match(content, field.end() + 1)
            if first and first[1] in ('v', 'kind', 'capped'):
                break
        try:
            item, end = decoder.raw_decode(content, field.end())
        except (ValueError, RecursionError):
            # A cut inside query.arg still occupies this verb's slot.
            if key == 'query' and (verb := QUERY_START.match(content, field.end())):
                value[key] = {'verb': verb[1]}
            break
        # A cut string can borrow the first quote of the following reply.
        if isinstance(item, str) and item.rstrip().endswith('{') and MEMBER.match(content, end - 1):
            break
        value[key] = item
        pos = end
        comma = COMMA.match(content, pos)
        if not comma:
            break
        pos = comma.end()
    return value, pos


def answers(content):
    if isinstance(content, list):
        content = '\n'.join(str(obj(item).get('text', '')) for item in content)
    if not isinstance(content, str):
        return
    decoder = json.JSONDecoder()
    end = 0
    for match in re.finditer(r'\{', content):
        if match.start() < end:
            continue
        try:
            value, end = decoder.raw_decode(content, match.start())
        except (ValueError, RecursionError):
            value, end = answer_prefix(content, match.start(), decoder)
        kind = obj(value).get('kind')
        if kind == 'lean.facts':
            verb = obj(value.get('query')).get('verb')
            if verb in VERBS:
                yield 'facts ' + verb, value
        elif kind in ('lean.delta', 'lean.clones', 'lean.debt', 'lean.engine'):
            yield kind[5:], value


def outcome(value, state, quality_requested=False):
    if quality_requested and state == 'known':
        value = obj(value.get('quality'))
        state = value.get('status')
    if value.get('kind') == 'lean.engine' and state in ('verified', 'missing', 'unsupported'):
        return state, '-'
    if state not in ('known', 'unknown'):
        return 'unobserved', '-'
    if state == 'known':
        return state, '-'
    reason = value.get('reason')
    prefix = reason.partition(':')[0] if isinstance(reason, str) else ''
    return state, prefix if prefix in REASONS else 'other'


def recent(lines, since, calls, answered, repos):
    cwd = ''
    for line in lines:
        if not any(tag in line for tag in ('alean', 'lean.', 'session_meta', 'turn_context')):
            continue
        record = decode(line)
        directory = record.get('cwd') or obj(record.get('payload')).get('cwd')
        if isinstance(directory, str):
            cwd = directory
        if not in_period(record.get('timestamp'), since):
            continue
        added = set()
        for key, cmd, result in tools(record):
            if not isinstance(key, str) or not key:
                continue
            if result is not None:
                if key in calls and key not in answered:
                    answered.add(key)
                    for name, answer in answers(result):
                        for row in calls[key]:
                            if row[1] == name and row[4] is None:
                                row[4] = outcome(answer, answer.get('status'), row[3])
                                break
                continue
            if key in calls and key not in added:
                continue
            if isinstance(cmd, list) and cmd:
                cmd = cmd[-1] if '-c' in cmd or '-lc' in cmd else shlex.join(str(x) for x in cmd)
            for name, quiet, quality in commands(cmd):
                added.add(key)
                root = checkout(cwd)
                if root:
                    repos.add(root)
                calls.setdefault(key, []).append([root.name if root else 'other', name, quiet, quality, None])


def in_period(stamp, since):
    try:
        return since <= datetime.fromisoformat(stamp.replace('Z', '+00:00')).timestamp() <= time.time()
    except (AttributeError, ValueError, OverflowError, OSError):
        return False


def read(file, since):
    try:
        if file.stat().st_mtime >= since and file.is_file():
            with file.open(errors='replace') as stream:
                yield from stream
    except OSError:
        return


def sessions():
    home = Path.home()
    roots = {home / '.claude/projects', home / '.codex/sessions'}
    roots.update((home / 'Library/Application Support/orca/claude-profiles').glob('*/home/projects'))
    for env, child in [('CLAUDE_CONFIG_DIR', 'projects'), ('CODEX_HOME', 'sessions')]:
        if os.getenv(env):
            roots.add(Path(os.environ[env]) / child)
    for root in roots:
        yield from root.rglob('*.jsonl')


def event_logs(paths, since):
    # Canonical keys deduplicate explicit and discovered spellings of one log.
    logs = {}
    for file in paths:
        try:
            source = file.resolve()
        except (OSError, RuntimeError):
            continue
        logs[source] = read(source, since)
    return logs


def report(files, since, events):
    repos, calls, answered = set(), {}, set()
    for lines in files:
        recent(lines, since, calls, answered, repos)
    counts, discarded, elapsed = Counter(), Counter(), Counter()
    for rows in calls.values():
        for repo, name, quiet, _, answer in rows:
            key = (repo, name, *(answer or ('unobserved', '-')))
            counts[key] += 1
            discarded[key] += quiet
    logs = {root / '.agenthub/state/events.jsonl' for root in repos}
    events.update(event_logs(logs, since))
    for file, lines in events.items():
        for line in lines:
            if 'lean_evidence' not in line:
                continue
            event = decode(line)
            query, ms = event.get('query'), event.get('ms')
            if (event.get('type') != 'lean_evidence' or query not in ('symbols', 'quality', 'memory')
                    or event.get('state') not in ('known', 'unknown')
                    or not in_period(event.get('at'), since) or type(ms) is not int or ms < 0):
                continue
            root = checkout(str(file.parent))
            key = (root.name if root else 'other', query, *outcome(event, event['state']))
            counts[key] += 1
            elapsed[key] += ms
    return [dict(repo=k[0], command=k[1], status=k[2], reason=k[3],
                 calls=counts[k], discarded=discarded[k], ms=elapsed[k]) for k in sorted(counts)]


def self_check():
    from unittest.mock import patch

    # No filesystem or real event stream for the synthetic checkout.
    root = Path('/fixture/예제 Repo')
    with patch.object(Path, 'exists', lambda p: p == root / '.git'):
        if checkout(str(root / 'src')) != root:
            raise SystemExit('repository attribution self-check failed')
        source = root / 'events.jsonl'
        logs = event_logs([root / 'src/../events.jsonl', source], 0)
        if list(logs) != [source] or checkout(str(source.parent)) != root:
            raise SystemExit('event log path self-check failed')
        with patch.object(Path, 'resolve', return_value=root):
            if checkout('/fixture/alias') != root:
                raise SystemExit('checkout alias self-check failed')
    checkout.cache_clear()
    failure = dict(kind='lean.facts', reason='file-unreadable: /private/Secret: details')
    if outcome(failure, 'unknown') != ('unknown', 'file-unreadable'):
        raise SystemExit('facts reason self-check failed')
    for reason in ('cannot list directory', 'cannot read file type', 'cannot inspect source',
                   'token-limit', 'vocabulary-limit', 'python-indent-limit',
                   'nesting-limit'):
        if outcome(dict(kind='lean.clones', reason=reason), 'unknown') != ('unknown', reason):
            raise SystemExit('clone reason self-check failed')
    for status in ('verified', 'missing', 'unsupported'):
        if outcome(dict(kind='lean.engine'), status) != (status, '-'):
            raise SystemExit('engine status self-check failed')
    options = ('alean facts --rev HEAD pr-context main; alean facts --root DIR callers Secret; '
               'alean facts --rev callers --root="private dir" at file:1; '
               'alean facts --rev=HEAD "callees" Secret; alean facts --root callers')
    if list(commands(options)) != [('facts ' + v, False, False) for v in ('pr-context', 'callers', 'at', 'callees')]:
        raise SystemExit('facts options self-check failed')
    conditions = """while alean debt --json; do echo 'while alean clones'; done
until alean engine status --json; do break; done
if alean rw; then :; elif alean facts callers Secret 2>/dev/null; then :; fi
"""
    if list(commands(conditions)) != [('debt', False, False), ('engine', False, False),
                                      ('rw', False, False), ('facts callers', True, False)]:
        raise SystemExit('conditional command self-check failed')
    shell = """rg 'x; alean debt' | echo "alean clones"; (alean rw) && alean delta
cat<<'END'
alean facts at secret
END
alean debt || /bin/alean clones | alean engine # alean rw
"""
    if list(commands(shell)) != [(x, False, False) for x in ('rw', 'delta', 'debt', 'clones', 'engine')]:
        raise SystemExit('command parsing self-check failed')
    for marker, expected in [('<<', []), ('<<-', [('debt', False, False)])]:
        if list(commands(f'cat {marker}END\n\tEND\nalean debt\nEND')) != expected:
            raise SystemExit('heredoc delimiter self-check failed')
    stamp = '2020-01-01T00:00:00Z'
    cmd = "echo 'alean debt'; alean facts --root DIR --rev=HEAD callers Secret 2>/dev/null && alean delta A..B --json"
    cmd += "; alean delta A..B --quality --json"
    call = dict(type='tool_use', id='a', name='Bash', input=dict(command=cmd))
    answer = dict(kind='lean.facts', query=dict(verb='callers', name='Secret'),
                  status='unknown', reason='symbol-not-found')
    # Pair cuts and complete replies using the same tool ID, including repeated verbs.
    query = dict(verb='callers', arg='Secret "status": "known"', status='known')
    prefix = json.dumps(dict(v=1, kind='lean.facts', query=query), indent=2)[:-1]
    known = prefix + ', "status": "known"'
    miss = prefix + ', "status": "unknown"'
    complete = json.dumps(answer)
    inside_arg = prefix[:prefix.index('Secret') + 3]
    outputs = [inside_arg, complete, prefix, complete, known, miss + ', "reason": "file-not-read",',
               miss + ', "reason": "symbol-not-found', miss, complete]
    request = '; '.join(['alean facts callers Secret'] * len(outputs))
    request += '; alean delta A..B --quality --json; alean debt --json; alean clones --json'
    outputs += ['{"v":1,"kind":"lean.delta","status":"known",',
                '{"v":1,"kind":"lean.debt","status":"known", "root":"Secret',
                '{"groups":[{"status":"known"}],']
    blocks = [dict(call, input=dict(command=request)),
              dict(type='tool_result', tool_use_id='a', content='\n'.join(outputs))]
    calls = {}
    recent([json.dumps(dict(timestamp=stamp, message=dict(content=blocks)))], 0, calls, set(), set())
    unseen = ('unobserved', '-')
    expected = [unseen, ('unknown', 'symbol-not-found'), unseen,
                ('unknown', 'symbol-not-found'), ('known', '-'),
                ('unknown', 'file-not-read'), ('unknown', 'other'), ('unknown', 'other'),
                ('unknown', 'symbol-not-found'), unseen, ('known', '-'), unseen]
    if [row[-1] or unseen for row in calls['a']] != expected:
        raise SystemExit('cut answer self-check failed')

    joined = miss + ', "reason": "git-failed: Secret' + complete
    if [outcome(v, v.get('status')) for _, v in answers(joined)] != [
            ('unknown', 'other'), ('unknown', 'symbol-not-found')]:
        raise SystemExit('adjacent answer self-check failed')

    delta = dict(kind='lean.delta', status='known',
                 quality=dict(status='unknown', reason='engine-partial: Secret'))
    result = dict(type='tool_result', tool_use_id='a',
                  content=cmd + json.dumps(answer) + json.dumps(delta) * 2)
    if (outcome(dict(delta, reason='git-failed: Secret'), 'unknown', True) != ('unknown', 'git-failed')
            or outcome(dict(delta, quality=dict(status='known')), 'known', True) != ('known', '-')):
        raise SystemExit('delta status self-check failed')
    lines = [json.dumps(dict(timestamp=stamp, message=dict(content=[block])))
             for block in (call, result, call, result)]
    lines.append(json.dumps(dict(timestamp=stamp, payload=dict(
        type='function_call', name='exec_command', call_id='b',
        arguments=json.dumps(dict(cmd='alean debt'))))))
    lines.append(json.dumps(dict(timestamp=stamp, payload=dict(
        type='function_call_output', call_id='b',
        output=json.dumps(dict(kind='lean.debt', status='unknown', reason='git-failed: /private'))))))
    lines.append(json.dumps(dict(timestamp='2000-01-01T00:00:00Z', message=dict(content=[
        dict(call, id='old')]))))
    lines.append(json.dumps(dict(timestamp=stamp, payload=dict(
        type='custom_tool_call', name='exec', call_id='c',
        input='tools.exec_command({cmd: "alean rw"})'))))
    events = [json.dumps(dict(type='lean_evidence', at=stamp, query='symbols',
                              state=state, reason=reason, ms=ms))
              for state, reason, ms in [('known', '', 5), ('known', '', 3),
                                        ('unknown', 'timeout', 12), ('unknown', 'Secret', 2)]]
    rows = report([lines], 1000000000, {Path('events.jsonl'): events})
    expected = [
        ('other', 'debt', 'unknown', 'git-failed', 1, 0, 0),
        ('other', 'delta', 'known', '-', 1, 0, 0),
        ('other', 'delta', 'unknown', 'engine-partial', 1, 0, 0),
        ('other', 'facts callers', 'unknown', 'symbol-not-found', 1, 1, 0),
        ('other', 'rw', 'unobserved', '-', 1, 0, 0),
        ('other', 'symbols', 'known', '-', 2, 0, 8),
        ('other', 'symbols', 'unknown', 'other', 1, 0, 2),
        ('other', 'symbols', 'unknown', 'timeout', 1, 0, 12),
    ]
    if [tuple(row.values()) for row in rows] != expected:
        raise SystemExit('usage report self-check failed')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--days', type=int, default=14)
    parser.add_argument('--events', type=Path, action='append', default=[])
    parser.add_argument('--self-check', action='store_true')
    args = parser.parse_args()
    if args.self_check:
        return self_check()
    if args.days <= 0:
        parser.error('days must be positive')
    since = time.time() - args.days * 86400
    current = checkout(os.getcwd())
    if current:
        args.events.append(current / '.agenthub/state/events.jsonl')
    events = event_logs(args.events, since)
    rows = report((read(file, since) for file in sessions()), since, events)
    print(json.dumps(dict(days=args.days, rows=rows)))


if __name__ == '__main__':
    main()
