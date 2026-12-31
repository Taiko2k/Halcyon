#!/usr/bin/env bash
# Build halcyon-host, halcyonctl, the launcher, the KDE bridge and both WASM modules into target/host (run from anywhere).
# Speech backend: ROCm/HIP when ROCm is installed, else Vulkan. Override with
# HALCYON_VOICE_BACKEND=hip|vulkan|cpu. SteamVR (OpenVR) support is built in; --no-openvr leaves it
# out (Monado only). Extra arguments go to the host `cargo build`.
# It uses two cores fewer than there are; another number: CARGO_BUILD_JOBS=N.
# Halcyon runs from target/host, so a CARGO_TARGET_DIR set for other projects is not used; for test
# builds elsewhere there is HALCYON_TARGET_DIR.
set -euo pipefail
cd "$(dirname "$0")/.."

# KWin's permission check can't match such a path (tools/install-kde.sh): say so before the long build.
if [[ ":${XDG_CURRENT_DESKTOP:-}:" == *:KDE:* && "$PWD" =~ [^[:alnum:]/._+-] ]]; then
  echo "build-host: on KDE Plasma, the path of this folder can't have spaces or special characters: $PWD" >&2
  echo "Move or rename it, then run this again." >&2
  exit 1
fi

# Where ROCm is: /opt/rocm (AMD's packages, Arch) or /usr (Fedora, Debian). It needs the compiler
# and the libraries that whisper.cpp links.
rocm_lib() {
  local d
  for d in "$1/lib" "$1/lib64" "$1/lib/$(uname -m)-linux-gnu"; do
    [ -e "$d/$2" ] && return 0
  done
  return 1
}
rocm=""
find_rocm() {
  local r
  for r in "${ROCM_PATH:-}" /opt/rocm "$(hipconfig --rocmpath 2>/dev/null || true)" /usr; do
    if [ -n "$r" ] && [ -x "$r/bin/hipcc" ] && rocm_lib "$r" libamdhip64.so \
       && rocm_lib "$r" libhipblas.so && rocm_lib "$r" librocblas.so; then
      rocm="$r"
      return 0
    fi
  done
  return 1
}

backend="${HALCYON_VOICE_BACKEND:-}"
if [ -z "$backend" ]; then
  if find_rocm; then
    backend=hip
  else
    backend=vulkan
  fi
fi

# What every build needs, whichever the speech backend is.
missing=()
need() { command -v "$1" >/dev/null 2>&1 || missing+=("$2"); }
need cargo "Rust (rustup, or your distribution's package)"
need cmake "cmake"
need c++ "a C++ compiler (Arch: base-devel, Debian/Ubuntu: build-essential, Fedora: gcc-c++)"
need clang "clang and libclang (Arch: clang, Debian/Ubuntu: clang libclang-dev, Fedora: clang-devel)"
if command -v pkg-config >/dev/null 2>&1; then
  pkg-config --exists libpipewire-0.3 || missing+=("PipeWire headers (Arch: pipewire, Debian/Ubuntu: libpipewire-0.3-dev, Fedora: pipewire-devel)")
  pkg-config --exists xkbcommon || missing+=("xkbcommon headers (Arch: libxkbcommon, Debian/Ubuntu: libxkbcommon-dev, Fedora: libxkbcommon-devel)")
  pkg-config --exists "gtk4 >= 4.14" || missing+=("GTK 4.14 or newer, with headers (Arch: gtk4, Debian/Ubuntu: libgtk-4-dev, Fedora: gtk4-devel)")
else
  missing+=("pkg-config (Arch: pkgconf, Debian/Ubuntu: pkg-config, Fedora: pkgconf-pkg-config)")
fi
if command -v rustc >/dev/null 2>&1 && ! [ -d "$(rustc --print sysroot)/lib/rustlib/wasm32-unknown-unknown" ]; then
  missing+=("Rust's WASM target (rustup: rustup target add wasm32-unknown-unknown, Arch's own Rust: rust-wasm, Fedora's: rust-std-static-wasm32-unknown-unknown)")
