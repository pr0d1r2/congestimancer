#!/usr/bin/env bash
#
# bench self-test (nix:V25): the RSS sampling cannot silently pass.
#
#   nix/guard/bench-test.sh
#
# The bench reads peak RSS with `ps -o rss=` (on Darwin /bin/ps, since the
# Nix procps inside `nix develop` cannot read rss and answers with its
# keyword list instead of a number). These cases plant a stub ps and a
# stub cgmr; the bench samples with $BENCH_PS, set to the stub ps, since
# the PATH stub alone cannot reach past the bench's Darwin /bin/ps
# override. The stub cgmr passes the cold start at once and times out of
# its wait, so the whole bench runs in well under a second:
#
#   garbage ps output  -> bench FAILS, naming the unreadable reading
#   ps prints nothing  -> bench FAILS: no sample was taken
#   ps prints a number -> bench passes and reports that peak
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
bench=$root/guard/bench.sh

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin"

# cgmr stub: `check --load 1` passes at once; a waiting run times out (124)
# after a moment, giving the RSS loop a few samples.
cat >"$scratch/bin/cgmr" <<'EOF'
#!/usr/bin/env bash
if [ "$1" = check ]; then exit 0; fi
sleep 0.4
exit 124
EOF
chmod +x "$scratch/bin/cgmr"

# ps stub: answers every `ps -o rss=` with $BENCH_TEST_PS_OUTPUT.
cat >"$scratch/bin/ps" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$BENCH_TEST_PS_OUTPUT"
EOF
chmod +x "$scratch/bin/ps"

# The bench samples with $BENCH_PS; point it at the stub. On Darwin the
# bench would otherwise take /bin/ps, which reads the stub cgmr's real RSS
# and lets the bench pass with no stub ps involved (nix:B4).
BENCH_PS=$scratch/bin/ps

bench_out=
bench_status=0
run_bench() { # $1: the ps reading; sets bench_out and bench_status
  bench_out=$(PATH="$scratch/bin:$PATH" BENCH_PS="$BENCH_PS" \
    BENCH_TEST_PS_OUTPUT=$1 bash "$bench" "$scratch/bin/cgmr" 2>&1) &&
    bench_status=0 || bench_status=$?
}

fail() {
  echo "bench-test: $1" >&2
  exit 1
}

# A ps that cannot read RSS (Nix procps on macOS) must fail the bench.
run_bench 'ps: rss: requires entitlement %cpu%memacflagacflg'
if [ "$bench_status" -eq 0 ]; then
  fail "bench passed although ps reported no RSS: $bench_out"
fi
grep -q 'could not read RSS' <<<"$bench_out" ||
  fail "bench failed without naming the unreadable RSS reading: $bench_out"
echo 'bench-test: garbage ps output fails the bench'

# A ps that prints nothing while the process lives took no sample.
run_bench ''
if [ "$bench_status" -eq 0 ]; then
  fail "bench passed without a single RSS sample: $bench_out"
fi
echo 'bench-test: missing rss reading fails the bench'

# A numeric reading passes, and its peak is what the bench reports.
run_bench '4242'
if [ "$bench_status" -ne 0 ]; then
  fail "bench failed on a numeric rss reading: $bench_out"
fi
grep -q 'peak RSS 4242KiB' <<<"$bench_out" ||
  fail "bench did not report the sampled peak: $bench_out"
echo 'bench-test: numeric rss reading passes the bench'
