#!/bin/bash
# Runs the host (crates/halcyon-host) with the dashboard module. Registered in Envision as
# "Halcyon" by tools/install-envision-host-plugin.sh; also fine by hand once Monado is up.
# Arguments are passed through (e.g. --fake-bridge, --direct, --headless, --seconds N).
# The in-VR agent is Codex by default (`codex app-server`, uses the Codex ChatGPT login; PATH must
# have `codex`); `--agent claude` runs Claude Code instead, `--fake-agent` replays a recording.
# HALCYON_AGENT_RECORD=FILE records the agent process's raw output lines.
# Log: $XDG_RUNTIME_DIR/halcyon-host.log (appended). In a terminal it is shown there, too; elsewhere
# stderr is that file, which the host sees, so it does not open it a second time. Dev control: --dev, then target/host/release/halcyonctl.
ROOT="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
LOG="${XDG_RUNTIME_DIR:-/tmp}/halcyon-host.log"
BIN="$ROOT/target/host/release/halcyon-host"
say() {
    echo "$1" >> "$LOG"
    if [ -t 2 ]; then echo "$1" >&2; fi
}
if [ ! -x "$BIN" ]; then
    say "FATAL: halcyon-host is not built; run $ROOT/tools/build-host.sh"
    exit 1
fi
DASH="$ROOT/target/host/wasm32-unknown-unknown/release/halcyon_mod_dashboard.wasm"
if [ ! -f "$DASH" ]; then
    say "note: the dashboard module is not built, so there is no dock (run $ROOT/tools/build-host.sh)"
fi
AGENT="$ROOT/target/host/wasm32-unknown-unknown/release/halcyon_mod_agent.wasm"
if [ ! -f "$AGENT" ]; then
    say "note: the agent module is not built, so no transcript widget or bubbles (run $ROOT/tools/build-host.sh)"
fi
# Which OpenXR runtime, unless the caller said: the user's active one if that is Monado (one that
# Envision built is only found that way) or WiVRn, then the system's Monado. Else the OpenXR loader
# decides.
if [ -z "${XR_RUNTIME_JSON:-}" ]; then
    unset XR_RUNTIME_JSON
    ACTIVE="${XDG_CONFIG_HOME:-$HOME/.config}/openxr/1/active_runtime.json"
    if grep -qiE 'monado|wivrn' "$ACTIVE" 2>/dev/null; then
        export XR_RUNTIME_JSON="$ACTIVE"
    else
        for f in /usr/share/openxr/1/openxr_monado.json /usr/local/share/openxr/1/openxr_monado.json; do
            if [ -f "$f" ]; then
                export XR_RUNTIME_JSON="$f"
                break
            fi
        done
    fi
fi
if [ -t 2 ]; then
    exec "$BIN" "$@" < /dev/null
fi
exec "$BIN" "$@" < /dev/null >> "$LOG" 2>&1
