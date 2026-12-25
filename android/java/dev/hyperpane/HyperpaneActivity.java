package dev.hyperpane;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.os.Bundle;
import android.provider.Settings;
import android.util.Log;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.window.OnBackInvokedDispatcher;

/**
 * The one screen of a Hyperpane app. The manifest names the app's library in the activity's
 * {@code dev.hyperpane.library}.
 */
public class HyperpaneActivity extends Activity {
    private HyperpaneView view;

    // Android 11 to 14 draw behind the bars only when told to; later ones always do.
    @SuppressWarnings("deprecation")
    @Override
    protected void onCreate(Bundle saved) {
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        super.onCreate(saved);
        System.loadLibrary(library());
        tellSettings();
        Native.start(getFilesDir().getPath(), getPackageName());
        view = new HyperpaneView(this);
        setContentView(view);
        getWindow().setDecorFitsSystemWindows(false);
        view.setOnApplyWindowInsetsListener((v, in) -> {
            Insets bars = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            Native.insets(bars.left, bars.top, bars.right, bars.bottom, in.getInsets(WindowInsets.Type.ime()).bottom);
            view.wake();
            return WindowInsets.CONSUMED;
        });
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::goBack);
        }
        view.requestFocus();
    }

    private String library() {
        try {
            ActivityInfo info = getPackageManager().getActivityInfo(getComponentName(), PackageManager.GET_META_DATA);
            return info.metaData.getString("dev.hyperpane.library");
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
    }

    void tellSettings() {
        Configuration c = getResources().getConfiguration();
        boolean dark = (c.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        float moves = Settings.Global.getFloat(getContentResolver(), Settings.Global.ANIMATOR_DURATION_SCALE, 1);
        float hz = getDisplay() == null ? 60 : getDisplay().getRefreshRate();
        Native.settings(getResources().getDisplayMetrics().density, hz, c.fontScale, dark, moves > 0);
    }

    @Override
    public void onConfigurationChanged(Configuration c) {
        super.onConfigurationChanged(c);
        tellSettings();
        view.wake();
    }

    @Override
    protected void onResume() {
        super.onResume();
        tellSettings();
        view.resume();
    }

    @Override
    protected void onPause() {
        view.pause();
        super.onPause();
    }

    @Override
    protected void onStop() {
        Native.left();
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        if (isFinishing()) {
            Native.ended();
        }
        super.onDestroy();
    }

    /** Android 12 and older; from 13 on the callback above. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        goBack();
    }

    private void goBack() {
        if (Native.back()) {
            view.wake();
        } else {
            // As the home button: the app is as it was when it comes back.
            moveTaskToBack(true);
        }
    }

    /** {@code adb shell am start -n <app>/dev.hyperpane.HyperpaneActivity --es tree <word>}: the screen as text, in the log. */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        boolean debug = (getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0;
        String word = intent.getStringExtra("tree");
        if (debug && word != null) {
            Log.i("hyperpane", "tree begins " + word);
            for (String line : Native.tree().split("\n")) {
                Log.i("hyperpane", "|" + line);
            }
            Log.i("hyperpane", "tree ends " + word);
        }
    }

    /** Dark icons in the system's bars over a light app, light ones over a dark one. */
    void barIcons(boolean dark) {
        int light = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        View decor = getWindow().getDecorView();
        if (decor.getWindowInsetsController() != null) {
            decor.getWindowInsetsController().setSystemBarsAppearance(dark ? 0 : light, light);
        }
    }
}
