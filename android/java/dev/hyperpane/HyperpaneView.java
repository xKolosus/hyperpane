package dev.hyperpane;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Choreographer;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.view.inputmethod.SurroundingText;

/**
 * The surface an app draws into, and all its input. Input asks for a frame; a frame says
 * whether there is another, so a still screen does nothing.
 */
final class HyperpaneView extends SurfaceView implements SurfaceHolder.Callback2, Choreographer.FrameCallback {
    private final HyperpaneActivity activity;
    private final InputMethodManager keyboards;
    private boolean asked, shown;
    /** What the last frame said. */
    private int state;
    private Boolean darkBars;
    private final Runnable due = this::wake;

    HyperpaneView(HyperpaneActivity activity) {
        super(activity);
        this.activity = activity;
        keyboards = (InputMethodManager) activity.getSystemService(Context.INPUT_METHOD_SERVICE);
        getHolder().addCallback(this);
        setFocusable(true);
        setFocusableInTouchMode(true);
        setDefaultFocusHighlightEnabled(false);
    }

    void resume() {
        shown = true;
        wake();
    }

    void pause() {
        shown = false;
        removeCallbacks(due);
    }

    /** Asks for one frame, at the display's next refresh. */
    void wake() {
        if (shown && !asked) {
            asked = true;
            Choreographer.getInstance().postFrameCallback(this);
        }
    }

    @Override
    public void doFrame(long nanos) {
        asked = false;
        if (shown) {
            draw(nanos);
        }
    }

    private void draw(long nanos) {
        int was = state;
        state = Native.frame(nanos);
        if ((state & Native.FINISH) != 0) {
            activity.finish();
            return;
        }
        boolean dark = (state & Native.DARK) != 0;
        if (darkBars == null || darkBars != dark) {
            darkBars = dark;
            activity.barIcons(dark);
        }
        int field = Native.KEYBOARD | Native.LINES | Native.SECRET;
        boolean other = (was & field) != (state & field);
        if (Native.retyped() || other) {
            restart();
        }
        if (other) {
            if ((state & Native.KEYBOARD) != 0) {
                keyboards.showSoftInput(this, 0);
            } else {
                keyboards.hideSoftInputFromWindow(getWindowToken(), 0);
            }
        }
        if ((state & Native.KEYBOARD) != 0) {
            tellCaret();
        }
        removeCallbacks(due);
        if ((state & Native.NEXT_FRAME) != 0) {
            wake();
        } else {
            int ms = Native.due();
            if (ms >= 0) {
                postDelayed(due, ms);
            }
        }
    }

    // ---- The surface.

