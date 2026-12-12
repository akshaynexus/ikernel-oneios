// SPDX-License-Identifier: GPL-3.0-or-later
package dev.idroid.panel;

import java.util.Arrays;
import java.util.Collections;

public final class GpuDriverPreferenceTest {
    public static void main(String[] args) {
        for (GpuDriverPreference p : GpuDriverPreference.values()) {
            if (!p.order(false, true).equals(Collections.singletonList(false))) throw new AssertionError(p);
            if (GpuDriverPreference.parse(p.name()) != p) throw new AssertionError(p);
        }
        if (GpuDriverPreference.parse(null) != GpuDriverPreference.AUTO ||
                GpuDriverPreference.parse("old") != GpuDriverPreference.AUTO) throw new AssertionError();
        if (!GpuDriverPreference.SYSTEM.order(true, true).equals(Arrays.asList(false, true))) throw new AssertionError();
        if (!GpuDriverPreference.TURNIP.order(true, false).equals(Arrays.asList(true, false))) throw new AssertionError();
        if (!GpuDriverPreference.AUTO.order(true, false).equals(Arrays.asList(false, true))) throw new AssertionError();
        if (!GpuDriverPreference.AUTO.order(true, true).equals(Arrays.asList(true, false))) throw new AssertionError();
        System.out.println("GPU driver preference checks passed");
    }
}