fi
if [ ${#missing[@]} -gt 0 ]; then
  echo "build-host: the build needs:" >&2
  printf '  - %s\n' "${missing[@]}" >&2
  exit 1
fi

# shaderc-sys looks in /usr/lib64 only on x86-64, so on Fedora or openSUSE for ARM it misses the
# system shaderc and builds its own copy, which newer CMake refuses. Point it there.
if [ -z "${SHADERC_LIB_DIR:-}" ] && [ -e /usr/lib64/libshaderc_shared.so ]; then
  export SHADERC_LIB_DIR=/usr/lib64
fi

case "$backend" in
  hip)
    if [ -z "$rocm" ] && ! find_rocm; then
      echo "build-host: ROCm was not found (hipcc, hipblas and rocblas, with their development files)." >&2
      echo "Set ROCM_PATH to its folder, or use HALCYON_VOICE_BACKEND=vulkan." >&2
      exit 1
    fi
    # These go before the ones in .cargo/config.toml.
    export ROCM_PATH="$rocm" HIP_PATH="${HIP_PATH:-$rocm}" PATH="$rocm/bin:$PATH"
    features=(voice-hip)
    ;;
  vulkan)
    missing=()
    command -v glslc >/dev/null 2>&1 || missing+=("glslc (Arch: shaderc, Debian/Ubuntu: glslc, Fedora: glslc)")
    if ! { [ -f /usr/include/vulkan/vulkan.h ] || [ -f /usr/local/include/vulkan/vulkan.h ] \
           || pkg-config --exists vulkan 2>/dev/null; }; then
      missing+=("Vulkan headers (Arch: vulkan-headers, Debian/Ubuntu: libvulkan-dev, Fedora: vulkan-headers)")
    fi
    if [ ${#missing[@]} -gt 0 ]; then
      echo "build-host: the Vulkan speech backend needs:" >&2
      printf '  - %s\n' "${missing[@]}" >&2
      echo "Install them, or build CPU-only (slow dictation) with HALCYON_VOICE_BACKEND=cpu." >&2
      exit 1
    fi
    features=(voice-vulkan)
    ;;
  cpu)
    features=()
    ;;
  *)
    echo "build-host: HALCYON_VOICE_BACKEND must be hip, vulkan or cpu (got '$backend')" >&2
    exit 1
    ;;
esac

extra=()
openvr=1
for arg in "$@"; do
  case "$arg" in
    --no-openvr) openvr=0 ;;
    --openvr) ;; # the default now; kept so older instructions still work
    *) extra+=("$arg") ;;
  esac
done
[ "$openvr" = 1 ] && features+=(openvr)
flags=(--no-default-features)
if [ ${#features[@]} -gt 0 ]; then
  flags+=(--features "$(IFS=,; echo "${features[*]}")")
fi

echo "build-host: speech backend = $backend, OpenVR $([ "$openvr" = 1 ] && echo on || echo off)"
export CARGO_TARGET_DIR="${HALCYON_TARGET_DIR:-target/host}"
# The computer stays usable meanwhile: two cores are left free.
if [ -z "${CARGO_BUILD_JOBS:-}" ] && ! grep -qsE '^[[:space:]]*(build\.)?jobs[[:space:]]*=' "${CARGO_HOME:-$HOME/.cargo}"/config{.toml,}; then
  cores="$(nproc)"
  export CARGO_BUILD_JOBS=$((cores > 3 ? cores - 2 : 1))
fi
echo "build-host: ${CARGO_BUILD_JOBS:-your Cargo setting for} jobs at a time"
cargo build --release -p halcyon-host "${flags[@]}" "${extra[@]}"
cargo build --release -p halcyon-launcher
cargo build --release -p halcyon-kde --bin halcyon-kde-bridge
for m in dashboard agent; do
  cargo build --release --target wasm32-unknown-unknown \
    --manifest-path "crates/halcyon-host/modules/$m/Cargo.toml"
done
echo "build-host: done ($CARGO_TARGET_DIR/release/halcyon-host, backend $backend)"
