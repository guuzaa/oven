"""Validate chat_profile.py samples and export run, frame and memory tables."""
import csv
import gzip
import json
from math import ceil
from pathlib import Path
from statistics import median
import sys

MIB = 1024**2
COLUMNS = 'blocks cache_bytes items top links origin blue yellow received layout_us paint_us'.split()


def events(path):
    rows = []
    for line in path.read_text().splitlines():
        if not line.startswith('bench '):
            continue
        _, name, t, wall, *data = line.split()
        row = dict(event=name, t_us=int(t), wall_us=int(wall))
        if name == 'paint':
            row.update(session=data[0], state=data[1])
            row.update(zip(COLUMNS, map(int, data[2:]), strict=True))
        elif data:
            row['target' if name == 'jump' else 'parents'] = int(data[0])
        rows.append(row)
    return sorted(rows, key=lambda row: row['t_us'])


def read_memory(path):
    with gzip.open(path, 'rt') as f:
        return [{k:int(v) for k,v in row.items()} for row in csv.DictReader(f)]


def p95(values):
    return sorted(values)[ceil(len(values)*.95)-1]


def write(path, rows):
    with (gzip.open(path, 'wt') if path.suffix == '.gz' else path.open('w')) as f:
        writer = csv.DictWriter(f, fieldnames=dict.fromkeys(k for row in rows for k in row),
                                lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


def analyze(path):
    info = json.loads((path/'run.json').read_text())
    log = events(path/'events.log')
    mem = read_memory(path/'memory.csv.gz')
    r, case = path.name.split('-', 1)
    ids = dict(round=int(r), case=case)
    summary = {**ids, **info}
    jumps = []

    def event(name):
        return next(i for i in log if i['event'] == name)

    op = event('open')
    first = event('jump')
    end = event('end')
    child = event('child') if info['sides'] else end
    summary["parents_before_child"] = child.get("parents")
    summary.update(startup_ms=event('paint')['t_us']/1000, parents=op['parents'])
    delays = [b['wall_us']-a['wall_us'] for a,b in zip(mem,mem[1:])]
    assert min(delays) > 0
    summary.update(samples=len(mem), sample_median_us=median(delays),
                   sample_p95_us=p95(delays), sample_max_us=max(delays),
                   peak_footprint=max(m['max_footprint'] for m in mem),
                   sampled_peak_rss=max(m['rss'] for m in mem))
    for row in log + mem:
        row.update(ids, from_open_us=row['wall_us']-op['wall_us'])

    def window(start, stop):
        return [m for m in mem if start <= m['wall_us'] < stop]

    def phase(label, start, stop):
        a, b = start['wall_us'], stop['wall_us']
        readings = window(a, b)
        steady = window(b-150_000,b)
        assert len(steady) >= 8
        for key in ('rss', 'footprint'):
            summary[f'{label}_{key}'] = median(m[key] for m in steady)
            summary[f'{label}_peak_{key}'] = max(m[key] for m in readings)
        before, after = [min(mem, key=lambda m:abs(m['wall_us']-t)) for t in (a,b)]
        cpu = sum(after[k]-before[k] for k in ('user_ticks','system_ticks'))
        summary[f'{label}_cpu_ms'] = round(cpu * info['ns_per_tick']/1e6, 3)
        summary[f'{label}_read_bytes'] = after['read_bytes'] - before['read_bytes']
        summary[f'{label}_write_bytes'] = after['write_bytes'] - before['write_bytes']
        summary[f'{label}_ms'] = (stop['t_us']-start['t_us'])/1000

    phase('base', event('start'), op)
    phase('load', op, first)
    phase('scroll', first, child)

    def section(label, start, stop, session):
        part = [e for e in log if start['t_us'] <= e['t_us'] < stop['t_us']]
        frames = [e for e in part if e.get('session') == session]
        times = {e['event']:e['t_us'] for e in part}
        done = next(e for e in frames if e['state'] != 'wait')
        prefix = label+'_'
        for key in ['blocks','cache_bytes','items','state','links','origin','blue','yellow','received']:
            summary[prefix+key] = done[key]
        summary[prefix+'first_ms'] = (frames[0]['t_us']-start['t_us'])/1000
        summary[prefix+'first_state'] = frames[0]['state']
        summary[prefix+'settled_ms'] = (done['t_us']-start['t_us'])/1000
        summary[prefix+'frame_us'] = frames[0]['layout_us'] + frames[0]['paint_us']
        summary[prefix+'reads'] = sum(e['event'] == 'submit' for e in part)
        for k,a,b in [('before_submit',start['event'],'submit'), ('queue','submit','worker'),
                      ('sql','worker','sql'),('projection','sql','project'),
                      ('work','submit','project'),('publish','project','dispatch'),
                      ('callback','submit','dispatch')]:
            if a in times and b in times:
                summary[prefix+k+'_ms'] = (times[b]-times[a])/1000
        for e in frames:
            assert e['blocks'] == (2 if session == 'child' else info['messages'])
            marks = (e['links'],e['blue'],e['yellow'],e['received'],e['origin'])
            if e['state'] == 'ready':
                q,s = info['quotes'],info['sides']
                expected = (1,0,0,1,1) if session == 'child' else (q+s,q,s,q,0)
            else:
                expected = (0,0,0,0,0)
            assert marks == expected, (path,e,expected)
        return done

    section('main', op, child, 'main')
    if info['sides']:
        back = event('return')
        phase('side', child, back)
        phase('back', back, end)
        section('side', child, back, 'child')
        section('back', back, end, 'main')
    scroll = [e for e in log if e['event'] == 'jump']
    assert len(scroll) == 8
    for i, (a,b) in enumerate(zip(scroll,scroll[1:]+[child])):
        paint = next(e for e in log if a['t_us'] < e['t_us'] < b['t_us']
                     and e.get('session') == 'main')
        assert a['target'] == paint['top'], (path, i, paint)
        jumps.append(dict(**ids, jump=i+1, target=a['target'], top=paint['top'],
                          latency_ms=(paint['t_us']-a['t_us'])/1000,
                          frame_ms=(paint['layout_us']+paint['paint_us'])/1000))
    summary.update(jump_median_ms=median(j['latency_ms'] for j in jumps),
                   jump_max_ms=max(j['latency_ms'] for j in jumps))
    return summary, log, mem, jumps


if __name__ == '__main__':
    source, output = map(Path,sys.argv[1:])
    output.mkdir(exist_ok=True, parents=True)
    rows, logs, samples, jumps = [], [], [], []
    for i,name in enumerate((source/'order.txt').read_text().splitlines()):
        path = source/name
        if not (path/'memory.csv.gz').exists():
            raise RuntimeError(f'Missing sample {name}')
        result, events_run, memory, scrolls = analyze(path)
        rows.append(dict(order=i+1, **result))
        logs.extend(events_run)
        samples.extend(memory)
        jumps.extend(scrolls)
    for name, data in [('runs.csv',rows),('events.csv.gz',logs),
                       ('memory.csv.gz',samples),('jumps.csv',jumps)]:
        write(output/name,data)
    print(len(rows), 'runs;', len(logs), 'events;', len(samples), 'samples;', len(jumps), 'jumps')
