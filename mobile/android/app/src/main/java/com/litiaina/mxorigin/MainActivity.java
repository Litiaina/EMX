package com.litiaina.mxorigin;

import android.annotation.SuppressLint;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Typeface;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.net.http.SslError;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.inputmethod.EditorInfo;
import android.webkit.CookieManager;
import android.webkit.SslErrorHandler;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebStorage;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;


import androidx.activity.ComponentActivity;
import androidx.activity.OnBackPressedCallback;
import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;

import java.net.URI;
import java.util.Arrays;

public final class MainActivity extends ComponentActivity {
    private static final String SERVER_KEY = "workspace_address";

    private SharedPreferences preferences;
    private WorkspaceAddress workspace;
    private WebView browser;
    private ProgressBar progress;
    private TextView connectionMessage;
    private Button retry;
    private ValueCallback<Uri[]> fileSelection;
    private boolean navigationFailed;
    private final ActivityResultLauncher<Intent> filePicker = registerForActivityResult(
            new ActivityResultContracts.StartActivityForResult(),
            result -> receiveSelection(result.getResultCode(), result.getData()));

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                if (browser != null && !navigationFailed && browser.canGoBack()) {
                    browser.goBack();
                } else {
                    finish();
                }
            }
        });
        preferences = getSharedPreferences("workspace", MODE_PRIVATE);
        String saved = preferences.getString(SERVER_KEY, "");
        WorkspaceAddress address = WorkspaceAddress.parse(saved);
        if (address == null) {
            showConnectionForm(saved);
        } else {
            openWorkspace(address);
        }
    }

    private LinearLayout root() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets bars = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                return WindowInsets.CONSUMED;
            }
            return insets;
        });
        return root;
    }

    private int dp(float value) {
        return Math.round(getResources().getDisplayMetrics().density * value);
    }

    private Button button(String title, View.OnClickListener onClick) {
        Button button = new Button(this);
        button.setText(title);
        button.setAllCaps(false);
        button.setOnClickListener(onClick);
        return button;
    }

    private TextView text(String value, int size) {
        TextView text = new TextView(this);
        text.setText(value);
        text.setTextSize(size);
        return text;
    }

    private void showConnectionForm(String initial) {
        LinearLayout shell = root();
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        shell.addView(scroll, new LinearLayout.LayoutParams(-1, -1));
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setGravity(Gravity.CENTER_VERTICAL);
        form.setPadding(dp(24), dp(24), dp(24), dp(24));
        scroll.addView(form);

        ImageView icon = new ImageView(this);
        icon.setImageResource(R.drawable.mx_origin_icon);
        icon.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        form.addView(icon, new LinearLayout.LayoutParams(dp(56), dp(56)));
        TextView heading = text(getString(R.string.app_name), 30);
        heading.setTypeface(heading.getTypeface(), Typeface.BOLD);
        if (Build.VERSION.SDK_INT >= 28) heading.setAccessibilityHeading(true);
        form.addView(heading);
        form.addView(text("Connect to your organization’s workspace.", 16));

        TextView label = text("HTTPS server address", 14);
        label.setPadding(0, dp(24), 0, 0);
        EditText address = new EditText(this);
        address.setId(View.generateViewId());
        address.setSingleLine(true);
        address.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        address.setImeOptions(EditorInfo.IME_ACTION_GO);
        address.setHint("https://workspace.example.org");
        address.setText(initial);
        label.setLabelFor(address.getId());
        form.addView(label);
        form.addView(address, new LinearLayout.LayoutParams(-1, -2));

        TextView message = text(getString(R.string.server_address_help), 14);
        message.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        form.addView(message);
        Runnable connect = () -> {
            WorkspaceAddress next = WorkspaceAddress.parse(address.getText().toString());
            if (next == null) {
                message.setText(R.string.invalid_server);
                address.requestFocus();
                return;
            }
            preferences.edit().putString(SERVER_KEY, next.home()).apply();
            openWorkspace(next);
        };
        address.setOnEditorActionListener((view, action, event) -> {
            if (action != EditorInfo.IME_ACTION_GO) return false;
            connect.run();
            return true;
        });
        form.addView(button("Connect", view -> connect.run()));
        form.setFocusableInTouchMode(true);
        form.requestFocus();
        setContentView(shell);
    }

    // The Origin interface requires JavaScript. Top-level navigation is bound
    // to the configured HTTPS origin, with local file access and mixed content disabled.
    @SuppressLint("SetJavaScriptEnabled")
    private void openWorkspace(WorkspaceAddress address) {
        workspace = address;
        LinearLayout shell = root();
        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(dp(8), 0, dp(8), 0);
        TextView server = text(address.display(), 14);
        server.setSingleLine(true);
        server.setEllipsize(android.text.TextUtils.TruncateAt.END);
        header.addView(server, new LinearLayout.LayoutParams(0, -2, 1));
        header.addView(button("Server", view -> confirmChangeServer()));
        shell.addView(header, new LinearLayout.LayoutParams(-1, -2));

        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setMax(100);
        progress.setContentDescription("Loading workspace");
        shell.addView(progress, new LinearLayout.LayoutParams(-1, dp(3)));
        connectionMessage = text("", 14);
        connectionMessage.setPadding(dp(16), dp(8), dp(16), dp(4));
        connectionMessage.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        connectionMessage.setVisibility(View.GONE);
        shell.addView(connectionMessage);
        retry = button("Retry", view -> loadHome());
        retry.setVisibility(View.GONE);
        shell.addView(retry);

        browser = new WebView(this);
        browser.setBackgroundColor(Color.TRANSPARENT);
        WebSettings settings = browser.getSettings();
        // Only organization-selected HTTPS pages can enter the workspace WebView.
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        CookieManager.getInstance().setAcceptThirdPartyCookies(browser, false);
        browser.setWebViewClient(new WorkspaceNavigation());
        browser.setWebChromeClient(new WorkspaceChrome());
        shell.addView(browser, new LinearLayout.LayoutParams(-1, 0, 1));
        setContentView(shell);
        loadHome();
    }

    private void loadHome() {
        navigationFailed = false;
        connectionMessage.setVisibility(View.GONE);
        retry.setVisibility(View.GONE);
        browser.setVisibility(View.VISIBLE);
        browser.loadUrl(workspace.home());
    }

    private void connectionFailed(String message) {
        navigationFailed = true;
        progress.setVisibility(View.GONE);
        browser.setVisibility(View.INVISIBLE);
        connectionMessage.setText(message);
        connectionMessage.setVisibility(View.VISIBLE);
        retry.setVisibility(View.VISIBLE);
    }

    private void confirmChangeServer() {
        new AlertDialog.Builder(this)
                .setTitle("Change server?")
                .setMessage("This closes the current workspace. Save your work before changing servers.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Change server", (dialog, which) -> {
                    String previous = workspace.home();
                    preferences.edit().remove(SERVER_KEY).apply();
                    destroyBrowser();
                    WebStorage.getInstance().deleteAllData();
                    CookieManager.getInstance().removeAllCookies(null);
                    showConnectionForm(previous);
                }).show();
    }

    private void destroyBrowser() {
        completeSelection(null);
        if (browser == null) return;
        browser.stopLoading();
        ((ViewGroup) browser.getParent()).removeView(browser);
        browser.destroy();
        browser = null;
    }

    @Override
    protected void onDestroy() {
        destroyBrowser();
        super.onDestroy();
    }

    private final class WorkspaceNavigation extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            Uri navigation = request.getUrl();
            URI https = WorkspaceAddress.parseHttps(navigation.toString());
            if (!request.isForMainFrame()) {
                String scheme = navigation.getScheme();
                return https == null && !"blob".equals(scheme) && !"about".equals(scheme);
            }
            if (workspace.contains(https)) return false;
            if (request.isRedirect() && view == browser) {
                connectionFailed("The workspace redirected to a different server. Check the workspace address.");
            } else if (https != null && request.hasGesture()) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, navigation));
                } catch (ActivityNotFoundException ignored) {
                    // The workspace remains open when no browser can handle the link.
                }
            }
            return true;
        }

        @Override
        public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (view == browser && request.isForMainFrame() && !navigationFailed) {
                connectionFailed(switch (error.getErrorCode()) {
                    case ERROR_FAILED_SSL_HANDSHAKE -> getString(R.string.server_tls_error);
                    case ERROR_HOST_LOOKUP -> "Couldn’t find the workspace address. Check the hostname and your network.";
                    default -> "Couldn’t reach the workspace. Check the HTTPS port and your network, then retry.";
                });
            }
        }

        @Override
        public void onReceivedHttpError(WebView view, WebResourceRequest request, WebResourceResponse response) {
            if (view == browser && request.isForMainFrame()) {
                connectionFailed("The server returned HTTP " + response.getStatusCode() + " for the workspace.");
            }
        }

        @Override
        public void onReceivedSslError(WebView view, SslErrorHandler handler, SslError error) {
            handler.cancel();
            if (view == browser && workspace.contains(WorkspaceAddress.parseHttps(error.getUrl()))) {
                connectionFailed(getString(R.string.server_tls_error));
            }
        }
    }

    private final class WorkspaceChrome extends WebChromeClient {
        @Override
        public void onProgressChanged(WebView view, int percent) {
            if (view != browser || navigationFailed) return;
            progress.setProgress(percent);
            progress.setVisibility(percent == 100 ? View.GONE : View.VISIBLE);
        }

        @Override
        public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
            completeSelection(null);
            fileSelection = callback;
            if (view != browser || !workspace.contains(WorkspaceAddress.parseHttps(view.getUrl()))
                    || (params.getMode() != FileChooserParams.MODE_OPEN
                        && params.getMode() != FileChooserParams.MODE_OPEN_MULTIPLE)) {
                completeSelection(null);
                return true;
            }
            try {
                filePicker.launch(params.createIntent());
            } catch (ActivityNotFoundException ignored) {
                completeSelection(null);
            }
            return true;
        }
    }

    private void receiveSelection(int result, Intent data) {
        Uri[] chosen = WebChromeClient.FileChooserParams.parseResult(result, data);
        if (chosen != null) {
            chosen = Arrays.stream(chosen)
                    .filter(uri -> "content".equals(uri.getScheme()) && uri.getAuthority() != null)
                    .toArray(Uri[]::new);
        }
        completeSelection(chosen == null || chosen.length == 0 ? null : chosen);
    }

    private void completeSelection(Uri[] files) {
        ValueCallback<Uri[]> callback = fileSelection;
        fileSelection = null;
        if (callback != null) callback.onReceiveValue(files);
    }
}
