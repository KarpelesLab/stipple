// A second accessibility service in the probe's APK, for
// examples/androiddemo/test-on-device.sh's edit menu check: it clicks an item
// of a popup the app's window doesn't hold, such as the floating text edit
// menu (an ActionMode's toolbar, in a window of its own that
// `uiautomator dump` doesn't read: it reads the active window only).
//
// It asks for the interactive windows (flagRetrieveInteractiveWindows), and
// on `am broadcast -a org.stipple.a11yprobe.CLICK --es text Copy` looks
// through every window's node tree (getWindows()) for a visible node whose
// text or description is that text, and clicks it (or the nearest clickable
// node holding it), looking again for up to five seconds while no window
// has it. What it finds and does goes to logcat under the
// `a11yprobe` tag, as "menu ..." lines.
//
// On `am broadcast -a org.stipple.a11yprobe.FLING_CLICK --es prefix Row` it
// flicks the scrollable list holding the app's "Row N" nodes towards its
// middle with a gesture of its own (dispatchGesture: half the list's height in
// 40 ms, clear of its bottom, which may lie under the navigation bar) and,
// the moment the gesture ends, while the list glides on, clicks the row the
// drag brought to the list's middle (ACTION_CLICK, as TalkBack's double
// tap), logging which (.github/a11y/android/test-fling.sh checks the app
// tapped that row).
//
// On `am broadcast -a org.stipple.a11yprobe.SCROLL_BAR --es how progress
// --ef fraction 0.5` it sets the vertical scroll bar beside the app's
// "Row N" nodes (a child of their scrollable list with a RangeInfo, taller
// than wide) to that fraction of its range (ACTION_SET_PROGRESS, as TalkBack
// sets a SeekBar); with `--es how forward` or `backward` it steps it
// (ACTION_SCROLL_FORWARD / BACKWARD, TalkBack's volume keys on a SeekBar).
// With `--es axis horizontal --es prefix Chip` it acts on the sideways bar
// (wider than tall) beside the "Chip N" nodes instead. With `--es how up`,
// `down`, `left` or `right` it scrolls the bar's container that way
// instead (the directional scroll actions, API 23).
// It logs the bar (its range, actions and state description), its
// container's actions (`list_actions=[...]`) and where the items are (the first one on screen, Row 0's top, the lowest-numbered
// one's left and top) before, what the action returned, and the same again
// a moment after (.github/a11y/android/test-scrollbar.sh checks the list
// moved there); `--es how read` only reads them.
//
// It logs the events a scroll sends, from the app only, as "menu event
// ..." lines: TYPE_VIEW_SCROLLED with the container's scroll x and y,
// their largest and their deltas; TYPE_VIEW_SELECTED; and
// TYPE_WINDOW_CONTENT_CHANGED with CONTENT_CHANGE_TYPE_STATE_DESCRIPTION
// (what a SeekBar sends as its progress moves, from API 30) with its
// source's range and state description (the window's other content
// changes, every frame's, aren't logged). It does nothing else: enabled on
// its own, it leaves the app alone (Probe walks the app's tree as soon as
// it connects).
package org.stipple.a11yprobe;

import android.accessibilityservice.AccessibilityService;
import android.accessibilityservice.GestureDescription;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.Path;
import android.graphics.Rect;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.util.ArrayList;
import java.util.List;

public class Menu extends AccessibilityService {
    static final String ACTION = "org.stipple.a11yprobe.CLICK";
    static final String FLING = "org.stipple.a11yprobe.FLING_CLICK";
    static final String BAR = "org.stipple.a11yprobe.SCROLL_BAR";
    /** android.R.id.accessibilityActionSetProgress (API 24). */
    static final int SET_PROGRESS = 0x0102003d;
    /** Context.RECEIVER_EXPORTED (API 33): the shell's broadcast reaches it. */
    static final int RECEIVER_EXPORTED = 0x2;

    BroadcastReceiver receiver;
    final Handler handler = new Handler(Looper.getMainLooper());

    static void log(String line) {
        Log.i(Probe.TAG, "menu " + line);
    }

