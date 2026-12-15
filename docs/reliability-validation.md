# Reliability changes and validation

The current repository is the product baseline. These changes preserve the existing CPU normalization, temperature aggregation, observed-process disk throughput, interface inclusion, four-disk limit, optional-feature policy, and multiple-instance behavior. The approved UX changes are scrolling below 850 logical pixels, thinner rings for large CPU counts, and the memory label “Total.”

## Runtime ownership

`Sampler` owns one worker thread, which constructs and exclusively uses `DataCollector` and its mutable baselines. It publishes complete snapshots through a short mutex critical section. The IPC command clones that snapshot; platform collection never runs in the IPC handler. Sequence, age, and failure fields distinguish startup, stale data, and new samples. Age starts at sampler creation until the first successful sample, so blocked initialization or first collection becomes stale after five seconds too. A successful publication resets age and clears the stale state. A collector panic discards the collector and retries with fresh baselines.

The Svelte mount owns polling, native listeners, window operations, and external-IP refresh. Polling permits one outstanding request and retries after invocation or processing failures. Unavailable sources produce empty widget inputs and graph gaps. Each chart action destroys its uPlot instance on teardown. Preferences remain in the existing localStorage keys; geometry persists the main panel's anchor independently of which side contains preferences.

## Addressed reliability findings

These findings were confirmed during the reliability work in PR #77. The table records the current implementation and regression coverage; later maintenance removals are called out where they changed a validation boundary. Native platform execution limits are listed separately.

