#!/bin/sh
# Post-build: generate extlinux.conf and genimage.cfg for this build (one fresh PARTUUID each time).
# Arguments: $1 = TARGET_DIR (set by Buildroot). Environment: BR2_CONFIG, BINARIES_DIR, HOST_DIR,
# BR2_EXTERNAL_SK18_PATH.
set -eu

BOARD="${BR2_EXTERNAL_SK18_PATH}/board/waveshare/sk18"

# Programs sk18-link and sk18-wifi-mode run. An output directory with an old configuration can lack them, and the
# image then builds without complaint but cannot set up Wi-Fi (D-050).
for program in hostapd dnsmasq iw wpa_supplicant wpa_cli wpa_passphrase; do
	if [ ! -x "${TARGET_DIR}/usr/sbin/${program}" ] && [ ! -x "${TARGET_DIR}/usr/bin/${program}" ]; then
		echo "post-build: ${program} is missing from the image" >&2
		exit 1
	fi
done

# The wpa_supplicant package installs a sample configuration that joins any open network. The image has no Wi-Fi
# network: the file is written by the setup page or by tools/flash/provision-wifi.sh.
rm -f "${TARGET_DIR}/etc/wpa_supplicant.conf"

linux_image() {
	if grep -Eq '^BR2_LINUX_KERNEL_UIMAGE=y$' "${BR2_CONFIG}"; then
		echo "uImage"
	elif grep -Eq '^BR2_LINUX_KERNEL_IMAGE=y$' "${BR2_CONFIG}"; then
		echo "Image"
	elif grep -Eq '^BR2_LINUX_KERNEL_IMAGEGZ=y$' "${BR2_CONFIG}"; then
		echo "Image.gz"
	else
		echo "zImage"
	fi
}

PARTUUID="$("${HOST_DIR}/bin/uuidgen")"

install -d "${TARGET_DIR}/boot/extlinux/"

sed -e "s/%LINUXIMAGE%/$(linux_image)/g" \
	-e "s/%PARTUUID%/${PARTUUID}/g" \
	"${BOARD}/extlinux.conf" > "${TARGET_DIR}/boot/extlinux/extlinux.conf"

sed "s/%PARTUUID%/${PARTUUID}/g" "${BOARD}/genimage.cfg" > "${BINARIES_DIR}/genimage.cfg"

# Console mode: "release" (the default, and what GitHub releases are built with) or "dev" (build.sh --dev-console).
SK18_CONSOLE=release
if [ "${SK18_DEV_CONSOLE:-0}" = 1 ]; then SK18_CONSOLE=dev; fi

# Which image this is (also what `cat /etc/sk18-release` shows on the board). build.sh sets the variables.
cat > "${TARGET_DIR}/etc/sk18-release" <<RELEASE
SK18_IMAGE_VERSION=${SK18_IMAGE_VERSION:-dev}
SK18_IMAGE_COMMIT=${SK18_IMAGE_COMMIT:-unknown}
SK18_CONSOLE=${SK18_CONSOLE}
RELEASE

# Consoles. A release image has no login on the USB gadget's serial port (ttyGS0) or on the UART3 header, and root
# has no password that works (locked). An older build may have left a getty on ttyGS1: it must go in every image.
# Only a dev build (tools/build/build.sh --dev-console --dev-root-hash-file FILE) keeps the consoles, with a root
# password hash read from FILE, which is kept outside git.
sed -i '/^ttyGS1::/d' "${TARGET_DIR}/etc/inittab"
sed -i '/^ttyGS0::/d' "${TARGET_DIR}/etc/inittab"
if [ "${SK18_CONSOLE}" = dev ]; then
	hashfile="${SK18_DEV_ROOT_HASH_FILE:-}"
	if [ -z "${hashfile}" ] || [ ! -f "${hashfile}" ]; then
		echo "post-build: dev console needs SK18_DEV_ROOT_HASH_FILE pointing at a crypt hash file" >&2
		exit 1
	fi
	hash=$(head -n 1 "${hashfile}")
	case "${hash}" in
		'$'*) ;;
		*) echo "post-build: the dev root hash must be a crypt hash starting with \$" >&2; exit 1 ;;
	esac
	sed -i "s|^root:[^:]*:|root:${hash}:|" "${TARGET_DIR}/etc/shadow"
	echo 'ttyGS0::respawn:/sbin/getty -L ttyGS0 115200 vt100 # USB gadget console (dev build)' >> "${TARGET_DIR}/etc/inittab"
	echo "post-build: DEV console image, root has a password from ${hashfile}" >&2
else
	sed -i '/^ttyS3::/d' "${TARGET_DIR}/etc/inittab"
	sed -i 's|^root:[^:]*:|root:!:|' "${TARGET_DIR}/etc/shadow"
fi
