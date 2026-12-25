package com.wetype.link;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.graphics.drawable.StateListDrawable;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.text.method.DigitsKeyListener;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

public final class MainActivity extends Activity {
    private static final int REFRESH_MS = 400;

    private Handler handler;
    private final Runnable refreshTask = new Runnable() {
        @Override
        public void run() {
            refreshUi();
            handler.postDelayed(this, REFRESH_MS);
        }
    };

    private View statusDot;
    private TextView statusPillText;
    private TextView statusValue;
    private TextView statusDetail;
    private Button syncButton;
    private Button retryButton;
    private TextView pairedBadge;
    private TextView localValue;
    private TextView devicesValue;
    private TextView pairingHint;
    private LinearLayout pairingCodeBox;
    private TextView pairingCodeValue;
    private LinearLayout joinRow;
    private Button requestButton;
    private Button joinButton;
    private Button cancelButton;
    private Button confirmButton;
    private SyncRuntime.Confirmation displayedConfirmation;
    private Button unpairButton;
    private EditText codeInput;
    private TextView eventValue;
    private TextView errorValue;
    private Boolean lastSyncStyle;
    private Boolean lastPairedStyle;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        handler = new Handler(Looper.getMainLooper());
        buildUi();
        configureSystemBars();
        applyInsets();
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 1);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        Prefs.restoreChoice(this, true);
        BootReceiver.startIfEnabled(this);
        handler.removeCallbacks(refreshTask);
        handler.post(refreshTask);
    }

    @Override
    protected void onPause() {
        handler.removeCallbacks(refreshTask);
        super.onPause();
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private float dp(float value) {
        return value * getResources().getDisplayMetrics().density;
    }

    private int color(int resource) {
        return getColor(resource);
    }

    private GradientDrawable shape(int fillColor, float radiusDp, Integer strokeColor, float strokeDp) {
        GradientDrawable shape = new GradientDrawable();
        shape.setShape(GradientDrawable.RECTANGLE);
        shape.setColor(fillColor);
        shape.setCornerRadius(dp(radiusDp));
        if (strokeColor != null) {
            shape.setStroke(Math.max(1, Math.round(dp(strokeDp))), strokeColor.intValue());
        }
        return shape;
    }

    private GradientDrawable oval(int fillColor) {
        GradientDrawable shape = new GradientDrawable();
        shape.setShape(GradientDrawable.OVAL);
        shape.setColor(fillColor);
        return shape;
    }

    private Drawable ripple(int rippleColor, Drawable content) {
        return new RippleDrawable(ColorStateList.valueOf(rippleColor), content, null);
    }

    private Button makeButton(String text) {
        Button button = new Button(this);
        button.setText(text);
        button.setAllCaps(false);
        button.setStateListAnimator(null);
        button.setBackgroundTintList(null);
        button.setGravity(Gravity.CENTER);
        button.setIncludeFontPadding(false);
        button.setSingleLine(true);
        button.setMinWidth(0);
        button.setMinimumWidth(0);
        button.setMinHeight(0);
        button.setMinimumHeight(0);
        button.setPadding(dp(14), 0, dp(14), 0);
        button.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        button.setTextSize(14.6f);
        button.setLetterSpacing(0.01f);
        return button;
    }

    private void applyButton(Button button, int fillColor, int textColor, Integer strokeColor,
            float strokeDp, int rippleColor) {
        button.setBackgroundTintList(null);
        button.setBackground(ripple(rippleColor, shape(fillColor, 15f, strokeColor, strokeDp)));
        button.setTextColor(textColor);
    }

    private void stylePrimary(Button button) {
        applyButton(button, color(R.color.action_fill), color(R.color.on_action),
                null, 0f, color(R.color.ripple_primary));
    }

    private void styleAccent(Button button) {
        applyButton(button, color(R.color.accent_soft), color(R.color.accent),
                null, 0f, color(R.color.ripple_accent));
    }

    private void styleSoft(Button button) {
        applyButton(button, color(R.color.surface_soft), color(R.color.text_primary),
                null, 0f, color(R.color.ripple_soft));
    }

    private void styleDanger(Button button) {
        applyButton(button, color(R.color.danger_surface), color(R.color.danger),
                null, 0f, color(R.color.ripple_danger));
    }

    private TextView labelView(String text) {
        TextView view = new TextView(this);
        view.setText(text);
        view.setTextSize(10.3f);
        view.setLetterSpacing(0.08f);
        view.setTextColor(color(R.color.text_tertiary));
        view.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        view.setIncludeFontPadding(false);
        return view;
    }

    private TextView valueView() {
        TextView view = new TextView(this);
        view.setTextSize(13.15f);
        view.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        view.setTextColor(color(R.color.text_primary));
        view.setLineSpacing(dp(2), 1.18f);
        view.setIncludeFontPadding(false);
        return view;
    }

    private LinearLayout card() {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(20), dp(20), dp(20), dp(20));
        card.setBackground(shape(color(R.color.surface_card), 24f, color(R.color.border_subtle), 1f));
        return card;
    }

    private LinearLayout sectionHeader(String index, String title) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        TextView number = new TextView(this);
        number.setText(index);
        number.setTextSize(10.3f);
        number.setLetterSpacing(0.12f);
        number.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        number.setTextColor(color(R.color.accent));
        number.setIncludeFontPadding(false);
        row.addView(number);
        TextView heading = new TextView(this);
        heading.setText(title);
        heading.setTextSize(15f);
        heading.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        heading.setTextColor(color(R.color.text_primary));
        heading.setIncludeFontPadding(false);
        LinearLayout.LayoutParams headingParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        headingParams.setMarginStart(dp(10));
        row.addView(heading, headingParams);
        return row;
    }

    private void addFull(LinearLayout parent, View child) {
        parent.addView(child, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
    }

    private void addWithTop(LinearLayout parent, View child, int topDp) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.topMargin = dp(topDp);
        parent.addView(child, params);
    }

    private void addCard(LinearLayout parent, View card, int topDp) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.topMargin = dp(topDp);
        parent.addView(card, params);
    }

    private void addButton(LinearLayout parent, Button button, int topDp, int heightDp) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(heightDp));
        params.topMargin = dp(topDp);
        parent.addView(button, params);
    }

    private void addDivider(LinearLayout parent, int topDp, int bottomDp) {
        View divider = new View(this);
        divider.setBackgroundColor(color(R.color.border_subtle));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, dp(1));
        params.topMargin = dp(topDp);
        params.bottomMargin = dp(bottomDp);
        parent.addView(divider, params);
    }

    private void buildUi() {
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setClipToPadding(true);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.setBackground(new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM,
                new int[] {color(R.color.app_background_start), color(R.color.app_background_end)}));
        setContentView(scroll);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(dp(22), dp(10), dp(22), dp(28));
        scroll.addView(root, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setMinimumHeight(dp(44));

        ImageView mark = new ImageView(this);
        mark.setImageResource(R.drawable.ic_brand_mark);
        mark.setScaleType(ImageView.ScaleType.FIT_CENTER);
        mark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams markParams = new LinearLayout.LayoutParams(dp(38), dp(38));
        markParams.setMarginStart(dp(-8));
        header.addView(mark, markParams);

        LinearLayout wordColumn = new LinearLayout(this);
        wordColumn.setOrientation(LinearLayout.VERTICAL);
        wordColumn.setGravity(Gravity.CENTER_VERTICAL);
        TextView wordmark = new TextView(this);
        wordmark.setText(R.string.app_wordmark);
        wordmark.setTextSize(10.4f);
        wordmark.setLetterSpacing(0.20f);
        wordmark.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        wordmark.setTextColor(color(R.color.text_primary));
        wordmark.setIncludeFontPadding(false);
        wordColumn.addView(wordmark);
        LinearLayout.LayoutParams wordParams = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        wordParams.setMarginStart(dp(4));
        header.addView(wordColumn, wordParams);

        TextView apiLabel = new TextView(this);
        apiLabel.setText("LSPOSED · 101");
        apiLabel.setTextSize(9.2f);
        apiLabel.setLetterSpacing(0.12f);
        apiLabel.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        apiLabel.setTextColor(color(R.color.text_tertiary));
        apiLabel.setIncludeFontPadding(false);
        apiLabel.setGravity(Gravity.END);
        header.addView(apiLabel);
        addWithTop(root, header, 0);

        TextView title = new TextView(this);
        title.setText("剪贴板同步");
        title.setTextSize(31f);
        title.setTypeface(Typeface.create("serif", Typeface.BOLD));
        title.setLetterSpacing(-0.015f);
        title.setTextColor(color(R.color.text_primary));
        title.setIncludeFontPadding(false);
        addWithTop(root, title, 10);

        TextView subtitle = new TextView(this);
        subtitle.setText("手机不必安装微信输入法，也能与已配对的电脑端\n（微信输入法或 wetype-paste 客户端）同步剪贴板文字和图片。");
        subtitle.setTextSize(13.3f);
        subtitle.setTextColor(color(R.color.text_secondary));
        subtitle.setLineSpacing(dp(3), 1.15f);
        subtitle.setIncludeFontPadding(false);
        addWithTop(root, subtitle, 8);

        LinearLayout statusCard = card();
        LinearLayout statusRow = new LinearLayout(this);
        statusRow.setOrientation(LinearLayout.HORIZONTAL);
        statusRow.setGravity(Gravity.CENTER_VERTICAL);
        statusRow.setMinimumHeight(dp(24));

        statusDot = new View(this);
        statusDot.setBackground(oval(color(R.color.status_idle)));
        LinearLayout.LayoutParams dotParams = new LinearLayout.LayoutParams(dp(8), dp(8));
        dotParams.setMarginEnd(dp(8));
        statusRow.addView(statusDot, dotParams);

        statusPillText = new TextView(this);
        statusPillText.setText("未启动");
        statusPillText.setTextSize(11.6f);
        statusPillText.setLetterSpacing(0.03f);
        statusPillText.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        statusPillText.setTextColor(color(R.color.text_secondary));
        statusPillText.setIncludeFontPadding(false);
        statusRow.addView(statusPillText);

        View spacer = new View(this);
        statusRow.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));

        pairedBadge = new TextView(this);
        pairedBadge.setTextSize(11.1f);
        pairedBadge.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        pairedBadge.setGravity(Gravity.CENTER);
        pairedBadge.setIncludeFontPadding(false);
        statusRow.addView(pairedBadge, new LinearLayout.LayoutParams(dp(56), dp(24)));
        statusCard.addView(statusRow, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        statusValue = new TextView(this);
        statusValue.setTextSize(27.2f);
        statusValue.setTypeface(Typeface.create("serif", Typeface.BOLD));
        statusValue.setTextColor(color(R.color.text_primary));
        statusValue.setIncludeFontPadding(false);
        addWithTop(statusCard, statusValue, 12);

        statusDetail = new TextView(this);
        statusDetail.setTextSize(13.15f);
        statusDetail.setTextColor(color(R.color.text_secondary));
        statusDetail.setLineSpacing(dp(3), 1.15f);
        statusDetail.setIncludeFontPadding(false);
        addWithTop(statusCard, statusDetail, 7);

        syncButton = makeButton("开始同步");
        stylePrimary(syncButton);
        syncButton.setOnClickListener(v -> {
            if (Prefs.isEnabled(this)) {
                stopSync();
            } else {
                startSync();
            }
            refreshUi();
        });
        addButton(statusCard, syncButton, 16, 50);
        retryButton = makeButton("重试启动");
        styleAccent(retryButton);
        retryButton.setVisibility(View.GONE);
        retryButton.setOnClickListener(view -> BootReceiver.startIfEnabled(this));
        addButton(statusCard, retryButton, 10, 48);

        addDivider(statusCard, 18, 0);

        LinearLayout deviceRow = new LinearLayout(this);
        deviceRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout localColumn = new LinearLayout(this);
        localColumn.setOrientation(LinearLayout.VERTICAL);
        localColumn.addView(labelView("本机设备"));
        localValue = valueView();
        localValue.setText("…");
        addWithTop(localColumn, localValue, 5);
        deviceRow.addView(localColumn, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        LinearLayout groupColumn = new LinearLayout(this);
        groupColumn.setOrientation(LinearLayout.VERTICAL);
        groupColumn.addView(labelView("设备组"));
        devicesValue = valueView();
        devicesValue.setText("尚未配对");
        addWithTop(groupColumn, devicesValue, 5);
        LinearLayout.LayoutParams groupParams = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        groupParams.setMarginStart(dp(12));
        deviceRow.addView(groupColumn, groupParams);
        addWithTop(statusCard, deviceRow, 14);
        addCard(root, statusCard, 20);

        LinearLayout connectCard = card();
        connectCard.addView(sectionHeader("02", "连接电脑"));

        pairingHint = new TextView(this);
        pairingHint.setTextSize(13.1f);
        pairingHint.setTextColor(color(R.color.text_secondary));
        pairingHint.setLineSpacing(dp(3), 1.15f);
        pairingHint.setIncludeFontPadding(false);
        addWithTop(connectCard, pairingHint, 10);

        pairingCodeBox = new LinearLayout(this);
        pairingCodeBox.setOrientation(LinearLayout.VERTICAL);
        pairingCodeBox.setGravity(Gravity.CENTER_HORIZONTAL);
        pairingCodeBox.setMinimumHeight(dp(104));
        pairingCodeBox.setPadding(dp(14), dp(14), dp(14), dp(14));
        pairingCodeBox.setBackground(shape(color(R.color.code_surface), 18f, null, 0f));
        TextView codeLabel = new TextView(this);
        codeLabel.setText("配对码");
        codeLabel.setTextSize(10.4f);
        codeLabel.setLetterSpacing(0.19f);
        codeLabel.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        codeLabel.setTextColor(color(R.color.text_secondary));
        codeLabel.setIncludeFontPadding(false);
        pairingCodeBox.addView(codeLabel);
        pairingCodeValue = new TextView(this);
        pairingCodeValue.setTextSize(36.5f);
        pairingCodeValue.setLetterSpacing(0.12f);
        pairingCodeValue.setTypeface(Typeface.create("monospace", Typeface.BOLD));
        pairingCodeValue.setTextColor(color(R.color.accent));
        pairingCodeValue.setGravity(Gravity.CENTER);
        pairingCodeValue.setIncludeFontPadding(false);
        addWithTop(pairingCodeBox, pairingCodeValue, 8);
        addWithTop(connectCard, pairingCodeBox, 14);

        requestButton = makeButton("生成配对码");
        styleAccent(requestButton);
        requestButton.setOnClickListener(v -> sendAction(SyncService.ACTION_REQUEST_CODE, null));
        addButton(connectCard, requestButton, 14, 50);

        joinRow = new LinearLayout(this);
        joinRow.setOrientation(LinearLayout.HORIZONTAL);
        joinRow.setGravity(Gravity.CENTER_VERTICAL);
        codeInput = createCodeInput();
        LinearLayout.LayoutParams inputParams = new LinearLayout.LayoutParams(
                0, dp(50), 1f);
        inputParams.setMarginEnd(dp(10));
        joinRow.addView(codeInput, inputParams);
        joinButton = makeButton("加入");
        stylePrimary(joinButton);
        joinButton.setOnClickListener(v -> submitJoinCode());
        joinRow.addView(joinButton, new LinearLayout.LayoutParams(dp(100), dp(50)));
        addWithTop(connectCard, joinRow, 12);

        confirmButton = makeButton("确认配对");
        stylePrimary(confirmButton);
        addButton(connectCard, confirmButton, 14, 50);

        cancelButton = makeButton("取消配对");
        styleSoft(cancelButton);
        cancelButton.setOnClickListener(v -> sendAction(SyncService.ACTION_CANCEL, null));
        addButton(connectCard, cancelButton, 10, 48);

        unpairButton = makeButton("选择设备解除配对");
        styleDanger(unpairButton);
        unpairButton.setOnClickListener(v -> selectPeer());
        addButton(connectCard, unpairButton, 14, 48);
        addCard(root, connectCard, 14);

        LinearLayout activityCard = card();
        activityCard.addView(sectionHeader("03", "最近动态"));
        addWithTop(activityCard, labelView("最近同步事件"), 12);
        eventValue = valueView();
        eventValue.setText("暂无");
        addWithTop(activityCard, eventValue, 5);
        addDivider(activityCard, 12, 0);
        addWithTop(activityCard, labelView("最近错误"), 12);
        errorValue = valueView();
        errorValue.setText("无");
        addWithTop(activityCard, errorValue, 5);
        addCard(root, activityCard, 14);

        TextView footer = new TextView(this);
        footer.setText("LSPosed API 101 · Android 10+\n文字上限 256 KiB · 图片上限 16 MiB");
        footer.setTextSize(10.6f);
        footer.setTextColor(color(R.color.text_tertiary));
        footer.setGravity(Gravity.CENTER);
        footer.setLineSpacing(dp(3), 1.15f);
        footer.setIncludeFontPadding(false);
        addWithTop(root, footer, 24);

        refreshUi();
    }

    private EditText createCodeInput() {
        EditText input = new EditText(this);
        input.setHint("6 位配对码");
        input.setTextSize(16f);
        input.setSingleLine(true);
        input.setInputType(InputType.TYPE_CLASS_NUMBER);
        input.setKeyListener(DigitsKeyListener.getInstance("0123456789"));
        input.setFilters(new InputFilter[] {new InputFilter.LengthFilter(6)});
        input.setImeOptions(EditorInfo.IME_ACTION_DONE);
        input.setGravity(Gravity.CENTER_VERTICAL);
        input.setPadding(dp(16), 0, dp(16), 0);
        input.setIncludeFontPadding(false);
        input.setTextColor(color(R.color.text_primary));
        input.setHintTextColor(color(R.color.text_tertiary));
        input.setBackgroundTintList(null);
        StateListDrawable background = new StateListDrawable();
        background.addState(new int[] {android.R.attr.state_focused},
                shape(color(R.color.input_fill), 14f, color(R.color.accent), 1.5f));
        background.addState(new int[] {},
                shape(color(R.color.input_fill), 14f, color(R.color.border_subtle), 1f));
        input.setBackground(background);
        input.setOnEditorActionListener((v, actionId, event) -> {
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                submitJoinCode();
                return true;
            }
            return false;
        });
        input.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
            }

            @Override
            public void afterTextChanged(Editable s) {
                refreshUi();
            }
        });
        return input;
    }

    @SuppressWarnings("deprecation")
    private void configureSystemBars() {
        boolean night = (getResources().getConfiguration().uiMode
                & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        Window window = getWindow();
        View decor = window.getDecorView();
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        window.setStatusBarContrastEnforced(false);
        window.setNavigationBarContrastEnforced(false);
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
            WindowInsetsController controller = window.getInsetsController();
            if (controller != null) {
                int lightBars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                        | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                controller.setSystemBarsAppearance(night ? 0 : lightBars, lightBars);
            }
        } else {
            int flags = View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
            if (!night) {
                flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
                        | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            }
            decor.setSystemUiVisibility(flags);
        }
    }

    @SuppressWarnings("deprecation")
    private void applyInsets() {
        View scroll = ((ViewGroup) findViewById(android.R.id.content)).getChildAt(0);
        final int baseLeft = scroll.getPaddingLeft();
        final int baseTop = scroll.getPaddingTop();
        final int baseRight = scroll.getPaddingRight();
        final int baseBottom = scroll.getPaddingBottom();
        scroll.setOnApplyWindowInsetsListener((view, insets) -> {
            int left;
            int top;
            int right;
            int bottom;
            boolean imeVisible;
            if (Build.VERSION.SDK_INT >= 30) {
                Insets bars = insets.getInsets(
                        WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                Insets ime = insets.getInsets(WindowInsets.Type.ime());
                left = bars.left;
                top = bars.top;
                right = bars.right;
                bottom = Math.max(bars.bottom, ime.bottom);
                imeVisible = ime.bottom > 0;
            } else {
                left = insets.getSystemWindowInsetLeft();
                top = insets.getSystemWindowInsetTop();
                right = insets.getSystemWindowInsetRight();
                bottom = insets.getSystemWindowInsetBottom();
                imeVisible = bottom > insets.getStableInsetBottom();
            }
            view.setPadding(baseLeft + left, baseTop + top, baseRight + right, baseBottom + bottom);
            if (imeVisible) {
                View focused = getCurrentFocus();
                if (focused != null) {
                    view.postDelayed(() -> focused.requestRectangleOnScreen(
                            new Rect(0, 0, focused.getWidth(), focused.getHeight()), true), 80);
                }
            }
            return insets;
        });
        scroll.requestApplyInsets();
    }

    private void startSync() {
        SyncRuntime.get().lastError = "";
        Prefs.setEnabled(this, true);
        BootReceiver.startIfEnabled(this);
    }

    private void stopSync() {
        Prefs.setEnabled(this, false);
        stopService(new Intent(this, SyncService.class));
    }

    private void selectPeer() {
        SyncRuntime.Group group = SyncRuntime.get().bus.group();
        if (group == null) {
            return;
        }
        String[] labels = new String[group.peers.length];
        for (int i = 0; i < group.peers.length; i++) {
            labels[i] = group.peers[i].label;
        }
        new AlertDialog.Builder(this)
                .setTitle("选择要移出设备组的设备")
                .setItems(labels, (dialog, index) -> confirmUnpair(group.peers[index]))
                .setNegativeButton("取消", null)
                .show();
    }

    private void confirmUnpair(SyncRuntime.Peer selected) {
        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("解除配对")
                .setMessage(getString(R.string.remove_device, selected.label))
                .setPositiveButton("解除配对",
                        (d, which) -> sendAction(SyncService.ACTION_UNPAIR, selected.token))
                .setNegativeButton("取消", null)
                .create();
        dialog.setOnShowListener(d -> {
            Button positive = dialog.getButton(AlertDialog.BUTTON_POSITIVE);
            if (positive != null) {
                positive.setTextColor(color(R.color.danger));
            }
        });
        dialog.show();
    }

    private void sendAction(String action, String argument) {
        Intent intent = new Intent(this, SyncService.class).setAction(action);
        if (argument != null) {
            intent.putExtra(SyncService.EXTRA_ARGUMENT, argument);
        }
        try {
            startForegroundService(intent);
        } catch (Throwable error) {
            SyncRuntime.get().lastError = "无法操作同步服务："
                    + (error.getMessage() == null ? error.getClass().getSimpleName() : error.getMessage());
            refreshUi();
        }
    }

    private void submitJoinCode() {
        String code = codeInput.getText().toString();
        if (code.matches("\\d{6}") && joinButton.isEnabled()) {
            sendAction(SyncService.ACTION_JOIN_CODE, code);
            codeInput.setText("");
        }
    }

    private void setEnabledAlpha(View view, boolean enabled) {
        view.setEnabled(enabled);
        view.setAlpha(enabled ? 1f : 0.42f);
    }

    private void updateSyncButton(boolean enabled) {
        if (lastSyncStyle != null && lastSyncStyle == enabled) {
            return;
        }
        lastSyncStyle = enabled;
        statusDot.setBackground(oval(color(enabled ? R.color.status_active : R.color.status_idle)));
        if (enabled) {
            syncButton.setText("停止同步");
            applyButton(syncButton, color(R.color.run_button_fill), color(R.color.text_primary),
                    color(R.color.run_button_border), 1f, color(R.color.ripple_soft));
        } else {
            syncButton.setText("开始同步");
            stylePrimary(syncButton);
        }
    }

    private void updatePairedBadge(boolean paired) {
        if (lastPairedStyle != null && lastPairedStyle == paired) {
            return;
        }
        lastPairedStyle = paired;
        pairedBadge.setText(paired ? "已配对" : "未配对");
        pairedBadge.setTextColor(color(paired ? R.color.success_text : R.color.text_secondary));
        pairedBadge.setBackground(shape(color(paired
                ? R.color.success_surface : R.color.surface_soft), 12f, null, 0f));
    }

    private void refreshUi() {
        SyncRuntime.Snapshot snapshot = SyncRuntime.get();
        boolean enabled = Prefs.isEnabled(this);
        boolean running = enabled && snapshot.serviceRunning;
        boolean active = running && snapshot.opened && snapshot.verified
                && !snapshot.reconnecting && !snapshot.waitingForUnlock;
        SyncRuntime.Group group = snapshot.bus.group();
        boolean paired = group != null;
        updateSyncButton(enabled);
        retryButton.setVisibility(enabled && !running && !snapshot.lastError.isEmpty()
                ? View.VISIBLE : View.GONE);
        updatePairedBadge(paired);

        if (running && !active) {
            statusValue.setText(snapshot.waitingForUnlock ? "等待开机后首次解锁"
                    : snapshot.reconnecting ? "正在重新连接…" : snapshot.status);
            statusDetail.setText(snapshot.waitingForUnlock ? getString(R.string.lock_policy)
                    : "连接就绪后才能同步。可随时点下方按钮停止服务和自动重试。");
            statusPillText.setText("服务运行中 · 未就绪");
        } else if (active) {
            statusValue.setText(snapshot.status);
            statusDetail.setText(paired ? getString(R.string.lock_policy)
                    : "同步服务已就绪，完成配对后即可双向同步。");
            statusPillText.setText(paired ? "已配对 · 同步中" : "服务已就绪");
        } else if (enabled) {
            boolean starting = snapshot.lastError.isEmpty();
            statusValue.setText(starting ? "正在启动同步…" : "同步启动失败");
            statusDetail.setText(starting ? getString(R.string.lock_policy)
                    : "请检查系统自启动和后台运行权限，然后点“重试启动”。");
            statusPillText.setText("已开启 · 服务未就绪");
        } else {
            statusValue.setText("未启动");
            statusDetail.setText("已关闭同步和开机自启。点“开始同步”可重新开启。");
            statusPillText.setText("未启动");
        }

        localValue.setText(snapshot.localName.isEmpty()
                ? (active ? "尚未读取到本机设备信息" : "尚未连接核心")
                : snapshot.localName);
        StringBuilder devices = new StringBuilder();
        if (group != null) {
            for (SyncRuntime.Peer peer : group.peers) {
                if (devices.length() > 0) {
                    devices.append('\n');
                }
                devices.append(peer.label);
            }
        }
        devicesValue.setText(paired ? devices : "尚未配对");
        eventValue.setText(snapshot.lastEvent.isEmpty() ? "暂无" : snapshot.lastEvent);
        eventValue.setTextColor(color(snapshot.lastEvent.isEmpty()
                ? R.color.text_tertiary : R.color.text_primary));
        errorValue.setText(snapshot.lastError.isEmpty() ? "无" : snapshot.lastError);
        errorValue.setTextColor(color(snapshot.lastError.isEmpty()
                ? R.color.text_tertiary : R.color.danger));

        SyncRuntime.Confirmation shown = active ? snapshot.confirmation : null;
        if (displayedConfirmation != shown) {
            // Never retarget an already queued tap to a replacement request.
            confirmButton.cancelPendingInputEvents();
            confirmButton.setPressed(false);
            confirmButton.setOnClickListener(shown == null ? null : v -> {
                confirmButton.setEnabled(false);
                sendAction(SyncService.ACTION_CONFIRM, shown.token);
            });
            displayedConfirmation = shown;
        }
        boolean pairingBusy = snapshot.pairingActive || shown != null;
        requestButton.setVisibility(paired || pairingBusy ? View.GONE : View.VISIBLE);
        setEnabledAlpha(requestButton, active && !paired && !pairingBusy);

        boolean showCode = active && !snapshot.pairingCode.isEmpty() && shown == null;
        pairingCodeBox.setVisibility(showCode ? View.VISIBLE : View.GONE);
        pairingCodeValue.setText(showCode ? snapshot.pairingCode : "");

        if (shown != null) {
            pairingHint.setText(getString(R.string.pairing_confirm_hint, shown.label));
        } else if (snapshot.pairingActive && snapshot.pairingCode.isEmpty()) {
            pairingHint.setText("等待电脑端确认本次加入请求…");
        } else if (snapshot.pairingActive) {
            pairingHint.setText("请在电脑端（微信输入法或 wetype-paste 客户端）输入下方的 6 位配对码。配对码过期后请重新生成。");
        } else if (paired) {
            pairingHint.setText("已加入同一设备组，剪贴板文字和图片会自动同步。");
        } else if (!active) {
            pairingHint.setText("先开启同步服务，再与电脑配对。");
        } else {
            pairingHint.setText("尚未配对。任选一端生成配对码，在另一端输入并确认。");
        }

        boolean showJoin = active && !paired && !pairingBusy;
        joinRow.setVisibility(showJoin ? View.VISIBLE : View.GONE);
        codeInput.setEnabled(showJoin);
        codeInput.setAlpha(showJoin ? 1f : 0.55f);
        setEnabledAlpha(joinButton, showJoin && codeInput.getText().toString().matches("\\d{6}"));

        confirmButton.setVisibility(shown != null ? View.VISIBLE : View.GONE);
        setEnabledAlpha(confirmButton, active && shown != null);
        cancelButton.setVisibility(pairingBusy ? View.VISIBLE : View.GONE);
        setEnabledAlpha(cancelButton, active && pairingBusy);
        unpairButton.setVisibility(paired && !pairingBusy ? View.VISIBLE : View.GONE);
        setEnabledAlpha(unpairButton, active && paired && !pairingBusy);
    }
}
