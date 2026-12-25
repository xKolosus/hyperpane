package dev.hyperpane;

import android.view.Surface;

/** The functions of {@code src/platform/android.rs}. All on the main thread. */
final class Native {
    private Native() {}

    /** What {@link #frame} asks for next. */
    static final int NEXT_FRAME = 1, KEYBOARD = 2, FINISH = 4, DARK = 8, LINES = 16, SECRET = 32;

    static native void start(String files, String app);
    static native void settings(float density, float hz, float fontScale, boolean dark, boolean animations);
    static native void surface(Surface surface, int width, int height);
    static native void insets(int left, int top, int right, int bottom, int keyboard);
    static native void touch(int action, float x, float y, long nanos);
    static native void wheel(float x, float y, float notches);
    static native boolean key(int code, int mods, String clipboard);
    static native String copied();
    static native boolean takesText();
    static native boolean touchedField();
    static native void text(String text);
    static native void compose(String text);
    static native boolean retyped();
    static native int at(int what);
    static native String around(int what, int most);
    static native void select(int start, int end);
    static native void erase(int start, int end);
    static native void eraseAround(int before, int after);
    static native boolean back();
    static native void left();
    static native void ended();
    static native int frame(long nanos);
    static native int due();
    static native String tree();
}
