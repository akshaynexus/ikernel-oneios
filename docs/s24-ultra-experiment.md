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
