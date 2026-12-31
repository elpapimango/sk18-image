#!/bin/bash
# Builds the SK-18 SD card image (Buildroot, mainline U-Boot and Linux). Run it inside Linux (on Windows: in WSL).
#
#   tools/build/build.sh [--clean-kernel] [--clean-clients] [--clean-wifi] [--out DIR] [--buildroot DIR]
#                        [--dev-console --dev-root-hash-file FILE]
#
#   --clean-kernel    rebuild the kernel from scratch (after a change to a kernel patch or to linux.fragment)
#   --clean-clients   rebuild sk18-keys, sk18-link and sk18-splash (after a change under client/)
#   --clean-wifi      rebuild wpa_supplicant and hostapd (after a change to their options in the defconfig)
#   --out DIR         Buildroot output directory (default ~/sk18-build, or ~/sk18-build-dev with --dev-console)
#   --buildroot DIR   a Buildroot checkout (default ~/buildroot, at the commit in tools/build/BUILDROOT_COMMIT;
#                     tools/build/fetch-buildroot.sh puts it there)
#   --dev-console     a development image: login on the USB gadget's serial port (ttyGS0) and on the UART3 header,
#                     root with the password of FILE. GitHub releases never use this flag; the image says so in
#                     /etc/sk18-release (SK18_CONSOLE=dev). FILE holds a crypt hash (`openssl passwd -6`), keep it out
#                     of git (work/ is ignored).
#
# The first build needs network access (sources, the Rust crates). The image is DIR/images/sdcard.img; turn it into a file
# for balenaEtcher with tools/build/release.sh.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
out=""
buildroot="$HOME/buildroot"
targets=""
dev_console=0
dev_hash_file=""
while [ $# -gt 0 ]; do
	case "$1" in
		--clean-kernel) targets="$targets linux-dirclean" ;;
		--clean-clients) targets="$targets sk18-keys-dirclean sk18-splash-dirclean sk18-link-dirclean" ;;
		--clean-wifi) targets="$targets wpa_supplicant-dirclean hostapd-dirclean" ;;
		--out) out=$2; shift ;;
		--buildroot) buildroot=$2; shift ;;
		--dev-console) dev_console=1 ;;
		--dev-root-hash-file) dev_hash_file=$2; shift ;;
		-h|--help) sed -n '2,21p' "$0"; exit 0 ;;
		*) echo "unknown argument $1" >&2; exit 2 ;;
	esac
	shift
done

if [ "$dev_console" -eq 1 ]; then
	[ -n "$dev_hash_file" ] && [ -f "$dev_hash_file" ] || { echo "--dev-console needs --dev-root-hash-file FILE (a crypt hash)" >&2; exit 2; }
	dev_hash_file=$(cd "$(dirname "$dev_hash_file")" && pwd)/$(basename "$dev_hash_file")
	export SK18_DEV_CONSOLE=1 SK18_DEV_ROOT_HASH_FILE="$dev_hash_file"
	: "${out:=$HOME/sk18-build-dev}"
else
	: "${out:=$HOME/sk18-build}"
fi
mode=release
[ "$dev_console" -eq 1 ] && mode=dev
# Buildroot runs the post-build script (which sets the console) only when the rootfs is rebuilt, so one output
# directory must never mix the two modes.
mkdir -p "$out"
if [ -f "$out/.sk18-console" ] && [ "$(cat "$out/.sk18-console")" != "$mode" ]; then
	echo "$out was built as a $(cat "$out/.sk18-console") image; use another --out for a $mode image" >&2
	exit 2
fi
echo "$mode" > "$out/.sk18-console"

# Buildroot refuses a PATH with spaces; under WSL the Windows PATH is appended to it. Keep the entries without whitespace.
PATH=$(printf %s "$PATH" | tr : '
' | grep -v "[[:space:]]" | paste -sd:)
export PATH
export BR2_EXTERNAL="$repo/br2-external"
# What the image says about itself (/etc/sk18-release): the version of the client workspace, the commit it is built from.
SK18_IMAGE_VERSION=$(grep -m 1 '^version = ' "$repo/client/Cargo.toml" | cut -d'"' -f2)
SK18_IMAGE_COMMIT=$(git -C "$repo" describe --always --dirty 2>/dev/null || echo unknown)
export SK18_IMAGE_VERSION SK18_IMAGE_COMMIT
cd "$buildroot"
pinned=$(tr -d '[:space:]' < "$here/BUILDROOT_COMMIT")
[ "$(git rev-parse HEAD 2>/dev/null)" = "$pinned" ] || echo "warning: $buildroot is not at the pinned Buildroot commit $pinned (tools/build/fetch-buildroot.sh)" >&2
# Re-apply the defconfig when it is newer than the output's .config: otherwise a package added to the defconfig
# (hostapd, dnsmasq) is silently missing from an output directory that was configured before.
defconfig="$repo/br2-external/configs/waveshare_sk18_defconfig"
if [ ! -f "$out/.config" ] || [ "$defconfig" -nt "$out/.config" ]; then
	make O="$out" waveshare_sk18_defconfig
fi
rm -f "$out/build.status"
{
	# shellcheck disable=SC2086
	[ -z "$targets" ] || make O="$out" $targets
	make O="$out" -j"$(nproc)"
} 2>&1 | tee "$out/build.log" | tail -n 20
status=${PIPESTATUS[0]}
echo "exit=$status" > "$out/build.status"
date -Is >> "$out/build.status"
[ "$status" -eq 0 ] && ls -l "$out/images/sdcard.img"
exit "$status"