    @Override
    protected void onServiceConnected() {
        receiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                if (FLING.equals(intent.getAction())) {
                    String prefix = intent.getStringExtra("prefix");
                    flingClick(prefix == null ? "Row" : prefix);
                    return;
                }
                if (BAR.equals(intent.getAction())) {
                    String how = intent.getStringExtra("how");
                    String prefix = intent.getStringExtra("prefix");
                    boolean across = "horizontal".equals(intent.getStringExtra("axis"));
                    scrollBar(how == null ? "progress" : how, intent.getFloatExtra("fraction", 0f),
                            prefix == null ? "Row" : prefix, across);
                    return;
                }
                String text = intent.getStringExtra("text");
                if (text != null) {
                    click(text, LOOKS);
                }
            }
        };
        IntentFilter filter = new IntentFilter(ACTION);
        filter.addAction(FLING);
        filter.addAction(BAR);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(receiver, filter, RECEIVER_EXPORTED);
        } else {
            registerReceiver(receiver, filter);
        }
        log("connected");
    }

    @Override
    public void onDestroy() {
        if (receiver != null) {
            unregisterReceiver(receiver);
        }
        super.onDestroy();
    }

    /** AccessibilityEvent.CONTENT_CHANGE_TYPE_STATE_DESCRIPTION (API 30). */
    static final int STATE_DESCRIPTION = 0x40;

    /** A node's state description (API 30), or "". */
    static String state(AccessibilityNodeInfo n) {
        if (n == null || Build.VERSION.SDK_INT < 30 || n.getStateDescription() == null) {
            return "";
        }
        return n.getStateDescription().toString();
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent e) {
        if (e.getPackageName() == null || !Probe.TARGET.contentEquals(e.getPackageName())) {
            return;
        }
        int type = e.getEventType();
        if (type == AccessibilityEvent.TYPE_VIEW_SCROLLED) {
            String deltas = Build.VERSION.SDK_INT >= 28
                    ? " dx=" + e.getScrollDeltaX() + " dy=" + e.getScrollDeltaY() : "";
            log("event scrolled class=" + e.getClassName() + " scrollable=" + e.isScrollable()
                    + " x=" + e.getScrollX() + " y=" + e.getScrollY()
                    + " max_x=" + e.getMaxScrollX() + " max_y=" + e.getMaxScrollY() + deltas);
            return;
        }
        boolean stateChanged = type == AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
                && (e.getContentChangeTypes() & STATE_DESCRIPTION) != 0;
        if (stateChanged || type == AccessibilityEvent.TYPE_VIEW_SELECTED) {
            AccessibilityNodeInfo source = e.getSource();
            String kind = stateChanged ? "state" : "selected";
            log("event " + kind + " " + (source == null ? "source=none"
                    : Probe.describe(source) + " state=\"" + state(source) + "\""));
        }
    }

    @Override
    public void onInterrupt() {}

    /** How many times click looks through the windows, half a second apart. */
    static final int LOOKS = 10;

    /**
     * Click the node labelled `text` in any window, looking again `left` more
     * times while none has it: the windows a service just connected sees can
     * come empty for a moment (getWindows() listed none on API 33 once, the
     * menu showing).
     */
    void click(final String text, final int left) {
        List<AccessibilityWindowInfo> windows = getWindows();
        log("looking for \"" + text + "\" in " + windows.size() + " window(s)");
        for (AccessibilityWindowInfo w : windows) {
            AccessibilityNodeInfo root = w.getRoot();
            Rect r = new Rect();
            w.getBoundsInScreen(r);
            log("window type=" + w.getType() + " layer=" + w.getLayer() + " bounds=" + r.toShortString()
                    + " package=" + (root == null ? "?" : root.getPackageName()));
            AccessibilityNodeInfo found = root == null ? null : find(root, text);
            if (found == null) {
                continue;
            }
            AccessibilityNodeInfo target = found;
            while (target != null && !target.isClickable()) {
                target = target.getParent();
            }
            if (target == null) {
                target = found;
            }
            Rect b = new Rect();
            target.getBoundsInScreen(b);
            boolean done = target.performAction(AccessibilityNodeInfo.ACTION_CLICK);
            log("click \"" + text + "\" (" + target.getClassName() + " " + b.toShortString()
                    + ", window type=" + w.getType() + ") -> " + done);
            return;
        }
        if (left > 1) {
            handler.postDelayed(new Runnable() {
                public void run() {
                    click(text, left - 1);
                }
            }, 500);
            return;
        }
        log("no \"" + text + "\" in any window");
    }

    static AccessibilityNodeInfo find(AccessibilityNodeInfo n, String text) {
        // Android 7 exposes the toolbar labels in upper case ("COPY").
        if (n.isVisibleToUser() && text.equalsIgnoreCase(Probe.label(n))) {
            return n;
        }
        for (int i = 0; i < n.getChildCount(); i++) {
            AccessibilityNodeInfo c = n.getChild(i);
            AccessibilityNodeInfo found = c == null ? null : find(c, text);
            if (found != null) {
                return found;
            }
        }
        return null;
    }

    /** The app's window's root node (the target package's). */
    AccessibilityNodeInfo appRoot() {
        for (AccessibilityWindowInfo w : getWindows()) {
            AccessibilityNodeInfo root = w.getRoot();
            if (root != null && root.getPackageName() != null
                    && Probe.TARGET.contentEquals(root.getPackageName())) {
                return root;
            }
        }
        return getRootInActiveWindow();
    }

    /** The nodes labelled `prefix N`, read afresh from the app (not the cache). */
    static void rows(AccessibilityNodeInfo n, String prefix, List<AccessibilityNodeInfo> out) {
        String label = Probe.label(n);
        if (label.startsWith(prefix + " ") && n.refresh()) {
            out.add(n);
            return;
        }
        for (int i = 0; i < n.getChildCount(); i++) {
            AccessibilityNodeInfo c = n.getChild(i);
            if (c != null) {
                rows(c, prefix, out);
            }
        }
    }

    /** The N of a `prefix N` row. */
    static int number(AccessibilityNodeInfo row, String prefix) {
        try {
            return Integer.parseInt(Probe.label(row).substring(prefix.length() + 1).trim());
        } catch (NumberFormatException e) {
            return -1;
        }
    }

    /**
     * Flick the list holding the `prefix N` rows towards its middle (up while
     * the row in its middle is in the first half of the rows, down after),
     * and click the row the drag brings to its middle the moment the gesture
     * ends.
     */
    void flingClick(final String prefix) {
        AccessibilityNodeInfo root = appRoot();
        List<AccessibilityNodeInfo> found = new ArrayList<>();
        if (root != null) {
            rows(root, prefix, found);
        }
        AccessibilityNodeInfo list = found.isEmpty() ? null : found.get(0).getParent();
        while (list != null && !list.isScrollable()) {
            list = list.getParent();
        }
        if (list == null) {
            log("fling: no scrollable list of \"" + prefix + " N\" rows (" + found.size()
                    + " found)");
            return;
        }
        final Rect lb = new Rect();
        list.getBoundsInScreen(lb);
        AccessibilityNodeInfo middle = null;
        float off = Float.MAX_VALUE;
        for (AccessibilityNodeInfo row : found) {
            Rect b = new Rect();
            row.getBoundsInScreen(b);
            if (Math.abs(b.exactCenterY() - lb.exactCenterY()) < off) {
                middle = row;
                off = Math.abs(b.exactCenterY() - lb.exactCenterY());
            }
        }
        boolean up = middle == null || number(middle, prefix) < found.size() / 2;
        float x = lb.exactCenterX();
        // Clear of the list's bottom, which may lie under the navigation
        // bar, where a swipe up goes home.
        float top = lb.top + lb.height() * 0.05f;
        float bottom = lb.top + lb.height() * 0.55f;
        // The content follows the finger: the row this far below the
        // middle (above, flicking down) is in the middle as the finger
        // lifts, and glides on from there.
        float drag = bottom - top;
        float aim = lb.exactCenterY() + (up ? drag : -drag);
        AccessibilityNodeInfo target = null;
        Rect at = new Rect();
        float nearest = Float.MAX_VALUE;
        for (AccessibilityNodeInfo row : found) {
            Rect b = new Rect();
            row.getBoundsInScreen(b);
            float d = Math.abs(b.exactCenterY() - aim);
            if (d < nearest) {
                target = row;
                at = b;
                nearest = d;
            }
        }
        final AccessibilityNodeInfo row = target;
        final String before = at.toShortString();
        Path path = new Path();
        path.moveTo(x, up ? bottom : top);
        path.lineTo(x, up ? top : bottom);
        GestureDescription gesture = new GestureDescription.Builder()
                .addStroke(new GestureDescription.StrokeDescription(path, 0, 40))
                .build();
        boolean sent = dispatchGesture(gesture, new GestureResultCallback() {
            @Override
            public void onCompleted(GestureDescription d) {
                boolean done = row.performAction(AccessibilityNodeInfo.ACTION_CLICK);
                log("fling click \"" + Probe.label(row) + "\" (at " + before
                        + " before the flick) -> " + done);
            }

            @Override
            public void onCancelled(GestureDescription d) {
                log("fling cancelled");
            }
        }, handler);
        log("fling " + (up ? "up" : "down") + " over " + lb.toShortString() + " -> " + sent);
    }

    /** The scrollable list holding the `prefix N` rows, and the rows. */
    AccessibilityNodeInfo rowsList(String prefix, List<AccessibilityNodeInfo> found) {
        AccessibilityNodeInfo root = appRoot();
        if (root != null) {
            rows(root, prefix, found);
        }
        AccessibilityNodeInfo list = found.isEmpty() ? null : found.get(0).getParent();
        while (list != null && !list.isScrollable()) {
            list = list.getParent();
        }
        return list;
    }

    /** android.R.id.accessibilityActionScrollUp, …Left, …Down, …Right (API 23). */
    static final int SCROLL_UP = 0x01020038, SCROLL_LEFT = 0x01020039, SCROLL_DOWN = 0x0102003a,
            SCROLL_RIGHT = 0x0102003b;

    /** The vertical (or, `across`, the sideways) scroll bar of the list
     *  holding the `prefix N` rows: a child of it with a RangeInfo, taller
     *  than wide (wider than tall), read afresh from the app (not from this
     *  service's cache). */
    AccessibilityNodeInfo rowsBar(String prefix, boolean across) {
        AccessibilityNodeInfo list = rowsList(prefix, new ArrayList<AccessibilityNodeInfo>());
        if (list == null) {
            return null;
        }
        for (int i = 0; i < list.getChildCount(); i++) {
            AccessibilityNodeInfo c = list.getChild(i);
            if (c == null || !c.refresh() || c.getRangeInfo() == null) {
                continue;
            }
            Rect b = new Rect();
            c.getBoundsInScreen(b);
            if (across ? b.width() > b.height() : b.height() > b.width()) {
                return c;
            }
        }
        return null;
    }

    /** Where the `prefix N` rows are: the first one on screen, the top of
     *  `prefix 0` (on screen or not), and the lowest-numbered one's number,
     *  left and top (`lead=N:left,top`). */
    String rowsAt(String prefix) {
        List<AccessibilityNodeInfo> found = new ArrayList<>();
        rowsList(prefix, found);
        String first = "none";
        int top = Integer.MIN_VALUE;
        int lead = Integer.MAX_VALUE;
        Rect leadAt = new Rect();
        for (AccessibilityNodeInfo row : found) {
            if (first.equals("none") && row.isVisibleToUser()) {
                first = Probe.label(row);
            }
            int n = number(row, prefix);
            Rect b = new Rect();
            row.getBoundsInScreen(b);
            if (n == 0) {
                top = b.top;
            }
            if (n >= 0 && n < lead) {
                lead = n;
                leadAt = b;
            }
        }
        AccessibilityNodeInfo list = rowsList(prefix, new ArrayList<AccessibilityNodeInfo>());
        String listActions = list != null && list.refresh() ? Probe.actions(list) : "";
        return "first=\"" + first + "\" top0=" + top + " lead=" + lead + ":" + leadAt.left + ","
                + leadAt.top + " list_actions=[" + listActions + "]";
    }

    /**
     * Set the vertical (`across`: the sideways) scroll bar beside the
     * `prefix N` rows to `fraction` of its range (`how` "progress":
     * ACTION_SET_PROGRESS), or step it ("forward", "backward":
     * ACTION_SCROLL_FORWARD / BACKWARD), logging it and the rows before,
     * the action's result, and both again 1.5 s later; "read" logs them as
     * they are.
     */
    void scrollBar(final String how, float fraction, final String prefix, final boolean across) {
        AccessibilityNodeInfo bar = rowsBar(prefix, across);
        if (bar == null) {
            log("bar: no " + (across ? "sideways" : "vertical") + " scroll bar beside the \""
                    + prefix + " N\" rows");
            return;
        }
        if ("read".equals(how)) {
            log("bar now " + Probe.describe(bar) + " state=\"" + state(bar) + "\" " + rowsAt(prefix));
            return;
        }
        log("bar " + Probe.describe(bar) + " state=\"" + state(bar) + "\" " + rowsAt(prefix));
        boolean done;
        if ("progress".equals(how)) {
            AccessibilityNodeInfo.RangeInfo r = bar.getRangeInfo();
            float value = r.getMin() + fraction * (r.getMax() - r.getMin());
            Bundle args = new Bundle();
            args.putFloat(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE, value);
            done = bar.performAction(SET_PROGRESS, args);
            log("bar set progress " + value + " -> " + done);
        } else if ("up".equals(how) || "down".equals(how) || "left".equals(how)
                || "right".equals(how)) {
            int action = "up".equals(how) ? SCROLL_UP : "down".equals(how) ? SCROLL_DOWN
                    : "left".equals(how) ? SCROLL_LEFT : SCROLL_RIGHT;
            AccessibilityNodeInfo list = rowsList(prefix, new ArrayList<AccessibilityNodeInfo>());
            done = list != null && list.performAction(action);
            log("bar scroll " + how + " (its container) -> " + done);
        } else {
            int action = "forward".equals(how) ? AccessibilityNodeInfo.ACTION_SCROLL_FORWARD
                    : AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD;
            done = bar.performAction(action);
            log("bar scroll " + how + " -> " + done);
        }
        handler.postDelayed(new Runnable() {
            public void run() {
                AccessibilityNodeInfo now = rowsBar(prefix, across);
                log("bar now " + (now == null ? "gone"
                        : Probe.describe(now) + " state=\"" + state(now) + "\"") + " " + rowsAt(prefix));
            }
        }, 1500);
    }
}
