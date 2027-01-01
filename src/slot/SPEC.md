# SPEC

## §G GOAL

`src/slot` — coordinate waiters: concurrency slots, fair order, start rate, memory reservations.

## §N NAV

rel|path|lens
up|.|-
up|src|the tool: congestion domains, gates, waiting, launch, CLI
self|src/slot|per-user lock dir, slots, FIFO, rate, spacing, memory reservations, nested held marker
sib|src/units|parse & render sizes, rates, percents, durations, temperatures, clock windows
sib|src/signal|`Signal` & `Source` traits, `Reading`, sampler w/ two-sample deltas, monotonic clock, fixture root
sib|src/sys|OS facade: ∀ syscalls, FFI, `sysinfo`, `rustix`, `libc`; only node allowed `unsafe`
sib|src/cpu|load, run queue, CPU idle, CPU pressure, steal
sib|src/mem|available memory, memory pressure & level, swap rate, dirty pages
sib|src/disk|free space & inodes on a path
sib|src/io|IO throughput, busy, latency, queue, pressure; path → device resolution
sib|src/net|interface rates, RTT probe
sib|src/limits|open files & processes vs system maximum
sib|src/power|thermal throttling, temperature, AC, battery, low power
sib|src/presence|user idle time, clock window
sib|src/gpu|GPU utilisation & free memory
sib|src/procs|process counts by name & by user
sib|src/cgroup|cgroup v2 detection, limits, throttling, pressure override
sib|src/gate|gate model, strict compare, AND evaluation, unsupported verdict, custom gates
sib|src/wait|poll loop: interval, backoff, timeout, settle, jitter, heartbeat
sib|src/launch|exec, no-cmd exit, govern, background priority, env cleanup
sib|src/remote|`--host` evaluation over ssh
sib|src/report|`status` human & JSON, verbose reasons, heartbeat text, colour
sib|src/profile|named switch sets from project & user files, lookup & trust rule
sib|src/advise|`advise` verb: how many jobs fit now, what limits them, what to do
sib|src/cli|clap verbs, flags, env defaults, exit codes, completions, man page

## §C CONSTRAINTS

- deps: `src/units`, `src/signal`, `src/sys` (`flock`). ⊥ daemon: state = files + flocks only.

## §I INTERFACES

- switches: `--slots N` · `--slot-key K` · `--fifo` · `--alone-passes` · `--rate N/D` · `--spacing D` (+ `--needs-mem` ledger for `src/mem`).
- dir: `$XDG_RUNTIME_DIR/cgmr` else `$TMPDIR/cgmr` else `/tmp/cgmr-<uid>`; mode 0700; per user.
- env marker: `CGMR_HELD_SLOTS` (keys held by ancestor cgmr).

## §V INVARIANTS

V1: lock dir per user, 0700; existing dir w/ other owner | wider mode → refuse → exit 69 w/ reason ∵ symlink & hijack.
V2: `--slots N --slot-key K` ⇔ < N live holders of K; holder = flock on `K.<i>` file, fd ⊥ close-on-exec ∴ cmd holds slot until exit; crash → kernel releases.
V3: `--slots` w/o `--slot-key` → key = cmd basename.
V4: `--fifo`: waiters take ticket (monotonic seq file under flock); only lowest live ticket may claim a free slot; dead ticket holders skipped.
V5: `--rate N/D`: ≤ N starts per window D for key (token bucket in file under flock).
V6: `--spacing D`: ≥ D between consecutive starts for key.
V7: reservation: `--needs-mem X` writes reservation file held by flock until cmd exits; total = Σ live reservations.
V8: nested: key ∈ `CGMR_HELD_SLOTS` → slot treated as held, ⊥ deadlock.
V9: slot checks run AFTER gates pass & settle, BEFORE jitter; full order → `src/wait:V9`.
V10: slot key = `src/units` `Name` (`src/units:V13`); cmd basename default sanitised to `Name` | refused ∴ ⊥ path escape from lock dir.
V11: tests: lock free after drop only once ∀ fd copies close; concurrent spawn in test process holds copies till exec ∴ test polls (bounded) for release, ⊥ asserts instant.
V12: `--alone-passes` + `--slots`: K has no live holder → slot steps run BEFORE the gates; else gates as usual.
V13: crew: `--govern` jobs of K each hold flock on `+gov.K+<pid>.<n>` (text `started stopped moved`, ns since epoch; 0 = running | never moved); dead file reaped, unparsable file ignored; a round reads & writes the crew under flock `+govlock.K` ∴ one job at a time. state = files + flocks (C).
V14: `Reservation::join(dir, name)`: shared flock on live `+mem.*` `name` (⊥ path); writer's lock shared; dead|missing → error; last holder's drop removes file ∴ outlives writer.

## §T TASKS

id|status|task|cites
T1|x|lock dir resolve & safety checks|V1
T2|x|slots via flock files, inherited fd|V2,V3
T3|x|FIFO tickets|V4
T4|x|token bucket rate|V5
T5|x|spacing|V6
T6|x|memory reservation ledger|V7
T7|x|nested held marker|V8
T8|x|ordering w/ gates, settle, jitter|V9
T9|x|slot key validation|V10
T10|x|alone-passes|V12
T11|x|crew files for `--govern` turns|V13
T12|x|join a reservation|V7,V14

## §B BUGS

id|date|cause|fix
B1|2026-10-15|tests asserted lock free right after drop; another test thread's spawn copies ∀ fds until exec ∴ flock lags ~1ms|V11
B2|2026-12-10|`live_holders` probe took flock & only closed fd; child forked meanwhile kept copy till exec ∴ `try_alone` claim found K held, asked gates (macOS CI red: `a_run_alone_with_its_key_starts_without_asking_the_host`)|probe `lock_is_free` unlocks (`LOCK_UN`) before close ∴ ⊥ fd copy holds it; V12