| Priority | Confirmed failure                                                                                                                                                                        | Change and regression coverage                                                                                                                                                                                                                                                                                                                                                              |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P1       | Collection and initialization can block startup/IPC; a poisoned collector mutex prevents subsequent reads.                                                                               | `src-tauri/src/main.rs`, `sampling.rs`: worker ownership, published snapshots, panic recovery, nonblocking shutdown. Native tests cover a blocked collector and reconstruction after panic.                                                                                                                                                                                                 |
| P1       | Rust `Option` values serialize as null; frontend assumptions throw, and an uncaught polling rejection stops updates. Failed collectors can retain old values without indicating failure. | `data_harvester.rs`, `vite-env.d.ts`, `lib/telemetry.ts`, `lib/polling.ts`, `App.svelte`: clear each sample, normalize nullable data, indicate partial/stale samples, retry safely. Tests render every widget with missing sources and exercise rejection, processing failure, and unmount.                                                                                                 |
| P1       | Mounted disk metadata reaches an HTML tooltip sink while CSP is disabled.                                                                                                                | `TooltipText.svelte`, `Arc.svelte`, `DiskWidget.svelte`, `tauri.conf.json`: escaped text with explicit line breaks, restrictive production/development CSP, lint prohibition on raw HTML. SSR regression covers malicious metadata.                                                                                                                                                         |
| P2       | Network bits are displayed as bytes; subtracting aggregate interface counters creates spikes or masks traffic during adapter changes.                                                    | `network.rs` and its platform collectors: byte units and per-interface successful-sample baselines. Tests cover units, delayed samples, additions, removals, and resets.                                                                                                                                                                                                                    |
| P2       | Linux truncates I/O intervals to whole seconds; sysinfo interval totals are exposed as per-second rates. PID reuse or missing I/O readings contaminate baselines.                        | `rates.rs`, process collectors: fractional elapsed time, Linux start-time identity, reset/missing-baseline handling. Native tests cover counter rollback, identity changes, unavailable readings, and fractional intervals.                                                                                                                                                                 |
| P2       | `/proc/stat` parsing treats the `cpu` prefix as the first counter.                                                                                                                       | `processes/linux.rs`: validate and consume the label, parse actual counter columns, retain steal and avoid double-counting guest time. Fixtures use real line shape, including malformed input.                                                                                                                                                                                             |
| P2       | Positional zip truncates CPU histories permanently after topology changes; large ring stacks produce invalid radii.                                                                      | `cpu/native.rs`, `ArcStack.svelte`, `lib/utils.ts`: resize/rebaseline history on topology changes, scale geometry only when needed. Tests cover shrink/grow, missing counters, resets, and 1–128 CPUs.                                                                                                                                                                                        |
| P2       | A missing, malformed, or disappearing Linux sensor invalidates valid peers; missing hwmon can suppress thermal fallback.                                                                 | `temperature/linux.rs`: isolate optional device metadata and individual read failures, reject nonfinite values, preserve valid peers and thermal fallback. Three filesystem-fixture tests also preserve sleeping-device semantics.                                                                                                                                                          |
| P2       | macOS `ps` fallback can fail the whole process list, parse rows incorrectly, or block collection indefinitely.                                                                           | `processes/macos.rs`, `macos_freebsd.rs`, `ps.rs`, `utils/process.rs`: skip an empty fallback, use the absolute utility path and fixed locale, enforce timeout/output limits and child reaping, validate rows independently, and retain primary results on failure. Parser/subprocess tests run across CI, and macOS verifies that the fallback reads a live process. The former custom `kinfo_proc` ABI fallback was removed with unused parent-PID telemetry. |
| P2       | Deduplicating disks by used capacity hides unrelated volumes.                                                                                                                            | `lib/telemetry.ts`: identity uses device and mount point; capacity changes do not affect identity. Regression keeps equal-capacity volumes distinct.                                                                                                                                                                                                                                        |
| P2       | Fixed height clips controls on short displays; concurrent preference changes race window sizing and persistence.                                                                         | `lib/windowGeometry.ts`, `App.svelte`, `Preferences.svelte`: serialize mutations, clamp to work areas, cap logical height, scroll, preserve main-panel anchor, refit after monitor/DPI changes, tolerate unsupported positioning. Tests cover work areas, negative coordinates, DPI, rapid toggles, monitor changes, and disposal.                                                          |
| P2       | Release tags are not checked against all version sources; partial release reruns collide with existing drafts/assets. Publication does not verify the complete asset set.                | `.github/scripts/release.cjs`, `release.yml`: stable-tag/version preflight, exact candidate asset set with `SHA256SUMS`, environment-approved tagging that rejects reruns and existing tags, checksum verification before upload, source-commit marker and current-tag checks, draft-only replacement, complete asset checks, awaited publication, per-ref workflow serialization. Mocked API and fixture tests cover mismatches, retries, published-release refusal, missing provenance, missing or unexpected assets, and changed bytes or checksums. |
| P3       | Chart teardown omits renderer cleanup; color changes miss the current redraw; style updates mutate caller-owned data.                                                                    | `lib/actions.ts`: explicit renderer destruction, colors applied before redraw, immutable property handling. A renderer-contract regression covers teardown and redraw ordering.                                                                                                                                                                                                             |
| P3       | CI does not exercise regression/type/lint checks and Cargo may resolve beyond the committed lockfile.                                                                                    | Both workflows now run frontend checks/tests/build, `cargo test --locked`, and Tauri builds with `--locked`. Existing action pins, Rust stable policy, framework versions, and packaging choices remain unchanged.                                                                                                                                                                          |

## Current automated validation baseline

The current repository passes the local checks that do not require another operating system or an interactive desktop:

- `npm run check`: zero errors and warnings.
- `npm run lint`: passes.
- `npm test`: all 34 frontend and release tests pass.
- `npm run build`: passes.
- `cargo test --locked --manifest-path src-tauri/Cargo.toml`: all 66 Rust tests pass on Linux.

