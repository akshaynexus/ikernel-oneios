# Galaxy S24 Ultra phone profile experiment

The phone profile selects Apple's iPhone 17 Pro Max restore image
(`iPhone18,2`, V54AP), iOS 27.2.1 (24B156). The firmware metadata matches Apple's
IPSW ZIP directory. The phone installation has a separate directory so it
does not overwrite the stock iPhone 14 data. Use in-app setup.

The display defaults to 440 points at 3× (1320×2868). Android scales the
guest frame to fit the screen; this is not native S24 Ultra scanout. The
firmware is fetched from Apple, not shipped with the project.

Not phone-tested. Sharing a build number does not establish compatibility
with the iPhone 14 shared-cache patches, device services, or graphics path.

## Linux APK packaging

On Linux, the experimental APK can use the unchanged guest and GPU binaries
from the exact upstream base (tiann/iDroid commit
`bb5e85dde574eee6d9bfb25d044f6c4ae754efa7`). The corresponding source is in that
commit's `guest/`, `gpu/`, and `scripts/`, including the GPU source pins and
patches in `gpu/sources.lock` and `gpu/patches/`. The bytes are from GitHub
Actions artifact `16618192916` of the already-completed upstream run
`48977300467`; no workflow is needed to build this fork APK.

Download the existing upstream archive and extract `iDroid-bb5e85d.apk`. Run
`scripts/stage-upstream-apk-deps.sh PATH_TO_APK` to checksum it and stage only
the required libraries, guest assets, and driver license notices. Run
`scripts/build.sh` and then `scripts/build-apk.sh` locally. The kernel, Java
app, firmware-prep tool, side-by-side package identity, and APK signature are
built locally. No upstream app code or signing key is copied from the binary.

On the first S24 test, the guest reached SpringBoard but its hardware
camera-indicator layer failed to initialize. The next build selects Core
Animation's non-Medina path for V54AP before launch, including on an existing
prepared image, and leaves Android Camera2 permissions and Android's system
privacy indicator in place. Camera/microphone indicator rendering inside
iOS is not yet verified. No reset or firmware download is required for this
setting. The separate GNSS service crash remains outside this change.

The clean V54AP boot reached the Home Screen internally but produced two-plane
deep framebuffers that the display bridge rejected. The app now also sets
the ordinary guest BackBoard and global deep-framebuffer preferences so the
existing single-plane presentation path can be used. Guest resolution and
GPU execution stay unchanged.

The settings-only test still submitted two-plane scanout buffers on the S24.
The GPU-only XR10 test path keeps CPU layout validation intact and never
reads planar images as packed pixels. It still needs a phone presentation
result before it is considered a fix.

The experimental guest stores its root in a nested per-device directory.
HapticLink now binds beside that root and VolumeLink connects there, matching
ikernel's endpoints. The stock profile's paths remain the same. This restores
the transport paths; it does not by itself establish PCM playback or actuator
behavior on a phone.

## Upstream graphics refresh

This APK includes iDroid #890 (Qualcomm's proprietary Vulkan driver only) and
#894 (guest IOSurface alignment follows the GPU host). The original driver
comparison delivered about 9.0 FPS with Qualcomm and 16.3 FPS with Turnip to
the Android app, not confirmed panel FPS. Both had window-copy waits exceeding
50 ms. The upstream fixes are not a demonstrated FPS improvement. Retest
stock and V54AP on the same S24 at matching guest dimensions, driver and
refresh rate; record both app delivery and panel presentation.

## Comparing GPU drivers without adb edits

PanelLab uses separate abstract GPU and display socket names from stock iDroid.
Both names used by the PanelLab display listener and its relay match; the
upstream GPU library and the frame/release-fence protocol are unchanged.
In Settings, GPU driver chooses Automatic, Qualcomm first, or Mesa Turnip
first. Both explicit choices keep the other driver as fallback if startup
fails, and take effect on the next iOS boot. Turnip defaults to uncompressed
buffers. The existing 440-point, 3× default remains 1320×2868. For a matched
comparison with stock iDroid 0.5, set Zoom to 390 points and Quality to 3×
(1170×2532); this does not change which firmware is installed.
