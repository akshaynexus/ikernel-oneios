// SPDX-License-Identifier: GPL-3.0-or-later
package dev.idroid.panel;

import android.graphics.Canvas;
import android.graphics.Paint;

/** A short pulse across the four display bars while the guest starts. */
final class BootAnimation {
    static final float INTRO = 1.2f;
    static final float WIDTH = 160, TOP = -76, BOTTOM = 76;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    void draw(Canvas canvas, float cx, float cy, float unit, float t) {
        canvas.save();
        canvas.translate(cx, cy);
        canvas.scale(unit, unit);
        paint.setColor(0xFF86E7FF);
        for (int i = 0; i < 4; i++) {
            float y = -70 + 44 * i;
            float progress = Math.max(0, Math.min(1, (t - i * 0.15f) * 2f));
            paint.setAlpha(Math.round(70 + 185 * progress));
            canvas.drawRoundRect(-80, y, 80, y + 8, 4, 4, paint);
        }
        canvas.restore();
    }
}