    @Override
    public void surfaceCreated(SurfaceHolder holder) {}

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        Native.surface(holder.getSurface(), width, height);
        wake();
    }

    @Override
    public void surfaceRedrawNeeded(SurfaceHolder holder) {
        // Drawn before this returns, so the first thing seen is the app.
        draw(System.nanoTime());
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        Native.surface(null, 0, 0);
    }

    // ---- Fingers, mouse, keys.

    @Override
    @SuppressWarnings("ClickableViewAccessibility")
    public boolean onTouchEvent(MotionEvent e) {
        int action = e.getActionMasked();
        // The first finger only: another one going down or up changes nothing.
        int first = e.findPointerIndex(finger);
        switch (action) {
            case MotionEvent.ACTION_DOWN:
                finger = e.getPointerId(0);
                Native.touch(0, e.getX(), e.getY(), e.getEventTime() * 1_000_000);
                // The keyboard was sent away with Back, and the field tapped again.
                if ((state & Native.KEYBOARD) != 0) {
                    tapped = true;
                }
                break;
            case MotionEvent.ACTION_MOVE:
                if (first >= 0) {
                    for (int i = 0; i < e.getHistorySize(); i++) {
                        Native.touch(2, e.getHistoricalX(first, i), e.getHistoricalY(first, i), e.getHistoricalEventTime(i) * 1_000_000);
                    }
                    Native.touch(2, e.getX(first), e.getY(first), e.getEventTime() * 1_000_000);
                }
                break;
            case MotionEvent.ACTION_POINTER_UP:
            case MotionEvent.ACTION_UP:
                if (first >= 0 && first == e.getActionIndex()) {
                    Native.touch(1, e.getX(first), e.getY(first), e.getEventTime() * 1_000_000);
                    // Before the keyboard says anything more about the word it was composing.
                    if ((state & Native.KEYBOARD) != 0 && Native.retyped()) {
                        restart();
                    }
                    finger = -1;
                    if (tapped && Native.takesText()) {
                        keyboards.showSoftInput(this, 0);
                    }
                    tapped = false;
                }
                break;
            case MotionEvent.ACTION_CANCEL:
                Native.touch(3, 0, 0, 0);
                finger = -1;
                break;
            default:
                return true;
        }
        wake();
        return true;
    }

    private int finger = -1;
    private boolean tapped;

    @Override
    public boolean onGenericMotionEvent(MotionEvent e) {
        if (e.getActionMasked() == MotionEvent.ACTION_SCROLL && e.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) {
            Native.wheel(e.getX(), e.getY(), e.getAxisValue(MotionEvent.AXIS_VSCROLL));
            wake();
            return true;
        }
        return super.onGenericMotionEvent(e);
    }

    @Override
    public boolean onKeyDown(int code, KeyEvent e) {
        int mods = (e.isShiftPressed() ? 1 : 0) | (e.isCtrlPressed() ? 2 : 0) | (e.isAltPressed() ? 4 : 0);
        boolean paste = e.isCtrlPressed() && code == KeyEvent.KEYCODE_V;
        boolean used = Native.key(code, mods, paste ? clipboard() : null);
        if (used) {
            String copied = Native.copied();
            if (copied != null) {
                clips().setPrimaryClip(ClipData.newPlainText("", copied));
            }
            // Space presses a button, and types in a field.
            if (code == KeyEvent.KEYCODE_SPACE && Native.takesText()) {
                Native.text(" ");
            }
        } else {
            int c = e.getUnicodeChar();
            if (c == 0 || (c & android.view.KeyCharacterMap.COMBINING_ACCENT) != 0 || e.isCtrlPressed()) {
                return super.onKeyDown(code, e);
            }
            Native.text(new String(Character.toChars(c)));
        }
        wake();
        return true;
    }

    private ClipboardManager clips() {
        return (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
    }

    private String clipboard() {
        ClipData clip = clips().getPrimaryClip();
        return clip == null || clip.getItemCount() == 0 ? "" : String.valueOf(clip.getItemAt(0).coerceToText(activity));
    }

    // ---- The on-screen keyboard: it sees the text around the caret, and may take back a word
    // it finished to correct it.

    @Override
    public boolean onCheckIsTextEditor() {
        return (state & Native.KEYBOARD) != 0;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo info) {
        if ((state & Native.KEYBOARD) == 0) {
            return null;
        }
        if (typing != null) {
            typing.finishComposingText();
        }
        info.inputType = InputType.TYPE_CLASS_TEXT;
        if ((state & Native.SECRET) != 0) {
            info.inputType |= InputType.TYPE_TEXT_VARIATION_PASSWORD;
        } else {
            info.inputType |= InputType.TYPE_TEXT_FLAG_CAP_SENTENCES;
        }
        if ((state & Native.LINES) != 0) {
            info.inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
        }
        info.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_ACTION_DONE;
        info.initialSelStart = Native.at(0);
        info.initialSelEnd = Native.at(1);
        info.initialCapsMode = capitals(info.inputType);
        String before = Native.around(0, AROUND);
        info.setInitialSurroundingSubText(before + Native.around(2, 0) + Native.around(1, AROUND), info.initialSelStart - before.length());
        typing = new Typing();
        return typing;
    }

    /** How much text around the caret the keyboard gets unasked. */
    private static final int AROUND = 1000;

    /** The keyboard hears where the caret is, and what is being composed; the system drops what it knows already. */
    private void tellCaret() {
        int caret = Native.at(1), composed = Native.at(2), from = -1, to = -1;
        if (composed > 0) {
            from = caret - composed;
            to = caret;
        } else if (typing != null) {
            from = typing.from;
            to = typing.to;
        }
        keyboards.updateSelection(this, Native.at(0), caret, from, to);
    }

    /** Which of the capitals in {@code wanted} the next letter gets: one that starts a sentence. */
    private static int capitals(int wanted) {
        String before = Native.around(0, AROUND);
        return TextUtils.getCapsMode(before, before.length(), wanted);
    }

    private Typing typing;

    /** The text is not what the keyboard thinks: it starts again, and drops its word. */
    private void restart() {
        if (typing != null) {
            typing.composing = "";
            typing.from = typing.to = -1;
        }
        keyboards.restartInput(this);
    }

    private final class Typing extends BaseInputConnection {
        private String composing = "";
        /** Finished text it composes anew: replaced by the next text that comes, not before. */
        private int from = -1, to = -1;

        Typing() {
            super(HyperpaneView.this, false);
        }

        @Override
        public int getCursorCapsMode(int wanted) {
            return capitals(wanted);
        }

        @Override
        public boolean setComposingText(CharSequence text, int caret) {
            if (!replaces() && composing.isEmpty()) {
                Native.erase(Native.at(0), Native.at(1));
            }
            composing = text.toString();
            Native.compose(composing);
            wake();
            return true;
        }

        /** Takes out the text to compose anew, if there is one. */
        private boolean replaces() {
            boolean some = from >= 0;
            if (some) {
                Native.erase(from, to);
                from = to = -1;
            }
            return some;
        }

        @Override
        public boolean finishComposingText() {
            from = to = -1;
            if (!composing.isEmpty()) {
                String text = composing;
                composing = "";
                Native.text(text);
                wake();
            }
            return true;
        }

        @Override
        public boolean setComposingRegion(int start, int end) {
            finishComposingText();
            if (start != end) {
                from = Math.max(0, Math.min(start, end));
                to = Math.max(start, end);
            }
            wake();
            return true;
        }

        @Override
        public boolean setSelection(int start, int end) {
            finishComposingText();
            Native.select(start, end);
            wake();
            return true;
        }

        @Override
        public CharSequence getTextBeforeCursor(int most, int flags) {
            return Native.around(0, most);
        }

        @Override
        public CharSequence getTextAfterCursor(int most, int flags) {
            return Native.around(1, most);
        }

        @Override
        public CharSequence getSelectedText(int flags) {
            String text = Native.around(2, 0);
            return text.isEmpty() ? null : text;
        }

        @Override
        public SurroundingText getSurroundingText(int before, int after, int flags) {
            String first = Native.around(0, before), selected = Native.around(2, 0);
            int start = first.length(), end = start + selected.length();
            return new SurroundingText(first + selected + Native.around(1, after), start, end, Native.at(0) - start);
        }

        @Override
        public boolean commitText(CharSequence text, int caret) {
            replaces();
            composing = "";
            Native.compose("");
            if (text.toString().equals("\n")) {
                Native.key(KeyEvent.KEYCODE_ENTER, 0, null);
            } else if (text.length() > 0) {
                Native.text(text.toString());
            }
            wake();
            return true;
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            from = to = -1;
            Native.eraseAround(before, after);
            wake();
            return true;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            String first = Native.around(0, 2 * before), last = Native.around(1, 2 * after);
            int start = first.offsetByCodePoints(first.length(), -Math.min(before, first.codePointCount(0, first.length())));
            int end = last.offsetByCodePoints(0, Math.min(after, last.codePointCount(0, last.length())));
            return deleteSurroundingText(first.length() - start, end);
        }

        @Override
        public boolean performEditorAction(int action) {
            finishComposingText();
            Native.key(KeyEvent.KEYCODE_ENTER, 0, null);
            keyboards.hideSoftInputFromWindow(getWindowToken(), 0);
            wake();
            return true;
        }
    }
}
