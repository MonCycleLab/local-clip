#!/usr/bin/env bash
# docs/06-protocol-spec.md: the group code and the group fingerprint (gfp)
# never go into logs (users paste logs into public issues), and neither does
# clipboard content (text, image data, received items, payloads, event JSON
# that carries them). This scans the log calls of every host (Kotlin, Swift,
# Rust tracing) for such an interpolation and fails on any hit. Sizes and
# counts of content (`.length`, `.size`, `.len()`, `.count`) are fine.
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

# Clipboard content: a variable or field named like content, not followed
# by a size or count. Perl regexes (lookahead; BSD grep has no -P).
# Field names (`text = ...`) are judged by their value; in Rust `bytes` is
# the usual name of a byte count, so it isn't content there.
CONTENT='(?:text|texts|data|png|bytes|rgba|pixels|item|items|payload|clip|clips|content|json|image|body|plain|string)'
CONTENT_RS='(?:text|texts|data|png|rgba|pixels|item|items|payload|clip|clips|content|json|image|body|plain|string)'
SIZE='(?!\.(?:length|size|len\(\)|count|isEmpty|is_empty\(\)|byteCount|width|height|kind|javaClass|description))(?! *=[^=])'
KT_C="(?:Log\.[vdiwe]|println|Timber\.[a-z]+)\(.*\\$\{?(?:[A-Za-z_]+\.)*${CONTENT}\b${SIZE}"
SW_C="(?:print|NSLog|os_log|debugPrint|logger\.[a-z]+|log\.[a-z]+)\(.*\\\\\((?:[A-Za-z_]+\.)*${CONTENT}\b${SIZE}"
RS_C="\b(?:trace|debug|info|warn|error|eprintln)!\((?:.*?(?:[%?]|\{|, *))(?:[A-Za-z_]+\.)*${CONTENT_RS}\b${SIZE}(?: *[,)}:]|$)"

scan() { # <regex> <files...>
  local re="$1"; shift
  [ "$#" -gt 0 ] || return 0
  grep -nHE "$re" "$@" || true
}

scan_p() { # <perl regex> <files...>
  local re="$1"; shift
  [ "$#" -gt 0 ] || return 0
  RE="$re" perl -ne 'print "$ARGV:$.:$_" if /$ENV{RE}/; close ARGV if eof' "$@" || true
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
  cat > "$tmp/bad_content.kt" <<'K'
Log.w(TAG, "bad event json: $json")
Log.i(TAG, "received item=$item")
Log.d(TAG, "clip ${ev.clip}")
Log.i(TAG, "text=${text.take(20)}")
K
  cat > "$tmp/ok_content.kt" <<'K'
Log.i(TAG, "received ${text.length} chars from $fromName")
Log.d(TAG, "image ${png.size} bytes hash=$contentHash")
Log.w(TAG, "image read failed: ${t.javaClass.simpleName}")
K
  cat > "$tmp/bad_content.swift" <<'S'
print("got \(text)")
logger.debug("payload \(event.payload)")
S
  cat > "$tmp/ok_content.swift" <<'S'
print("got \(text.count) chars")
S
  cat > "$tmp/bad_content.rs" <<'R'
debug!("sending {text}");
info!(?payload, "received");
warn!("clip {:?}", clip);
trace!(json = %json, "event");
R
  cat > "$tmp/ok_content.rs" <<'R'
debug!(bytes = data.len(), "image read");
info!(len = text.len(), from = %from, "text received");
warn!("couldn't read the clipboard text");
R
  bad=$( { scan "$KT" "$tmp/bad.kt"; scan "$SW" "$tmp/bad.swift"; scan "$RS" "$tmp/bad.rs"; } | wc -l | tr -d ' ')
  ok=$( { scan "$KT" "$tmp/ok.kt"; scan "$SW" "$tmp/ok.swift"; scan "$RS" "$tmp/ok.rs"; } | wc -l | tr -d ' ')
  cbad=$( { scan_p "$KT_C" "$tmp/bad_content.kt"; scan_p "$SW_C" "$tmp/bad_content.swift"; scan_p "$RS_C" "$tmp/bad_content.rs"; } | wc -l | tr -d ' ')
  cok=$( { scan_p "$KT_C" "$tmp/ok_content.kt"; scan_p "$SW_C" "$tmp/ok_content.swift"; scan_p "$RS_C" "$tmp/ok_content.rs"; } | wc -l | tr -d ' ')
  echo "[secret-logs] self-test: $bad/8 bad lines caught, $ok false positives"
  echo "[secret-logs] self-test (clipboard content): $cbad/10 bad lines caught, $cok false positives"
  [ "$bad" -eq 8 ] && [ "$ok" -eq 0 ] && [ "$cbad" -eq 10 ] && [ "$cok" -eq 0 ] || exit 1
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
content_hits=$(
  {
    scan_p "$KT_C" $(git ls-files 'mobile-android/*.kt' 'scripts/probes/*.kt')
    scan_p "$SW_C" $(git ls-files '*.swift')
    scan_p "$RS_C" $(git ls-files 'core/*.rs' 'desktop/*.rs' 'desktop-windows/*.rs' 'scripts/probes/*.rs')
  }
)
if [ -n "$hits" ]; then
  echo "[secret-logs] group code / fingerprint in a log call:"
  echo "$hits"
fi
if [ -n "$content_hits" ]; then
  echo "[secret-logs] clipboard content in a log call:"
  echo "$content_hits"
fi
[ -z "$hits" ] && [ -z "$content_hits" ] || exit 1
echo "[secret-logs] PASS — no log call interpolates the group code, fingerprint or clipboard content"
