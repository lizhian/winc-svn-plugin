#!/usr/bin/env bash
# Runs a command in the build image with the oldest supported C library, matching Winc's Linux
# release. What links there needs no newer glibc than GLIBC_FLOOR; verify-linux-baseline.sh checks
# the packaged binary.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
# shellcheck source=linux-baseline.env
source "$here/linux-baseline.env"
image_name="BASELINE_IMAGE_$(uname -m)"
image="${!image_name:?no build image for $(uname -m)}"
# The toolchain installed on the runner is used as it is, mounted at the same paths.
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rustup_home="${RUSTUP_HOME:-$HOME/.rustup}"
mounts=(
  --volume "$root:$root"
  --volume "$cargo_home:$cargo_home"
  --volume "$rustup_home:$rustup_home"
  --workdir "$PWD"
  --user "$(id -u):$(id -g)"
)
passed=(--env HOME="$HOME" --env CARGO_HOME="$cargo_home" --env RUSTUP_HOME="$rustup_home")
for name in CARGO_INCREMENTAL CARGO_TARGET_DIR RUSTUP_TOOLCHAIN; do
  [[ -n "${!name+x}" ]] && passed+=(--env "$name")
done
if [[ -n "${WINC_BASELINE_BIN:-}" ]]; then
  mounts+=(--volume "$WINC_BASELINE_BIN:/opt/winc-bin:ro")
fi
exec docker run --rm "${mounts[@]}" "${passed[@]}" "$image" \
  bash -c 'PATH="/opt/winc-bin:$CARGO_HOME/bin:$PATH" exec "$@"' bash "$@"
