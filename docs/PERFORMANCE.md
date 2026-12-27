# Runtime measurements

Measured on Linux x86_64, Ryzen 9 9950X3D, Rust 1.98.1, rquickjs 0.13.0,
with four Tokio workers. The bench profile uses release optimization,
LTO and one codegen unit. No local QuickJS patch was enabled. These are
desktop measurements without fixed CPU affinity or frequency.

The baseline is the merged 0.5.0 runtime. The changed cache evicts its
least recently used entry instead of clearing every entry when full.
Both measurements use the same benchmark source, 30 samples, a one-second
warmup and a three-second measurement window. Raw samples and 95%
confidence intervals are in [the measurement record](performance-2026-09-12.json).

| Workload | Before | After |
| --- | ---: | ---: |
| Hot script plus a distinct cold script, 32 cache slots | 5.71 us | 3.84 us |
| Same workload, cache disabled | 63.66 us | 63.69 us |

The mixed workload takes about 33% less time. Its hot script contains
512 no-op statements and returns its argument plus one; the cold script
changes each iteration. This measures the cost of losing a useful
compiled script to cache churn. It does not establish a 33% improvement
for every script or either consuming application.

The measurements before the VM admission and cancellation changes were:

| Operation | Time |
| --- | ---: |
| Build default realm | 1.98 ms |
| Dispatch an empty VM job | 319 ns |
| Empty `Runtime::run` bracket | 683 ns |
| Cached `eval_script`, returning one number | 1.11 us |
| Cached script with one await | 2.25 us |
| Stored synchronous handler and request/response conversion | 1.79 us |
| Stored asynchronous handler and request/response conversion | 3.10 us |

Stored handlers use a streaming console and pass a request object to a
previously installed function through `Runtime::run`, following ferrimock's
dispatch shape. Both validate the returned response on every iteration.
They exclude HTTP routing, sockets, host-specific bindings and browser I/O.
The mixed-script workload represents repeated script evaluation with
changing scripts, relevant to browser automation. Full ferrimock and
ferridriver throughput and tail latency remain separate measurements.

Run the focused comparison before and after a cache change:

```sh
cargo bench -p ferrijs --bench runtime -- script_working_set \
  --sample-size 30 --warm-up-time 1 --measurement-time 3 --save-baseline before
cargo bench -p ferrijs --bench runtime -- script_working_set \
  --sample-size 30 --warm-up-time 1 --measurement-time 3 --baseline before
```

Run the broader runtime measurements:

```sh
cargo bench -p ferrijs --bench runtime -- \
  'startup|run_overhead|stored_handlers|script_working_set' \
  --sample-size 30 --warm-up-time 1 --measurement-time 3
```

The correctness changes accompanying these measurements require both
grants for read/write file handles and combined filesystem access modes,
preserve open error metadata, and coerce proxy array lengths without
panicking in the Rust deserializer. File creation, exclusive flag aliases
and proxy length cases were checked against Node 26.8.1.

These fixes do not provide process isolation or close the separate
path-check/open race. Host VM jobs now have a configurable count bound. Rust-side body buffers
and directly spawned tasks still need separate bounds for hostile workloads. See
[the sandbox model](SANDBOX.md) for the boundary a host must enforce.

## VM admission, cancellation and browser callbacks

The VM now limits queued plus active host jobs and cancels abandoned
jobs. A dropped armed run poisons its realm and requests an interpreter
interrupt. The single persistent VM owner remains in place, so a parked
run can still receive callbacks.

The first admission implementation used a Tokio semaphore. Its permit
release locks a waiter list even though this API never waits for
capacity. An atomic permit counter removes that lock. Cancellation
registers a wakeup only when the job parks, avoiding that work for
synchronous dispatch.

The following are Criterion slope estimates from the same workloads.
The baseline includes the earlier fixes above, before the VM changes.
Raw samples and 95% confidence intervals for the baseline, semaphore,
two exploratory atomic passes and final release-order fix are retained
in the [VM measurement record](vm-performance-2026-09-12.json).

| Operation | Before VM changes | Final implementation |
| --- | ---: | ---: |
| Empty VM dispatch | 322 ns | 340 ns |
| Dispatch touching globals | 325 ns | 352 ns |
| Empty run bracket | 690 ns | 694 ns |
| Cached numeric script | 1.126 us | 1.166 us |
| Cached script with one await | 2.353 us | 2.362 us |
| Small script with one argument | 1.122 us | 1.241 us |
| Batch of 16 concurrent runs | 14.10 us | 16.44 us |

