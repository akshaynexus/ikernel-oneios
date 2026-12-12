// SPDX-License-Identifier: GPL-3.0-or-later
package dev.idroid.panel;

/** The phone's logical size and the pixels drawn per point, fixed for one boot. */
final class PhoneDisplay {
    static final String PREFS = "phone-display", WIDTH = "points", SCALE = "scale";
    static final int DEFAULT_POINTS = 440;
    static final int[] WIDTHS = {320, 346, 390, DEFAULT_POINTS, 460, 520};
    final int points, scale, width, height;

    PhoneDisplay(int requested, int quality) {
        int valid = DEFAULT_POINTS;
        for (int w : WIDTHS) if (w == requested) valid = w;
        points = valid;
        scale = quality == 2 ? 2 : 3;
        width = points * scale;
        // Round in points first so both backing scales have the same layout and even pixels.
        // Keep an exact stock iDroid 0.5 mode for like-for-like GPU comparisons.
        height = (points == 390 ? 844 : 2 * ((points * 478 + 220) / 440)) * scale;
    }

    String spec() { return mode() + "@" + scale; }

    PhoneDisplay effective(java.util.List<String> args) {
        int i = args.lastIndexOf("--phone-display");
        if (i < 0) return standard() ? null : this;
        if (i + 1 < args.size()) {
            for (int w : WIDTHS) for (int s = 2; s <= 3; s++) {
                PhoneDisplay candidate = new PhoneDisplay(w, s);
                if (candidate.spec().equals(args.get(i + 1))) return candidate;
            }
        }
        throw new IllegalArgumentException("Invalid --phone-display");
    }

    boolean standard() { return points == DEFAULT_POINTS && scale == 3; }
    String mode() { return width + "x" + height; }
}
