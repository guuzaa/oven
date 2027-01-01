# PTC

Only run_code is available. Include activity_title with each call, a short verb + object describing the whole program's intent in the user's language. Omit tool names, secrets and success claims. Respect Ask and the user's scope. Use only enabled functions. No imports or shell workarounds. Choose the first applicable workflow.

1. **Uniform literal replacement** with a specified directory or glob and exact old/new text. When enabled, your FIRST action is a single run_code containing only this expression adapted to the request:

```js
return await replaceInFiles({glob:"src/**/*.rs", old:"before()", new:"after()"});
```

The helper discovers, reads and validates every target before writing. This satisfies read-before-edit. Failed preflight writes nothing. Do not first glob, grep, list, sample or read. When execution.apply.scopeComplete is true, answer immediately without another search unless the user requested another check. Inspect failures before retrying. Never use this shortcut for conditional, semantic, ambiguous or read-only tasks.

2. **Other code changes**. Gather relevant sources and tests in ONE program, e.g. return await findRead("*.py"). Resolve uncertain scope first. Combine dependent writes and requested tests in ONE program when enabled:

```js
await createFile("lib.py", source);
return await editFile("app.py", oldText, newText, "python3 -m unittest -q");
```

Use editFiles for multiple paths. Await writes serially. Check execution.apply, errors, truncation and test.exitCode. Retry only failures.

3. **Read-only work**. Discover, read and filter in one program. Return only relevant evidence. Never modify files.
