"""Run isolated macOS GPUI samples. Never connects to a model or uses live sessions."""
import argparse
import csv
import ctypes as c
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import sqlite3
import subprocess
import tempfile
import time

STORE = Path(__file__).resolve().parents[4] / 'oven-store/src'
MAIN = 'chat-main'
# (answers, KiB per answer, potential selections per answer, side sessions)
GROUPS = {
    'short': (4, 4, 2, 2),
    'medium': (32, 8, 1, 4),
    'single': (1, 1024, 256, 8),
    'spread': (64, 16, 4, 8),
    'long': (256, 16, 1, 8),
    'many': (1024, 8, 1, 16),
}
CASES = [f'{name}-{mode}' for name in GROUPS for mode in (
    ('none', 'one', 'blue', 'mix') if name in ('spread', 'single') else ('none', 'mix')
)] + ['single-32', 'single-128', 'single-192']
PARAGRAPH = (
    '本段讨论一次独立的会话恢复。**引用位置**保存在本地，打开后可以通过侧栏查看上下文。'
    '当正文很长时，先阅读当前内容，再回到前面的问题。测试包括中文、English、数字 123 和内联代码 '
    '`let count = rows.len();`。\n\n'
)
BODY = PARAGRAPH * 5 + '~~~rust\nfn sample(n: usize) -> usize { n + 1 }\n~~~\n\n| 参数 | 数值 |\n| --- | --- |\n| size | 128 |\n\n'


def compact(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(',', ':'))


