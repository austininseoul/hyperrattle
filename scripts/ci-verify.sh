#!/usr/bin/env bash
# Every check CI requires, in order. A step that cannot run is never counted as passed.
set -euo pipefail
unset CDPATH

# readlink: the script may be started through a symlink outside the repository.
ROOT=$(cd -- "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/.." && pwd)

NAMES=(
  "crate list"
  "rattle_to_rust is current"
  "proofs (strict engine)"
  "AnTT proofs"
  "cargo fmt"
  "cargo clippy"
  "cargo test"
  "wasm build"
  "web-studio build"
  "hyperframes-sdk test"
  "e2e smoke"
)
TOTAL=${#NAMES[@]}
TAIL_LINES=40

usage() {
  cat <<EOF
Usage: scripts/ci-verify.sh [options]

  --list           print the steps
  --only N[,N...]  run only these steps
  --from N         run step N and all later steps
  --keep-going     run every selected step, fail at the end (default: stop at the first failure)
  --dry-run        print the commands and check that tools and paths exist; run no step
  --allow-missing  report an absent web-studio or packages/hyperframes-sdk as MISSING, not FAIL;
                   the result is then INCOMPLETE with exit code 0
  --help           this text

Step 4 runs only when RATTLE_UPSTREAM is set.
The result is also INCOMPLETE when every selected step was skipped or missing.
Exit code: 0 no failure, 1 a step failed, 2 bad arguments.
EOF
}

bad_args() {
  printf 'ci-verify: %s\n' "$1" >&2
  usage >&2
  exit 2
}

list_steps() {
  local i
  for ((i = 0; i < TOTAL; i++)); do
    printf '%2d  %s\n' "$((i + 1))" "${NAMES[i]}"
  done
}

is_step() {
  [[ $1 =~ ^[0-9]{1,2}$ ]] && ((10#$1 >= 1 && 10#$1 <= TOTAL))
}

keep_going=0
dry_run=0
allow_missing=0
only=""
from=1
while (($#)); do
  case $1 in
    --help) usage; exit 0 ;;
    --list) list_steps; exit 0 ;;
    --keep-going) keep_going=1 ;;
    --dry-run) dry_run=1 ;;
    --allow-missing) allow_missing=1 ;;
    --only)
      (($# >= 2)) || bad_args "--only needs step numbers"
      [[ $2 =~ ^[0-9]+(,[0-9]+)*$ ]] || bad_args "bad --only value: '$2'"
      IFS=, read -r -a wanted <<<"$2"
      for n in "${wanted[@]}"; do
        is_step "$n" || bad_args "no such step: $n"
        only+=",$((10#$n)),"
      done
      shift
      ;;
    --from)
      (($# >= 2)) || bad_args "--from needs a step number"
      is_step "$2" || bad_args "bad --from value: '$2'"
      from=$((10#$2))
      shift
      ;;
    *) bad_args "unknown argument: '$1'" ;;
  esac
  shift
done

selected=()
for ((n = from; n <= TOTAL; n++)); do
  if [[ -z $only || $only == *",$n,"* ]]; then selected+=("$n"); fi
done
((${#selected[@]})) || bad_args "--only and --from select no step"

# --- helpers used inside a step; each step runs in its own subshell ---

# A step that does not fail can still report SKIP or MISSING through this file.
mark() {
  printf '%s\n%s\n' "$1" "$2" >"$MARK"
}

# A dry run records a problem and continues, so that it can report all of them.
problem() {
  printf 'error: %s\n' "$1"
  printf '%s\n' "$1" >>"$PROBLEMS"
  if ((!dry_run)); then exit 1; fi
}

need_tool() {
  command -v "$1" >/dev/null 2>&1 || problem "tool not found: $1"
}

need_file() {
  [[ -f $1 ]] || problem "file not found: $1"
}

# run DIR COMMAND...
run() {
  local dir=$1
  shift
  printf '  $ (cd %q &&' "$dir"
  printf ' %q' "$@"
  printf ')\n'
  if ((!dry_run)); then (cd -- "$dir" && "$@"); fi
}

# Component that another track delivers. Returns 1 when it is absent.
component() {
  if [[ -d $ROOT/$1 ]]; then return 0; fi
  if ((allow_missing)); then
    mark MISSING "$1 is not in this checkout"
  else
    problem "$1 is not in this checkout (--allow-missing reports it as MISSING)"
  fi
  return 1
}

# package_has PACKAGE_JSON script NAME | package_has PACKAGE_JSON deps
package_has() {
  node -e '
    const [file, kind, name] = process.argv.slice(1);
    const p = JSON.parse(require("fs").readFileSync(file, "utf8"));
    const found = kind === "script"
      ? Boolean(p.scripts?.[name])
      : Object.keys({ ...p.dependencies, ...p.devDependencies, ...p.optionalDependencies }).length > 0;
    process.exit(found ? 0 : 3);
  ' "$@"
}

# js_package DIR SCRIPT: locked install, then the package script.
js_package() {
  local dir=$ROOT/$1 script=$2 pm="" rc
  local -a install
  need_file "$dir/package.json"
  need_tool node
  if [[ ! -f $dir/package.json ]] || ! command -v node >/dev/null 2>&1; then return 0; fi

  if [[ -f $dir/bun.lock || -f $dir/bun.lockb ]]; then
    pm=bun install=(bun install --frozen-lockfile)
  elif [[ -f $dir/pnpm-lock.yaml ]]; then
    pm=pnpm install=(pnpm install --frozen-lockfile)
  elif [[ -f $dir/package-lock.json ]]; then
    pm=npm install=(npm ci)
  else
    rc=0
    package_has "$dir/package.json" deps || rc=$?
    case $rc in
      0) problem "$1 has dependencies but no lockfile (bun.lock, pnpm-lock.yaml or package-lock.json)" ;;
      3) pm=npm install=() ;;
      *) problem "cannot read $1/package.json" ;;
    esac
    if [[ -z $pm ]]; then return 0; fi
  fi
  need_tool "$pm"

  rc=0
  package_has "$dir/package.json" script "$script" || rc=$?
  case $rc in
    0) ;;
    3) problem "$1/package.json has no '$script' script" ;;
    *) problem "cannot read $1/package.json" ;;
  esac

  if ((${#install[@]})); then run "$dir" "${install[@]}"; fi
  run "$dir" "$pm" run "$script"
}

# --- steps ---

step_1() {
  need_tool python3
  need_file "$ROOT/tools/check_crates.py"
  run "$ROOT" python3 tools/check_crates.py
}

step_2() {
  need_tool python3
  need_file "$ROOT/tools/rattle_to_rust.py"
  run "$ROOT" python3 tools/rattle_to_rust.py --check
}

step_3() {
  need_tool python3
  need_file "$ROOT/tools/check_proofs.py"
  run "$ROOT" python3 tools/check_proofs.py --strict-engine
}

step_4() {
  if [[ -z ${RATTLE_UPSTREAM:-} ]]; then
    mark SKIP "RATTLE_UPSTREAM is not set; the AnTT kernel did not check the proofs"
    return 0
  fi
  need_file "$ROOT/tools/verify-antt.sh"
  [[ -d $RATTLE_UPSTREAM ]] || problem "RATTLE_UPSTREAM is not a directory: $RATTLE_UPSTREAM"
  # A relative RATTLE_UPSTREAM is relative to the caller's folder, not to the repository.
  run "$PWD" "$ROOT/tools/verify-antt.sh"
}

# hyperframes-wasm is excluded from the workspace, so --all does not reach it.
step_5() {
  need_tool cargo
  need_tool cargo-fmt
  need_file "$ROOT/hyperframes-wasm/Cargo.toml"
  # Both run, so that one log shows every unformatted file.
  local rc=0
  run "$ROOT" cargo fmt --all --check || rc=$?
  run "$ROOT" cargo fmt --manifest-path hyperframes-wasm/Cargo.toml --check || rc=$?
  return "$rc"
}

step_6() {
  need_tool cargo
  need_tool cargo-clippy
  run "$ROOT" cargo clippy --workspace --all-targets -- -D warnings
}

step_7() {
  need_tool cargo
  run "$ROOT" cargo test --workspace
}

step_8() {
  local target=wasm32-unknown-unknown libdir=""
  need_tool cargo
  need_tool rustc
  need_file "$ROOT/hyperframes-wasm/Cargo.toml"
  if command -v rustc >/dev/null 2>&1; then
    libdir=$(cd -- "$ROOT" && rustc --print target-libdir --target "$target") || libdir=""
    if [[ ! -d $libdir ]]; then
      if command -v rustup >/dev/null 2>&1; then
        run "$ROOT" rustup target add "$target"
      else
        problem "Rust target $target is not installed and rustup is not available"
      fi
    fi
  fi
  run "$ROOT" cargo build --manifest-path hyperframes-wasm/Cargo.toml --target "$target" --release
}

step_9() {
  component web-studio || return 0
  js_package web-studio build
}

step_10() {
  component packages/hyperframes-sdk || return 0
  js_package packages/hyperframes-sdk test
}

# True when a browser folder that "playwright install chromium" would fill does not exist.
chromium_missing() {
  local plan dir
  plan=$(cd -- "$ROOT/e2e" && npx --no-install playwright install --dry-run chromium) || return 0
  [[ $plan == *"Install location:"* ]] || return 0
  while IFS= read -r dir; do
    [[ -d $dir ]] || return 0
  done < <(sed -n 's/^ *Install location: *//p' <<<"$plan")
  return 1
}

step_11() {
  local e2e=$ROOT/e2e file
  need_tool node
  need_tool npm
  need_tool npx
  for file in package.json package-lock.json selftest.mjs run.mjs; do
    need_file "$e2e/$file"
  done
  run "$e2e" npm ci
  if ((dry_run)); then
    printf '  # only if a Chromium folder is missing:\n'
    run "$e2e" npx playwright install chromium
  elif chromium_missing; then
    run "$e2e" npx playwright install chromium
  fi
  run "$e2e" npm run selftest
  # The selftest uses a reference double; only "npm test" needs the real studio.
  component web-studio || return 0
  run "$e2e" npm test
}

# --- driver ---

LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/ci-verify.XXXXXX")
if ((dry_run)); then
  trap 'rm -rf -- "$LOG_DIR"' EXIT
else
  printf 'logs: %s\n' "$LOG_DIR"
fi

now_ms() {
  date +%s%3N
}

status=()
seconds=()
reason=()
failed=0
missing=0
skipped=0
for n in "${selected[@]}"; do
  status[n]="NOT RUN"
  seconds[n]="-"
  reason[n]=""
done

for n in "${selected[@]}"; do
  name=${NAMES[n - 1]}
  printf '==> [%d/%d] %s\n' "$n" "$TOTAL" "$name"
  MARK=$LOG_DIR/$n.mark
  PROBLEMS=$LOG_DIR/$n.problems
  log=$LOG_DIR/$n.log
  start=$(now_ms)
  # Not in an "if" or "||": that would switch off errexit inside the step.
  set +e
  if ((dry_run)); then
    (
      set -e
      "step_$n"
      [[ ! -s $PROBLEMS ]]
    )
  else
    (
      set -e
      "step_$n"
    ) >"$log" 2>&1 </dev/null
  fi
  rc=$?
  set -e
  ms=$(($(now_ms) - start))
  seconds[n]=$(printf '%d.%01ds' $((ms / 1000)) $((ms % 1000 / 100)))

  if ((rc != 0)); then
    status[n]=FAIL
    failed=$((failed + 1))
    reason[n]="exit $rc"
    if [[ -s $PROBLEMS ]]; then reason[n]=$(head -n 1 "$PROBLEMS"); fi
    printf 'FAIL step %d (%s): %s\n' "$n" "$name" "${reason[n]}"
    if ((!dry_run)); then
      printf -- '---- last %d lines of %s\n' "$TAIL_LINES" "$log"
      tail -n "$TAIL_LINES" -- "$log"
      printf -- '----\n'
      if ((!keep_going)); then break; fi
    fi
  elif [[ -f $MARK ]]; then
    { read -r verdict && read -r why; } <"$MARK"
    status[n]=$verdict
    reason[n]=$why
    if [[ $verdict == MISSING ]]; then missing=$((missing + 1)); else skipped=$((skipped + 1)); fi
    printf '%s: %s\n' "$verdict" "$why"
  else
    status[n]=PASS
    if ((dry_run)); then status[n]=READY; fi
  fi
done

printf '\n%-3s %-27s %-8s %9s  %s\n' "#" STEP STATUS TIME REASON
for n in "${selected[@]}"; do
  printf '%-3d %-27s %-8s %9s  %s\n' "$n" "${NAMES[n - 1]}" "${status[n]}" "${seconds[n]}" "${reason[n]}"
done

scope="${#selected[@]} of $TOTAL steps selected"
counts="$failed failed, $missing missing, $skipped skipped"
if ((failed)); then
  result=FAIL
elif ((missing || skipped == ${#selected[@]})); then
  result=INCOMPLETE
elif ((dry_run)); then
  result=READY
else
  result=PASS
fi
if ((dry_run)); then result="DRY RUN $result (no step was run)"; fi
printf '\nRESULT: %s - %s; %s\n' "$result" "$scope" "$counts"
((failed == 0))
