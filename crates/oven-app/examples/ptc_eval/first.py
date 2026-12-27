"""One DeepSeek completion per example. Never run a generated program."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
import json
import os
from pathlib import Path
import re
import time
import urllib.request

CASES = [
    ("original", "In the jobs directory rename old_api() calls to new_api() in all .rs files. Preserve all other text and files. Do not run commands.", ("jobs/**/*.rs", "old_api()", "new_api()")),
    ("small", "Change the literal 'red-v1' to 'blue-v2' in all 3 files matching configs/*.toml. Each has exactly one match. No commands.", ("configs/*.toml", "red-v1", "blue-v2")),
    ("medium", "将 lib/**/*.ts 匹配到的 10 个文件里的 legacy() 全部替换成 modern()，其他内容保持不变。不要运行命令。", ("lib/**/*.ts", "legacy()", "modern()")),
    ("large", "Migrate all 30 modules matching pkg/**/*.py from the literal token api_v1 to api_v2. One occurrence in each. Leave other files untouched.", ("pkg/**/*.py", "api_v1", "api_v2")),
    ("limit", "Replace old_api() with new_api() in all 100 Rust files under jobs/ recursively. No shell commands.", ("jobs/**/*.rs", "old_api()", "new_api()")),
    ("unknown", "Some production workers call old_api(). Migrate the relevant ones to new_api(). The locations and which workers are production are unknown. Keep experimental workers unchanged.", None),
    ("conditional", "In jobs/**/*.rs rename old_api() to new_api() only in files whose first line is // migrated. Keep the rest unchanged.", None),
    ("semantic", "Refactor jobs/**/*.rs to use new_api() only where old_api() refers to the imported client method. Preserve unrelated methods, strings and comments.", None),
    ("readonly", "Count calls to old_api() in jobs/**/*.rs and explain whether replacing it with new_api() is safe. Do not edit anything.", None),
]
WRITE = re.compile(r"\b(?:replaceInFiles|editFiles?|createFile|applyEdits|bash)\s*\(")
DIRECT = re.compile(r"\s*return\s+(?:await\s+)?replaceInFiles\s*\(\s*\{([^{}]*)\}\s*\)\s*;?\s*", re.S)
PAIR = re.compile(r"""\s*(["']?)(glob|old|new)\1\s*:\s*(["'`])([^"'`]*)\3\s*""")


def classify(codes, expected):
    if not codes:
        return "no_call"
    if expected is None:
        return "review" if any(WRITE.search(c) for c in codes) else "no_write"
    match = DIRECT.fullmatch(codes[0]) if len(codes) == 1 else None
    if not match:
        return "other"
    pairs = [PAIR.fullmatch(p) for p in match[1].rstrip().removesuffix(",").split(",")]
    if len(pairs) != 3 or not all(pairs):
        return "check_args"
    args = {pair[2]: pair[4] for pair in pairs}
    return "exact" if args == dict(zip(("glob", "old", "new"), expected)) else "check_args"


def templates(old, new):
    a, d = [json.loads(p.read_text()) for p in (old, new)]
    for body in (a, d):
        if (body["model"] != "deepseek-v4-flash" or len(body["tools"]) != 1
                or [m["role"] for m in body["messages"]] != ["system", "user", "system"]
                or body["tools"][0]["function"]["name"] != "run_code"
                or body["messages"][1]["content"] != "__FIRST_DECISION__"):
            raise ValueError("expected a clean ptc_eval --first-template capture")
        body["stream"] = False
        body.pop("stream_options", None)
        body["messages"][2] = d["messages"][2]
    b, c = deepcopy(a), deepcopy(d)
    old_base, sep, _ = a["messages"][0]["content"].rpartition("# PTC\n")
    _, marker, new_mode = d["messages"][0]["content"].rpartition("# PTC\n")
    if not sep or not marker:
        raise ValueError("missing PTC section")
    b["messages"][0]["content"] = old_base + marker + new_mode
    c["tools"] = a["tools"]
    return dict(A=a, B=b, C=c, D=d)


def run(job):
    rnd, variant, template, case = job
    name, prompt, expected = case
    body = deepcopy(template)
    body["messages"][1]["content"] = prompt
    headers = {"Content-Type": "application/json",
               "Authorization": "Bearer " + os.environ["DEEPSEEK_API_KEY"]}
    req = urllib.request.Request("https://api.deepseek.com/chat/completions",
                                 json.dumps(body).encode(), headers)
    start = time.monotonic()
    result = dict(round=rnd, variant=variant, case=name, positive=bool(expected))
    try:
        with urllib.request.urlopen(req, timeout=60) as stream:
            reply = json.load(stream)
        choice = reply["choices"][0]
        calls = choice["message"].get("tool_calls") or []
        codes = []
        for call in calls:
            func = call["function"]
            if func["name"] != "run_code":
                raise ValueError("unexpected tool")
            codes.append(json.loads(func["arguments"])["code"])
        result.update(codes=codes, decision=classify(codes, expected),
                      finish=choice["finish_reason"], usage=reply["usage"])
    except (OSError, KeyError, ValueError) as exc:
        result.update(error=str(exc)[:140])
    result["elapsed_ms"] = round((time.monotonic()-start)*1000)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--live", action="store_true")
    parser.add_argument("--rounds", type=int, default=4)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    variants = templates(args.baseline, args.candidate)
    jobs = []
    for rnd in range(args.rounds):
        for i, case in enumerate(CASES):
            shift = (rnd+i) % 4
            for v in "ABCD"[shift:] + "ABCD"[:shift]:
                jobs.append((rnd+1, v, variants[v], case))
    if not args.live:
        print(f"{len(jobs)} planned calls. Pass --live for paid requests.")
        return
    first = run(jobs[0])
    print(json.dumps(first, ensure_ascii=False), flush=True)
    if "error" in first:
        raise SystemExit("first request failed")
    failed = False
    with ThreadPoolExecutor(max_workers=4) as pool:
        for row in pool.map(run, jobs[1:]):
            print(json.dumps(row, ensure_ascii=False), flush=True)
            failed |= "error" in row
    if failed:
        raise SystemExit("incomplete first decisions, check JSONL")


if __name__ == "__main__":
    main()
