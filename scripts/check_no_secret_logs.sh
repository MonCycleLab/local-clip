#!/usr/bin/env bash
# docs/06-protocol-spec.md: the group code and the group fingerprint (gfp)
# never go into logs (users paste logs into public issues). This scans the
# log calls of every host (Kotlin, Swift, Rust tracing) for an interpolated
# group code / fingerprint and fails on any hit.
#
#   check_no_secret_logs.sh              # scan the repository
#   check_no_secret_logs.sh --self-test  # prove the patterns catch known-bad lines
#
# Single-line check: a log call and the interpolation on the same line.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

SECRET='(group_?[Cc]ode|groupCode|code|gfp|group_?fp|groupFp|[Ff]ingerprint|psk|Psk)'
# Kotlin: Log.x / println / Timber with "$x" or "${x...}".
KT="(Log\.[vdiwe]|println|Timber\.[a-z]+)\(.*\\$\{?[A-Za-z_.]*${SECRET}"
# Swift: print / NSLog / os_log / Logger calls with "\(x...)".
SW="(print|NSLog|os_log|debugPrint|logger\.[a-z]+|log\.[a-z]+)\(.*\\\\\([A-Za-z_.]*${SECRET}"
# Rust tracing: a field or format argument named after a secret.
RS="(trace|debug|info|warn|error)!\((.*([%?{]|, *))?[A-Za-z_.]*${SECRET}( *[,)}=:]|$)"

scan() { # <regex> <files...>
  local re="$1"; shift
  [ "$#" -gt 0 ] || return 0
  grep -nHE "$re" "$@" || true
}

if [ "${1:-}" = "--self-test" ]; then
  tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
  cat > "$tmp/bad.kt" <<'K'
Log.i(TAG, "ready device=$deviceName id=$deviceId code=$groupCode")
Log.d(TAG, "fp=${state.groupFingerprint.take(4)}")
println("joined $code")
K
  cat > "$tmp/ok.kt" <<'K'
Log.i(TAG, "ready device=$deviceName id=$deviceId")
Log.w(TAG, "couldn't read the group code")
K
  cat > "$tmp/bad.swift" <<'S'
print("code \(groupCode)")
logger.info("gfp \(fingerprint.prefix(4))")
S
  cat > "$tmp/ok.swift" <<'S'
print("started \(deviceId)")
S
  cat > "$tmp/bad.rs" <<'R'
info!(%group_code, "joined");
debug!(gfp = %fp, "advertising");
warn!("code {code}");
R
  cat > "$tmp/ok.rs" <<'R'
warn!(error = %e, "couldn't copy the group code");
debug!(err, "dns_sd: resolve failed to start");
R
  bad=$( { scan "$KT" "$tmp/bad.kt"; scan "$SW" "$tmp/bad.swift"; scan "$RS" "$tmp/bad.rs"; } | wc -l | tr -d ' ')
  ok=$( { scan "$KT" "$tmp/ok.kt"; scan "$SW" "$tmp/ok.swift"; scan "$RS" "$tmp/ok.rs"; } | wc -l | tr -d ' ')
  echo "[secret-logs] self-test: $bad/8 bad lines caught, $ok false positives"
  [ "$bad" -eq 8 ] && [ "$ok" -eq 0 ] || exit 1
  exit 0
fi

cd "$ROOT"
hits=$(
  {
    scan "$KT" $(git ls-files 'mobile-android/*.kt' 'scripts/probes/*.kt')
    scan "$SW" $(git ls-files '*.swift')
    scan "$RS" $(git ls-files 'core/*.rs' 'desktop/*.rs' 'desktop-windows/*.rs' 'scripts/probes/*.rs')
  }
)
if [ -n "$hits" ]; then
  echo "[secret-logs] group code / fingerprint in a log call:"
  echo "$hits"
  exit 1
fi
echo "[secret-logs] PASS — no log call interpolates the group code or fingerprint"
