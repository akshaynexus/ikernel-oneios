#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Stage unchanged open-source guest/GPU components from the exact upstream base.
set -eu
if [ "$#" -ne 1 ]; then
  echo "usage: $0 iDroid-2340844.apk" >&2
  exit 2
fi
APK=$(realpath "$1")
cd "$(dirname "$0")/.."
printf '%s  %s\n' 5dadc2d6b0c349d331c43925cf080f2e025803fce13ae0d87dfa0e004772c2ef "$APK" | sha256sum --check -
D=$(mktemp -d)
trap 'rm -rf "$D"' EXIT
unzip -oq "$APK" 'assets/gpu*/*' 'assets/camera/*' 'assets/audio/*' 'assets/clip/*' 'assets/daemons/*' 'assets/NOTICES.txt' \
  'lib/arm64-v8a/libgpuhost.so' 'lib/arm64-v8a/libreims_vgpu*.so' 'lib/arm64-v8a/lib*hook*.so' \
  'lib/arm64-v8a/libidroid_vulkan.so' 'lib/arm64-v8a/libvulkan_freedreno.so' -d "$D"
mkdir -p build/gpu/host/bin build/gpu/host/lib build/gpu/bundle build/gpu/bundle-watch \
  build/gpu/bundle-mac build/gpu/driver build/camera build/guest-audio build/guest-installer/clip build/guest-dns
L="$D/lib/arm64-v8a"
cp "$L/libgpuhost.so" build/gpu/host/bin/gpu-host
cp "$L/libreims_vgpu.so" build/gpu/host/lib/
cp "$L/libreims_vgpu_compile.so" build/gpu/host/bin/reims-vgpu-compile
cp "$L"/lib*hook*.so "$L/libidroid_vulkan.so" "$L/libvulkan_freedreno.so" build/gpu/driver/
sed -n '/^== Mesa /,$p' "$D/assets/NOTICES.txt" > build/gpu/driver/LICENSES.txt
test -s build/gpu/driver/LICENSES.txt
cp -R "$D/assets/gpu/reims-graphics.bundle" build/gpu/bundle/
cp -R "$D/assets/gpu-watch/reims-graphics.bundle" build/gpu/bundle-watch/
cp -R "$D/assets/gpu-mac/reims-graphics.bundle" build/gpu/bundle-mac/
cp "$D/assets/camera/ISP.mediacapture" build/camera/
cp -R "$D/assets/audio/iDroidAudio.driver" build/guest-audio/
cp "$D/assets/daemons/idroid-installd" build/guest-installer/
cp "$D/assets/daemons/idroid-dns" build/guest-dns/
cp -R "$D/assets/clip/Payload" build/guest-installer/clip/