def fixture(folder, case):
    group, mode = case.split('-')
    count, kib, per, sides = GROUPS[group]
    project = folder / 'project'
    project.mkdir()
    settings = folder / 'home/.oven'
    sessions = settings / 'sessions'
    sessions.mkdir(parents=True)
    (settings / 'desktop-layout.toml').write_text('language = "zh-CN"\n')
    meta = dict(type='session_meta', root=str(project), created_at=1, format_version=2)
    records = [meta]
    rows = []

    def add(dest, role, text):
        index = len(dest) - 1
        dest.append(dict(type='message', role=role, timestamp=index+2,
                         content=[dict(type='text', text=text)]))
        return dict(index=index, timestamp=index+2, block=0,
                    digest=list(hashlib.sha256(text.encode()).digest()))

    def save(name, messages):
        path = sessions / (name + '.jsonl')
        path.write_bytes(''.join(compact(m) + '\n' for m in messages).encode())
        return path.stat().st_size

    def link(anchor, target, start, message):
        span = dict(start=start, end=start + len(('> ' + anchor['text']).encode()))
        data = dict(anchor=anchor, target=target, span=span, message=message)
        slot = compact([message, start]) if target == MAIN else ''
        rows.append((MAIN, target, slot, compact(data)))

    add(records, 'user', '请分段解释会话恢复。')
    for i in range(count):
        snippets = [f'选段{i:04}-{j:04}' for j in range(per)]
        prefix = ' '.join(snippets)
        available = kib*1024 - len(prefix.encode()) - 2
        body = prefix + '\n\n' + BODY * (available // len(BODY.encode()))
        body += '补' * ((kib*1024 - len(body.encode())) // 3)
        body += 'a' * (kib*1024 - len(body.encode()))
        source = add(records, 'assistant', body)
        q = ''.join(f'> {s}\n\n' for s in snippets) + '请继续。'
        user = add(records, 'user', q)
        for j, snippet in enumerate(snippets):
            anchor = dict(session=MAIN, message=source,
                          start=j*len((snippet+' ').encode()), text=snippet)
            if (mode in ('mix', 'blue') or (mode == 'one' and i == j == 0)
                    or (mode.isdigit() and j < int(mode))):
                link(anchor, MAIN, j*len(('> '+snippet+'\n\n').encode()), user)
            seq = i * per + j
            if seq % (count * per // sides) == 0:
                child = f'side-{seq // (count * per // sides):04}'
                other = [meta]
                target = add(other, 'user', f'> {snippet}\n\n解释这一段。')
                add(other, 'assistant', PARAGRAPH)
                save(child, other)
                if mode == 'mix':
                    link(anchor, child, 0, target)
    add(records, 'assistant', '以上是完整说明。')
    size = save(MAIN, records)
    path = settings / 'state.db'
    db = sqlite3.connect(path)
    schema = (STORE / 'chat.rs').read_text().split('const SCHEMA: &str = "')[1].split('";')[0]
    db.executescript('PRAGMA journal_mode=WAL; PRAGMA user_version=1;\n'
                     + (STORE / 'state.sql').read_text() + schema)
    db.execute("INSERT INTO imported VALUES ('chat-links-v1','')")
    db.executemany('INSERT INTO chat_links VALUES (?,?,?,?)', rows)
    db.commit()
    db.close()
    return dict(answers=count, answer_bytes=kib*1024, messages=len(records)-1,
                jsonl_bytes=size, db_bytes=path.stat().st_size,
                quotes=sum(r[1] == MAIN for r in rows), sides=sum(r[1] != MAIN for r in rows))


# Darwin rusage_info_v4. ri_uuid occupies two 64-bit words.
FIELDS = dict(user_ticks=2, system_ticks=3, pageins=6, rss=8, footprint=9, read_bytes=18,
              write_bytes=19, max_footprint=30, instructions=31, cycles=32)


def sample(binary, case, out, folder):
    info = fixture(folder, case)
    env = {k:v for k,v in os.environ.items() if not k.startswith('OVEN_')}
    env.update(HOME=str(folder/'home'), USERPROFILE=str(folder/'home'), OVEN_CHAT_BENCH='1')
    if info['sides']:
        env['OVEN_CHAT_SWITCH'] = '1'
    usage = c.CDLL('/usr/lib/libproc.dylib', use_errno=True).proc_pid_rusage
    buf = (c.c_uint64*40)()
    scale = (c.c_uint32*2)()
    if c.CDLL(None).mach_timebase_info(c.byref(scale)) != 0:
        raise RuntimeError("missing clock scale")
    info.update(ns_per_tick=scale[0]/scale[1])
    stats = []
    start = time.monotonic_ns()
    with (out/'events.log').open('wb') as log:
        p = subprocess.Popen([binary, '--render-bench', folder/'project'], env=env,
                             cwd=folder/'project', stdout=log, stderr=log)
        try:
            while True:
                pid, status, ru = os.wait4(p.pid, os.WNOHANG)
                if pid:
                    p.returncode = os.waitstatus_to_exitcode(status)
                    break
                if usage(p.pid, 4, c.byref(buf)) == 0:
                    stats.append([time.time_ns()//1000, *(buf[i] for i in FIELDS.values())])
                if time.monotonic_ns() - start > 40_000_000_000:
                    raise TimeoutError(case)
                time.sleep(.005)
        finally:
            if p.returncode is None:
                p.kill()
                p.wait()
    info.update(elapsed_ns=time.monotonic_ns()-start, peak_rss=ru.ru_maxrss,
                user_s=ru.ru_utime, system_s=ru.ru_stime, faults=ru.ru_majflt,
                minor_faults=ru.ru_minflt, voluntary=ru.ru_nvcsw, involuntary=ru.ru_nivcsw)
    (out/'run.json').write_text(json.dumps(info, indent=2))
    with gzip.open(out/'memory.csv.gz', 'wt') as handle:
        writer = csv.writer(handle)
        writer.writerow(['wall_us', *FIELDS])
        writer.writerows(stats)
    if p.returncode or not stats or 'bench end ' not in (out/'events.log').read_text():
        raise RuntimeError(f'{case}: exit {p.returncode}, samples {len(stats)}, see {out}')
    print(f'{out.name} {len(stats)} samples, RSS peak {ru.ru_maxrss/2**20:.1f} MiB', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('out', type=Path)
    parser.add_argument('--rounds', type=int, default=5)
    parser.add_argument('--cases', choices=CASES, nargs='+', default=CASES)
    parser.add_argument('--resume', action='store_true', help='keep complete samples from this run')
    args = parser.parse_args()
    from chat_results import analyze
    args.out.mkdir(parents=True, exist_ok=args.resume)
    rng = random.Random(278)
    order = []
    for r in range(1, args.rounds+1):
        for case in rng.sample(args.cases, len(args.cases)):
            dest = args.out/f'{r}-{case}'
            order.append(dest.name)
            (args.out/'order.txt').write_text('\n'.join(order)+'\n')
            for attempt in range(3):
                if dest.exists():
                    try:
                        analyze(dest)
                        break
                    except (FileNotFoundError, StopIteration):
                        # A window can stop receiving frame callbacks during a run.
                        dest.rename(args.out/f'incomplete-{dest.name}-{time.time_ns()}')
                dest.mkdir()
                try:
                    with tempfile.TemporaryDirectory(prefix='oven-profile-') as tmp:
                        sample(args.binary.resolve(), case, dest, Path(tmp).resolve())
                    analyze(dest)
                    break
                except (StopIteration, RuntimeError):
                    if attempt == 2:
                        raise
