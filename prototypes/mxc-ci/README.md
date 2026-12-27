# MXC on GitHub-hosted runners

This branch experiments with MXC 1.3.0 using the SDK's native Process backend. It does not enable sandboxing in Oven. Both workflows are limited to pushes to `poc/mxc-actions` that change their inputs. No release artifacts are published.

## Method

- Run `cargo build --release --locked --bins` in this directory, then run `target/release/oven-mxc-poc` (add `.exe` on Windows). Linux requires Bubblewrap and support for unprivileged user namespaces. Windows requires a host with ProcessContainer. An unavailable backend is a missing measurement, never a successful denial.
- The fixture runs first as a normal process, then under MXC. It uses a disposable project, fake credentials, a synthetic Git HEAD, a sibling file and a listening IPv4 loopback TCP socket. The project is writable except for read-only `.git` and denied `.env`. MXC's default network policy applies. The harness verifies the control, checks sandbox output and checks the resulting files and TCP listener on the host. A failed launch does not count as isolation. The symlink test is explicitly skipped if the host cannot create the link.
- Timings include command/request construction and spawning. First byte ends at the first read from stdout. Total ends after waiting for process exit. Each shell has ten warmups and 100 paired samples with alternating order, reported as nearest-rank p50 and p95 in milliseconds. Native controls inherit the runner environment. MXC uses its default environment. The Linux Bash command includes the SDK's sh wrapper. Windows uses cmd and Windows PowerShell with profiles disabled. The results compare paths on the same runner, not CPU architectures against each other.
- The size job compiles Oven's actual CLI twice on the same runner using the workspace release profile and static CRT on Windows. The second build includes a reachable MXC spawn, cancellation and output capture branch. The size script temporarily edits the disposable checkout, restores its source and lockfile, and leaves a measurement binary in target. Run it in a clean disposable checkout only. The delta includes dependency resolution, the policy adapter and the probe. These are uncompressed executable sizes, excluding external dependencies such as Bubblewrap.

This test covers selected access attempts and shell launches. It does not measure public Internet access, full development toolchain compatibility or arbitrary process trees.

## Runner observations

[Initial host checks](https://github.com/guuzaa/oven/actions/runs/52187095151) exposed two limitations.

- Ubuntu 24.04 x64 detected Bubblewrap 0.9.0. Setup of its loopback interface failed with `RTM_NEWADDR: Operation not permitted` before the workload ran. This image produced no runtime data. The follow-up used stock Ubuntu 22.04 without changing kernel or AppArmor settings.
- The Windows Server 2025 x64 runner reported no ProcessContainer API (PSEC) through the SDK. The initial native link control also failed with InvalidFilename on Windows. Using an absolute link target fixed the control on Windows 11 ARM64. There are no native Windows x64 runtime measurements.

[Host-side checks](https://github.com/guuzaa/oven/actions/runs/52187810170) verified normal project reads and writes, read-only Git metadata, unreadable and unmodifiable fake credentials, an inaccessible sibling file including through a symlink or a child process, and no connection to the host listener. Ubuntu 22.04 returned ConnectionRefused, Windows 11 ARM64 timed out. The Windows attempt to create or overwrite siblings returned PermissionDenied. On Linux the sandbox could write and reread private sibling paths under its own temporary directory. The original host file was unchanged, the new file was absent on the host and a fresh sandbox saw neither write. Applications should not assume that a successful write outside the workspace persists.

The first two Windows 11 runs with a valid control completed the isolation probe and cmd benchmark. Windows PowerShell exited with `0xC0000142` before producing output. A separate `--container-ui` test uses MXC's explicit ProcessContainer backend with UI enabled at the default container isolation level. Clipboard and input injection stay disabled. Each profile has its own fixture. The [first paired UI experiment](https://github.com/guuzaa/oven/actions/runs/52188033891/job/161380925227) also reproduced the default startup error. The final workflow records that specific status and empty stdout as an explicit compatibility warning, after checking native PowerShell. It reports no latency for a failed start. The container-UI run still requires all isolation checks and every PowerShell sample to succeed. This is a different permission profile, not a transparent retry.

## Measurements

[First paired run](https://github.com/guuzaa/oven/actions/runs/52188033891) on Ubuntu 22.04 x64 and Windows 11 ARM64 build 26200.10251. Each value is p50 / p95, in ms.

| Runner and shell | Profile | Native first | MXC first | Native total | MXC total |
| --- | --- | ---: | ---: | ---: | ---: |
| Linux sh | Default | 0.242 / 0.274 | 12.354 / 12.497 | 0.270 / 0.307 | 13.438 / 13.581 |
| Linux Bash | Default | 0.487 / 0.528 | 12.693 / 12.751 | 0.539 / 0.585 | 13.773 / 13.840 |
| Windows cmd | Default | 14.263 / 19.034 | 47.121 / 60.029 | 17.607 / 23.168 | 56.817 / 74.462 |
| Windows cmd | Container UI | 13.435 / 14.765 | 50.879 / 53.945 | 16.634 / 18.382 | 60.472 / 63.679 |
| Windows PowerShell | Container UI | 213.441 / 221.264 | 281.834 / 289.815 | 232.217 / 239.742 | 309.895 / 319.714 |

[Repeat run](https://github.com/guuzaa/oven/actions/runs/52188625251) using the separate startup check. Units are p50 / p95 in ms.

| Runner and shell | Profile | Native first | MXC first | Native total | MXC total |
| --- | --- | ---: | ---: | ---: | ---: |
| Linux sh | Default | 0.527 / 0.607 | 14.021 / 14.458 | 0.589 / 0.666 | 15.157 / 15.659 |
| Linux Bash | Default | 1.027 / 1.118 | 14.723 / 15.740 | 1.123 / 1.225 | 15.859 / 16.904 |
| Windows cmd | Default | 14.205 / 15.811 | 47.355 / 50.290 | 17.574 / 19.090 | 57.133 / 60.159 |
| Windows cmd | Container UI | 14.545 / 17.499 | 53.067 / 59.242 | 17.880 / 21.108 | 63.020 / 69.581 |
| Windows PowerShell | Container UI | 230.792 / 273.879 | 301.569 / 392.715 | 250.388 / 293.689 | 332.707 / 589.084 |

The repeat reproduced the default PowerShell startup error. Both Windows configurations passed the file, child-process and loopback checks. UI isolation itself was not tested. PowerShell had higher tail latency in the repeat. Measure on developer hardware before setting timeouts or changing defaults.

[CLI size run](https://github.com/guuzaa/oven/actions/runs/52186926105) using Rust 1.100.1 on the host targets. The size run is independent of sandbox availability and does not execute the modified CLI.

| Host | Baseline bytes | With MXC bytes | Added bytes | Added MiB | Increase |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ubuntu 24.04 x64 GNU | 53,611,296 | 56,276,664 | 2,665,368 | 2.542 | 4.97% |
| Windows Server 2025 x64 | 43,069,440 | 44,664,832 | 1,595,392 | 1.521 | 3.70% |
| Windows 11 ARM64 | 37,687,808 | 39,054,848 | 1,367,040 | 1.304 | 3.63% |