Empty dispatch fell from 384 ns with the semaphore to 340 ns with the
atomic counter. Compared with the original unbounded, uncancellable
dispatch, the final implementation costs another 18 ns. The small
argument workload costs 11% more; concurrent batches cost 17% more by
these final slope estimates. Earlier atomic passes measured the latter
at 14.75 and 15.15 us. These changes buy bounded admission and
cancellation safety, not a general throughput improvement. Desktop
load and scheduling remain uncontrolled; neither consuming application's
end-to-end throughput is established here.

Ferridriver had a separate deadlock: its WebSocket pump awaited one
callback's promise before invoking the next callback. A handler awaiting
a later message, or a message on another socket, stalled the pump. It
now preserves invocation order while observing returned promises
independently. This matches the callback dispatch in
[Playwright's client source](https://github.com/microsoft/playwright/blob/d1ead3ecca23182f2d06d761c28e3d4edafb6595/packages/playwright-core/src/client/network.ts).

Both new browser regressions timed out at 5 seconds before the fix.
In the final combined suite they passed in 48–53 ms on the two Chromium
transports, 323–380 ms on BiDi and 157–163 ms on WebKit. These are test
durations proving the deadlock is gone, not throughput ratios. All 81
selected browser tests passed; 11 existing skips remained.

The final ferrijs gate passed formatting, Clippy with warnings denied,
and 532 tests, with two existing ignored doctests. Ten VM regressions
cover queued and parked cancellation, busy-script interruption, poisoned
realm reuse, capacity recovery, concurrent admission, reentrant callbacks,
invalid capacity, releasing a completed job before replying, and rejection without changing an active run's console
or limits. Ferridriver's scripting checks passed 77 Rust tests, Clippy
and the e2e TypeScript typecheck; ten existing Rust tests/doctests were
ignored.

Ferridriver's workspace now patches all six ferrijs crates to the sibling
checkout, so normal Cargo builds use these fixes without a command-line
override. Its dependencies require 0.5.0; the previous 0.2.4 Git pin is
removed. Cargo metadata was checked to confirm that all six resolve to
this checkout. A standalone checkout therefore needs the sibling runtime
until those patches are replaced with a published release containing the
fixes.

## 0.6.0 release candidate, 2026-10-05

Measured on the same machine with Rust 1.98.1, comparing 0.5.0 (rquickjs
0.13) with the candidate (rquickjs 0.14). Both use the candidate's bench
source and neither has the local QuickJS patch. A third build carries
every change except the cache tag, the engine bump and the bench fix, so
a difference can be placed either on the earlier fixes or on the engine.
Builds alternated within each round. Every row and run, with 95%
confidence intervals and the raw samples of the VM-job and run-bracket
rows, is in [the measurement record](performance-2026-10-05.json).

A full `just bench` now completes. The two module-evaluation cases
declared every module on one realm for the whole run, and Criterion's
warm-up ran that realm out of memory on 0.5.0 as well; they now take a
fresh realm every 1024 evaluations, outside the timed loop.

| Operation | 0.5.0 | Pre-engine | Candidate | Recorded 2026-09-12 |
| --- | ---: | ---: | ---: | ---: |
| Empty VM dispatch | 323 ns | 336 ns | 336 ns | 340 ns |
| Dispatch floor | 320 ns | 339 ns | 337 ns | |
| Empty run bracket | 674 ns | 693 ns | 683 ns | 694 ns |
| Cached numeric script | 1.172 us | 1.162 us | 1.151 us | 1.166 us |
| Cached script with one await | 2.305 us | 2.322 us | 2.341 us | 2.362 us |
| Small script with one argument | 1.151 us | 1.166 us | 1.163 us | 1.241 us |
| Batch of 16 concurrent runs | 14.55 us | 14.37 us | 14.80 us | 16.44 us |
| Build default realm | 1.884 ms | 2.005 ms | 1.905 ms | 1.977 ms |
| Hot script plus a cold one, 32 slots | 5.91 us | 4.01 us | 3.98 us | 3.84 us |

Each cell is the mean of every run of that build, between two and nine
of them. The candidate is no slower than the recorded figures on any
VM-job or run-bracket row.

Against 0.5.0, two differences outlast reruns. VM dispatch costs 13 to
17 ns more, about 4%, and the scalar `json_to_js` and `value_to_json`
cases move with it because a dispatch is most of their time. All of it
arrives with the admission and cancellation change: the pre-engine build
already has it and the engine adds nothing. It is the cost measured and
explained in the section above.

`crypto.getRandomValues` on a 32-byte array is 3.3% slower, and only
with the new engine. quickjs-ng now hashes the atom before indexing an
object's property table, where it used to mask the atom directly, to
stop power-of-two keys from sharing a bucket. A profile of the case
moves `JS_GetPropertyInternal` from 1.8% to 3.9% of samples. Nothing in
the property-heavy JS rows moved beyond noise.

The module registry's lookups, whose code has not changed since 0.5.0,
moved by a fraction of a nanosecond in both directions (`serves_hit`
0.2 ns slower, `canonical_hit` 0.6 ns faster). That is where the linker
placed the code, not more work.

Startup measured up to 6% slower in a single pass, and within 2.4%
either way across three alternating rounds of 100 samples, so it is
noise. Of the 103 cases, the full run marked 17 slower; two more
alternating rounds left only the rows above. The full run also has the
engine faster at `throw_catch_50k` (12.6%) and `sha256_20k` (5.1%),
each from one run.

## Lazy globals and the parked-run backstop, 2026-10-10

Measured on an Apple M-series Mac (18 cores) with Rust 1.99.0, comparing
the commit before these changes (`54a066c`) with the result. The desktop
carried other builds and browser tests throughout, which moved Criterion
wall times by up to 8% between identical binaries. These figures are
therefore instructions retired, which `/usr/bin/time -l` reports per
process: `examples/profile` runs each workload single-threaded at two
iteration counts, and the difference divided by the extra iterations is
the cost of one. Builds alternate on every repetition, and the old
binary runs twice under two names so each table carries its own noise
floor.

| Workload | Before | After |
| --- | ---: | ---: |
| Build a default realm | 3,050,506 | 2,188,420 |
| Empty VM dispatch | 3,718 | 3,723 |
| Empty run bracket | 7,522 | 7,159 |
| Cached script returning a number | 14,091 | 13,743 |
| Script with one `await` | 28,328 | 28,036 |
| Script returning its object argument | 32,561 | 32,207 |
| Script returning a JSON literal | 14,494 | 14,155 |
| Script returning an object literal | 37,899 | 37,876 |

The same-binary control moved by at most 0.2% on any row. Building a
realm costs 28% fewer instructions, because the streams, `Buffer`,
`crypto`, `URL`, the text codecs, `performance`, `FormData` and the
compression streams install on first read rather than at build. The run
bracket is cheaper because the backstop timer now starts only once a run
parks on an await outside the VM. Before, every run registered a tokio
timer, which locks a timer wheel that every realm on the runtime shares.

Two effects had to be found before that held. A lazy realm keeps no
promise alive, and QuickJS caches an object shape only while some object
uses it, so every async run rebuilt the Promise shape: about 200
instructions a run until `PromisePrimordials` was made at build again.
Lazy globals alone also left 50 to 80 instructions on two workloads
that no changed code runs on, which bisection put on code generation
rather than work; the backstop change more than covers it. A
`JSON.stringify` fast path for `value_to_json` was tried and measured
28 to 33% more instructions on objects than the serde walker, so it was
dropped.

Reproduce with any two builds of `examples/profile`:

```sh
/usr/bin/time -l target/release/examples/profile script_noop 300000 --threads 1
/usr/bin/time -l target/release/examples/profile script_noop 50000 --threads 1
```

## The run path and the conversions, 2026-10-10

The same method as the section above. The commit before any of this
work (`54a066c`) and the result were both built with the Command Line
Tools SDK. Builds alternate on every repetition, and the result runs
twice under two names as a noise control, which moved no row by more
than 0.4%.

| Workload | Before | After |
| --- | ---: | ---: |
| Build a default realm | 3,048,079 | 2,152,189 |
| Empty VM dispatch | 3,709 | 3,644 |
| Empty run bracket | 7,532 | 6,807 |
| Cached script returning a number | 14,085 | 9,240 |
| Script with one `await` | 28,301 | 27,249 |
| Script returning its object argument | 32,559 | 25,836 |
| Script returning a JSON literal | 14,488 | 9,651 |
| Script returning an object literal | 37,821 | 28,311 |
| 1,000 object literals in a script | 3,319,802 | 3,318,207 |
| `json_to_js`, 1,000 rows | 4,512,879 | 3,857,969 |
| `json_to_js` then `value_to_json`, 1,000 rows | 14,857,382 | 10,286,595 |

A script that never mentions `await` now runs as a plain function, so
it makes no promise per call. Each run reads the clock once instead of
three times. Both conversions now run over the raw engine instead of
rquickjs values and serde. Each takes the same steps as before, which
tests pin against the old code kept as a test-only reference. The VM
loop no longer draws a random number or enters an empty tracing span
per job.

The engine is a branch of quickjs-ng 0.19.0 with changes of ours, in the
`rquickjs` checkout beside this one. What the runtime used to do about the
engine from outside is done in it instead:

- An arena that empties is kept for reuse, so the realm no longer watches
  its allocator to hold some open.
- A shape that an object leaves behind is kept for the next object like it,
  and leads there without a lookup. Rows of a list, literals and closures
  all go along shapes that are there already.
- `JSON.parse`, `json_to_js` and messages between realms read a row's
  values first and make the object at once, of a layout made for the list.
- `await` and `then` settle the promise itself where no script can see its
  resolving functions, and none are made.
- An asynchronous context is part of a reaction and a job. There are no
  hooks on `Promise.prototype` any more.
- A `let` or `const` is checked for being initialized only where that is
  not certain, which also lets the short forms of loops and sums be used.

Instructions an iteration, `examples/profile`, release build with LTO, one
thread, the best of three:

| Workload | 0.14.0 | 0.15.0 | |
| --- | ---: | ---: | ---: |
| Realm start | 1,706,675 | 1,468,343 | -14.0% |
| Minimal realm start | 1,635,553 | 1,386,793 | -15.2% |
| `json_to_js`, 1,000 rows of 4 | 3,125,525 | 1,368,072 | -56.2% |
| `json_to_js` then `value_to_json` | 8,086,251 | 6,393,974 | -20.9% |
| `JSON.parse`, 1,000 rows of 8 | 7,248,151 | 3,132,658 | -56.8% |
| 1,000 literals of 4, kept | 4,339,929 | 2,849,089 | -34.4% |
| 1,000 literals of 4, dropped | 3,480,939 | 1,673,752 | -51.9% |
| 1,000 `new` of 3 fields | 3,152,598 | 2,265,604 | -28.1% |
| 1,000 `await` | 5,332,895 | 1,560,059 | -70.7% |
| 1,000 `then` | 7,131,086 | 3,056,120 | -57.1% |
| 1,000 `await` in an `AsyncLocalStorage` | 9,112,572 | 2,573,426 | -71.8% |
| 2,000 closures made and called | 4,993,536 | 3,039,871 | -39.1% |
| 20,000 calls | 9,752,674 | 8,272,039 | -15.2% |

An empty run and an empty dispatch stay within the noise of 1%.

For many scripts from the command line, `ferrijs batch` runs each file
in a realm of its own inside one process. On 196 small files it took
9 ms, against 928 ms for one `ferrijs run` per file.

The standard library's module table is built once per process and
cloned into each realm, with its index keys shared rather than copied.
Rebuilding it cost every realm about 37,000 instructions, and each new
module about 2,700 more. A default realm now builds in 2,048,218
instructions against 2,085,720, with the run path unchanged.

## The test runner, 2026-12-26

Measured on an Apple Silicon Mac with 18 workers or one, release build, best of three
to five runs. A time is the difference between two sizes of a suite divided by the
difference in tests, so that starting up is no part of it. "Before" is `5b6b475`.
`crates/ferrijs-test/examples/bench.rs` has the workloads.

| Time per test | Before | After |
| --- | ---: | ---: |
| Empty tests of one file, 1 worker | 15.2 us | 12.7 us |
| Empty tests of one file, 18 workers | 5.1 us | 3.8 us |
| Tests with a fixture, 18 workers | 6.3 us | 5.2 us |
| Ten tests a file, with hooks and a helper, 18 workers | 11.1 us | 6.5 us |

A test without hooks is one job of its realm's loop. `testInfo` has its methods from one
prototype. Workers take from the queue without a lock: they spun on it for a sixth of
their time. Ids are hashed where the tests run, and not by the one task that collects
their results. The tree of tests is made only for a reporter that reads it.

## The engine as our own, 2026-12-27

Instructions retired per iteration on an Apple Silicon Mac, one thread, release build
with full LTO, best of three. "Before" is 0.14.0 on the published engine, "after" the
same workload on the patched one. Repeated runs differ by one or two percent.
Instructions are not time; what came of it in throughput is further down.

| Workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| Empty run | 5,909 | 5,966 | +1.0% |
| Empty VM job | 3,823 | 3,840 | +0.4% |
| Cached script, one number | 8,765 | 8,968 | +2.3% |
| Build the default realm | 1,708,626 | 1,269,903 | −25.7% |
| `JSON.parse`, 1,000 rows | 7,245,413 | 3,088,008 | −57.4% |
| `JSON.stringify`, 1,000 rows | 6,755,609 | 1,906,895 | −71.8% |
| JSON from Rust to a script | 3,129,659 | 1,294,247 | −58.6% |
| JSON from a script to Rust | 8,098,359 | 6,194,407 | −23.5% |
| 1,000 short-lived objects | 3,482,005 | 1,153,756 | −66.9% |
| 1,000 instances of a class | 3,168,081 | 1,854,776 | −41.5% |
| 1,000 awaits | 5,345,768 | 1,507,091 | −71.8% |
| 1,000 `then`s | 7,130,430 | 2,890,915 | −59.5% |
| 1,000 awaits in an `AsyncLocalStorage` | 9,115,942 | 2,320,987 | −74.5% |
| 20,000 calls | 9,754,677 | 7,971,991 | −18.3% |
| 2,000 closures | 4,992,605 | 2,868,012 | −42.6% |
| 50 `Response.json` round trips | 1,124,864 | 585,326 | −48.0% |
| 100 reads of a `ReadableStream` | 1,098,199 | 621,773 | −43.4% |
| 100 writes to a `WritableStream` | 877,606 | 456,598 | −48.0% |
| `structuredClone` of a `Map` of 100, ten times | 2,777,298 | 642,305 | −76.9% |
| `isDeepStrictEqual` of two such `Map`s, 20 times | 11,118,810 | 949,582 | −91.5% |
| 200 `EventEmitter`s, two events each | 4,398,874 | 3,126,449 | −28.9% |
| 500 small `Buffer`s | 3,030,422 | 2,329,793 | −23.1% |

Instructions per call of single built-ins, on the bare engines (stock quickjs-ng 0.19.0
and the patched one):

| Operation | Before | After | Change |
| --- | ---: | ---: | ---: |
| `regexp.test` | 4,701 | 2,334 | −50% |
| `match` with `g`, three matches | 15,935 | 11,169 | −30% |
| `split` and `join` of six parts | 9,320 | 7,005 | −25% |
| `map`, `filter` and `reduce` of eight | 24,196 | 16,075 | −34% |
| `[...array, 1]` of eight | 5,775 | 3,559 | −38% |
| `array.concat`, eight and eight | 10,458 | 6,381 | −39% |

What a realm costs to enter did not change. What changed is what scripts do inside:
objects are built along shapes that are known, an `await` and a promise that Rust
settles have no function objects, `JSON.parse` and `JSON.stringify` are the engine's
with their text written in one pass, a global that is put off costs its name alone, and
a `Map` or a `Set` is read from its records.

What a script pays to reach the host, per 1,000 calls and with the loop around them:

| Workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| `new` of a class of the host's | 3,025,421 | 1,678,970 | −44.5% |
| A method, one number | 1,108,522 | 539,397 | −51.3% |
| A getter that answers text | 1,602,405 | 1,094,143 | −31.7% |
| A method that takes text | 1,818,106 | 1,072,503 | −41.0% |
| An `async` method, awaited | 7,731,521 | 3,333,073 | −56.9% |
| A method that asks for its `CallSite` | 9,761,777 | 1,121,382 | −88.5% |

A run that calls a handler of a script's with a request object of the host's, reads two
of its fields and answers text takes 14,215 instructions, and took 31,461.

Against Node 27 (`27.0.0-alpha.0.5.0`) with `--jitless`, which is V8's interpreter: of 111
calls of the web and Node APIs 16 are slower here, and all of them together take 0.42 of
the time (geometric mean). Of 107 operations of the language 78 are slower, and together
they take 1.2 times as long. Of 69 larger pieces of work, such as a megabyte through a
codec, a cipher or a stream, about 20 are slower, and together they take 0.6 of the time;
the slowest is `String.prototype.normalize` of text that changes, at 2.6 times. Node's
compiler, which `--jitless` leaves out, makes hot loops faster than either.

Many realms at once, in scripts per second, best of three on the 18 cores of the same
Mac. Each script builds 50 rows, takes them through JSON, filters them and awaits 25
times; there are four realms a thread.

| Threads | Before | After |
| ---: | ---: | ---: |
| 1 | 39,484 | 76,350 |
| 2 | 73,189 | 137,014 |
| 6 | 206,971 | 391,555 |
| 12 | 359,408 | 643,350 |
| 18 | 511,574 | 885,582 |

A default realm takes 243 KB, and took 248 KB. The same scripts on a `VmCluster` of 12
threads, awaited from a Tokio runtime of 12, come to 442,161 a second for 1,000 realms
against 568,711 without one, and to 370,927 against 605,385 for 18: every answer wakes a
task of another runtime, and those wakeups take turns at one lock.

A run that waits until its realm is idle is told so by the realm's loop. With a timer of
5 ms left behind it took 7.7 ms a run when it asked between sleeps, and takes 6.8 ms.