The merged reliability and maintenance PRs [#77](https://github.com/ChrisLauinger77/toerings/pull/77) through [#82](https://github.com/ChrisLauinger77/toerings/pull/82) passed the CI matrix in use at the time, which included Ubuntu 22.04 x86_64. The current matrix uses Ubuntu 24.04 x86_64 and retains the macOS arm64, macOS Universal, and Windows x64 targets.

Each matrix job performs a clean `npm ci`, the frontend checks/tests/build, locked Rust tests, and a locked Tauri build. Linux repacks the AppImage, generates its `.AppImage.zsync` companion, inspects the Debian, RPM, and AppImage bundles, and smoke-tests the Debian and AppImage under Xvfb. macOS verifies the strict ad-hoc app signature, and Windows performs a ten-second executable startup smoke test and creates the NSIS and portable bundles.

These checks establish compilation, unit/regression behavior, package structure, signatures where configured, and limited startup survival. They do not claim interactive GUI behavior, native menu appearance, compositor-specific behavior, suspend/resume recovery, or long-running telemetry correctness.

## Native collector migration

The native collector smoke test reads RAM, swap and disk enumeration on all three supported
desktop platforms, plus CPU and the first network sample on Linux and macOS. A Linux container may
expose only virtual mounts. Synthetic tests cover CPU average toggling, partial and complete
interface failures, Windows disk quotas and zero, small and multiple pagefiles.

Linux and macOS keep the average CPU baseline current while the average is disabled. On macOS,
changes in core count reset the summed average and per-core baselines together. Linux uses
the kernel's independent aggregate. A malformed aggregate leaves valid per-core readings intact
and keeps a zero placeholder in the average slot when the average is enabled. The frontend
excludes the optional `Avg` entry from both the core rings and the sum used for CPU load.

On Linux, ToeRings reads `/proc/self/mounts` as bytes and decodes kernel escapes once. Device
resolution and disk capacity lookups use the original path bytes. Only display labels replace
invalid UTF-8 with `�`. Tests check capacity on directories with spaces and non-UTF-8 names,
preserve other disks and distinguish an escaped space from a literal `\040` in a filename.

On macOS, network rates use the elapsed time between successful reads for each interface name
and index, even if a poll runs late. Only interfaces with failed queries have a recovery limit.
Counters remain usable through five seconds after the first failed query, even after a long
pause before that failure. Repeated failures do not extend the window. Removed, replaced or
expired interfaces start a new baseline. A partial sample advances the readable counters.
An interface can disappear between enumeration and the counter query. When the only failures
are `ENOENT` or `ENXIO` on interfaces without usable counters, ToeRings checks the list once
more. It suppresses the warning only if the refreshed list omits every affected name and index
pair. A failed recheck or a still-listed interface keeps the warning visible, including on the
first poll and after counter expiry. Other unavailable sources take priority in the banner.

Failed initial enumeration leaves the sample unavailable and history unchanged. If every query fails,
the sample is unavailable and the failed interfaces follow the same expiry rule. A successful
empty enumeration clears the history.

Windows reports the sum of current pagefile usage and capacity from `K32EnumPageFilesW`, scaled
by the system page size. A successful enumeration without pagefiles produces zero used and total.
If enumeration fails without invoking the callback, a cleared last error or `ERROR_NO_MORE_FILES`
also yields zero used and total. Other errors leave swap unavailable without discarding the RAM
sample. A failed enumeration after a callback discards the potentially incomplete totals.
If Windows supplies no error code in that case, the diagnostic names the failed API.
Default tests cover these statuses, a zero-size record and callback failure on overflow.
The native smoke test still reads swap on Windows. The separate PowerShell and CIM comparison
is opt-in. The CI and release workflows skip it.

For native comparisons, keep the same set of mounts and interfaces across builds.

- Linux uses `/proc/stat`, `/proc/net/dev` and `/proc/meminfo`. Check CPU hotplug, a disappearing
  interface and an encrypted disk. Reserved filesystem blocks must stay out of used space.
- On both Mac architectures, compare active plus wired pages against `vm_stat`, swap against
  `sysctl vm.swapusage` and cumulative interface counters against `netstat -ib`. Check APFS and
  FAT mounts, low-priority CPU workloads, nonzero swap, VPN transitions and stable Mach resource
  usage during a long run. On macOS 15.4 or newer, compare `mount` output for FSKit-mounted FAT32
  and exFAT media with the collected paths. Record the source and flags. ToeRings requires a local
  `lifs` mount and a block device under `/dev`. It accepts a BSD disk name, a device path or a
  `fat`, `msdos` or `exfat` URL identifying that disk. The scheme is case-insensitive and the
  disk name may have leading slashes. Verify that SSH and cloud mounts are excluded.
- On Windows, compare swap with the summed current and allocated sizes from
  `Get-CimInstance Win32_PageFileUsage`. Check a small pagefile, high commit pressure and no pagefile.
  Run `cargo test --locked --manifest-path src-tauri/Cargo.toml windows_pagefiles_match_the_running_host -- --ignored --nocapture`
  on hosts with and without active pagefiles to record the count and reported capacity.
  Empty removable drives should produce no modal dialogs. Verify drive letters and volume GUIDs
  and check that used space reflects the caller's quota even when the volume has more space free.

## Linux X11 startup follow-up

[CI on commit `9b3cff9`](https://github.com/ChrisLauinger77/toerings/actions/runs/34013167944) passed native tests on every platform but the installed Debian package aborted under Xvfb with an XCB threading assertion. Startup now calls `XInitThreads` before Tauri/GTK initialization and worker creation, checking its return value. The Linux dependency uses the same `x11` version already present in the Cargo lockfile. This initializes Xlib locking without selecting a graphics backend or opening a display.

The Debian and AppImage smoke tests preload `tests/native/x11-thread-guard.c` to reject `XOpenDisplay` before successful thread initialization, and require an explicit verification marker as well as the existing ten-second survival check. The guard only monitors the `ToeRings` executable; inherited use in WebKit subprocesses is ignored. Local controlled probes covered missing, failed, and successful initialization and subprocess exclusion. The current CI matrix passes both packaged startup checks. This validates the guarded X11 startup order under Xvfb, not native Wayland startup or interactive desktop behavior.

## Historical follow-up: Unix collector inputs

This pass originally covered Linux RAM input validation and Unix username lookup. Before changing the RAM parser, a temporary harness running the original parser confirmed that empty input returned `(0, 0)` and inconsistent cache counters caused subtraction overflow in a debug build.

- Linux RAM parsing now requires all six distinct counters with numeric values and `kB` units. Missing, duplicate, malformed, zero-total, or arithmetically inconsistent samples return an error. Checked arithmetic preserves the existing cache formula and the `total - free` fallback when unused memory exceeds total. The existing collector error path leaves RAM unavailable for that sample and retries on the next collection.
- Six RAM regressions cover valid accounting, field order and whitespace, missing/duplicate/malformed input, overflow/underflow, and successful reads after invalid or missing files.

The `getpwuid_r` hardening and its username tests were useful at the time, but PR #82 subsequently removed Unix username collection together with the unused user/UID transport fields. That deleted lookup has no remaining ABI, blocking-call, cache-recovery, or native macOS validation requirement. The RAM parser and its Linux filesystem-recovery tests remain current; its pure parsing tests also run on the other CI hosts.

No product or UX semantics were changed by the surviving RAM validation. Blocking filesystem reads remain subject to the collector-worker limitation described below.

## Native menu language synchronization

PR #79 changed only native menu synchronization. Re-running the original reactive block with a rejected native command confirmed that it recorded German as applied before the command completed and suppressed a subsequent German request. Preferences, locale persistence, system-language detection, and web translations retain their existing behavior.

The mounted frontend now owns a synchronizer and its locale-store subscription. Requested language and confirmed applied language are separate. One native call runs at a time; changes during that call coalesce to the latest selection. A successful reply records the language that actually completed, then reconciles any newer request. Failure invalidates confirmation because replacing a menu can partially mutate native state. Each new selection allows one initial attempt and two retries, delayed by 250 ms and 1 second. Duplicate requests do not reset that budget; a different active language or a fresh mount starts a new budget. Disposal unsubscribes and cancels retries, while an already dispatched native operation is allowed to finish.

The Unix command now builds and installs the menu inside a main-thread callback and awaits its result through a one-shot channel. This mattered with the Tauri 2.11.5/Wry runtime locked at the time: off-thread `set_menu` can enqueue native work before returning, whereas its nested main-thread operations execute inline when already on that thread. Dispatch success alone is not acknowledged as menu success. Build/replacement errors and a dropped callback are returned to the frontend. Windows retains its existing no-menu command behavior.

Ten frontend tests cover acknowledgement, automatic retry, exhaustion, latest-selection coalescing, stale failures/timers, switching back to a previous language, disposal, and immediate web translations through the real locale stores. Four Rust tests cover delayed acknowledgement, operation failure, dispatch failure, and a dropped callback. These tests are included in the current local and CI baselines above. PR #79 and the subsequent maintenance PRs passed all four build targets.

Native Linux/macOS menu rendering, translated About metadata, and unchanged menu actions/accelerators still require desktop testing. Test startup with a saved language, rapid switches through all four languages, and switching back while an update is pending. The completion result is the result reported by Tauri, not a visual verification: Tauri's menu internals do not propagate every lower-level GTK initialization error. No framework replacement or platform-specific menu implementation is included. A native operation that never completes is not timed out or overlapped with another non-cancellable update.

## Remaining manual and platform-specific validation

The build matrix is established and passing; it is no longer an outstanding validation item. The following gaps require interactive hardware, native desktop sessions, induced failures, or an authorized release scenario that the automated matrix does not provide:

1. On native builds, verify fresh samples arrive after startup; suspend/resume, adapter replacement, counter resets, and permission-denied process/sensor reads recover. A worker stuck in an OS read must leave the UI responsive and show stale status after five seconds. Quit must remain responsive.
2. On macOS, compare fallback CPU readings with `/bin/ps` and exercise empty, missing, and exiting PID sets. CI already runs the live-process fallback test on macOS. The deleted `kinfo_proc` bindings are not part of current validation.
3. On Linux X11/Wayland and on macOS/Windows, open/close preferences rapidly on either side of a screen, restart with preferences previously on the left, change DPI, unplug a monitor, and move to a short display. Confirm the main panel stays reachable, scrolling reaches all controls, and compositor refusals still allow preferences to open. Explicit position restoration remains compositor-dependent.
4. Verify production CSP permits Tauri IPC, appearance controls, local fonts, charts, and native external-IP lookup. In development verify HMR too. Mounted names containing HTML must remain text. CSP uses inline styles because the current components and charts need dynamic styling; scripts have no unsafe-inline/unsafe-eval allowance.
5. In an authorized release failure exercise, re-run a failed `publish-release` job after approval, including replacing an already uploaded draft asset. Candidate reruns are rejected before tagging. The mocked regressions validate the rules, but not a deliberately failed live release. Before publication, confirm that the candidate contains the exact asset set defined in [the release script](../.github/scripts/release.cjs), including the `.AppImage.zsync` companion, plus `SHA256SUMS`. Confirm that every listed digest matches and that downstream jobs run after publication. Published releases and old drafts without the source marker are deliberately refused. Adopting such a draft requires explicit review.

For manual frontend testing, run `npm run dev` and open `/tests/browser.html?cpus=128&height=600`.
This page uses Tauri's mock transport and never calls the external-IP service. In browser developer
tools, run `fixture.setMode("network-partial")`. Check that the rates remain visible, the banner
indicates incomplete rates and the tooltip explains that some interfaces could not be read.
Run `fixture.setMode("ready")` and verify that both warnings clear on the next poll.
The fixture also supports `"missing"`, `"rejected"` and `"stale"` modes,
`fixture.requests()` and `fixture.stop()`. Verify recovery, scrolling, escaped tooltip text and no
new polling after unmount. Native compositor behavior and WebKit/WebView2 IPC require separate tests.

## Deliberately unchanged and remaining limits

- CPU normalization and load interpretation, which sensors constitute CPU temperature, sleeping-device zero-temperature aggregation, and whether disk throughput should measure whole devices or observed processes require product decisions.
- Interface inclusion, the four-disk limit, multiple-instance policy, and appearance storage policy remain unchanged.
- The CI and release matrix covers Ubuntu 24.04 x86_64, macOS arm64 and a Universal bundle, and Windows x64 with default features. It does not cover FreeBSD, non-default `battery`, `gpu`/`nvidia`, or `zfs` feature combinations, native macOS x86_64 execution, native Wayland sessions, or architectures outside those targets.
- macOS artifacts are ad-hoc signed but not notarized. Windows artifacts are not code-signed. Those are intentional release-policy limits, not uncompleted reliability validation.
- There is one collector worker. Rust cannot safely cancel an arbitrary blocked kernel or filesystem read; the UI remains usable, but telemetry cannot resume until that call returns. Independent collector workers or process isolation should be considered only with evidence of a recurring blocked source.
- The subprocess capture helper is scoped to trusted utilities such as `/bin/ps`. It does not promise process-tree cancellation for arbitrary shell commands whose descendants retain stdout.
- Dependency replacement and broad frontend modernization were not mixed into these correctness fixes. Subsequent maintenance PRs removed unused backend fields and inactive diagnostics without changing displayed behavior; regressions now assert the reduced transport shape. Release builds consume the existing npm/Cargo locks, but moving OS images and the repository's required stable Rust policy still limit bit-for-bit reproducibility.
