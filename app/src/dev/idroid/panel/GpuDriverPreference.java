// SPDX-License-Identifier: GPL-3.0-or-later
package dev.idroid.panel;

import java.util.Arrays;
import java.util.Collections;
import java.util.List;

/** Driver priority for the next boot. A failed first choice can still fall back to the other GPU driver. */
enum GpuDriverPreference {
    AUTO, SYSTEM, TURNIP;

    static GpuDriverPreference parse(String saved) {
        if (saved != null) for (GpuDriverPreference value : values()) {
            if (value.name().equals(saved)) return value;
        }
        return AUTO;
    }

    List<Boolean> order(boolean carriesTurnip, boolean cachedTurnip) {
        if (!carriesTurnip) return Collections.singletonList(false);
        boolean turnipFirst = this == TURNIP || (this == AUTO && cachedTurnip);
        return Arrays.asList(turnipFirst, !turnipFirst);
    }
}
