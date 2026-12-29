// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.mobile;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.InputFilter;
import android.text.InputType;
import android.util.AtomicFile;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.widget.*;
import java.io.*;
import java.net.HttpURLConnection;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONObject;

/**
 * Shared native anonymous issue reporter with parameterized route and default action.
 * Diagnostics are off by default and require explicit user opt-in.
 *
 * Each app gives the public key of its own issue service, in its manifest ({@link #META_PUBLIC_KEY}) or its
 * {@link Config}: there is none by default, and without one nothing is sent.
 */
public final class IssueReport {
    public static final String META_REPORT_ROUTE = "org.moqui.mobile.REPORT_ROUTE";
    public static final String META_DEFAULT_ACTION = "org.moqui.mobile.REPORT_DEFAULT_ACTION";
    public static final String META_DIRECTORY_ACTION = "org.moqui.mobile.REPORT_DIRECTORY_ACTION";
    public static final String META_PUBLIC_KEY = "org.moqui.mobile.REPORT_PUBLIC_KEY";

    public static final String DEFAULT_DIRECTORY_ACTION = "org.moqui.mobile.REPORT_DIRECTORY";
    public static final String DEFAULT_ACTION_FALLBACK = "app.action.retry";
    public static final boolean DEFAULT_DIAGNOSTICS_ENABLED = false;

    private static final String ALIAS = "issue-report-v1";
    private static final String ENABLED = "report-telemetry";
    private static final String TAG = "IssueReport";
    static final String NO_KEY_LOG = "No reports are sent: this app gives no usable public key of its issue service. Set the "
        + "manifest meta-data " + META_PUBLIC_KEY + " (or IssueReport.Config publicKey) to an EC public key, X.509 in base64.";
    static final String NO_KEY_TEXT = "This app is not set up to send reports.";
    static final String NO_ROUTE_TEXT = "Issue service unavailable. Update your apps and reopen this form.";
    /** Where the developer is told; a test's own. */
    static java.util.function.Consumer<String> log = text -> android.util.Log.e(TAG, text);

    /** Four distinct delivery outcomes for anonymous report submission. */
    public enum DeliveryOutcome {
        /** Server returned HTTP 200 with a valid accepted receipt matching operationId. */
        ACCEPTED,
        /** Server actively rejected the request (non-200 HTTP status or accepted=false). */
        REJECTED,
        /** Network, TLS, DNS, or timeout error before receiving a response. */
        UNREACHABLE,
        /** HTTP 200 returned malformed, oversized, NUL-containing, or mismatched receipt data. */
        INVALID_RECEIPT
    }

    /** Parameterized configuration supplied by the host app or manifest meta-data. */
    public static final class Config {
        public final String reportRoute;
        public final String defaultAction;
        public final String directoryAction;
        /** The issue service's EC public key (X.509, base64), empty for none: then nothing is sent. */
        public final String publicKey;

        /** Whether directoryAction was given; not, it is the default. */
        final boolean directoryGiven;

        /** With no key and no directory action: {@link #configure} keeps those the manifest gave. */
        public Config(String reportRoute, String defaultAction) {
            this(reportRoute, defaultAction, null, "");
        }

        public Config(String reportRoute, String defaultAction, String directoryAction, String publicKey) {
            this.reportRoute = normalizeRouteSlug(reportRoute);
            this.defaultAction = normalizeAction(defaultAction);
            this.directoryGiven = directoryAction != null && !directoryAction.trim().isEmpty();
            this.directoryAction = directoryGiven ? directoryAction.trim() : DEFAULT_DIRECTORY_ACTION;
            this.publicKey = publicKey == null ? "" : publicKey.trim();
        }

        private static String normalizeRouteSlug(String value) {
            if (value == null) return "";
            String trimmed = value.trim();
            while (trimmed.startsWith("/")) trimmed = trimmed.substring(1);
            return trimmed;
        }

        private static String normalizeAction(String value) {
            if (value == null) return DEFAULT_ACTION_FALLBACK;
            String trimmed = value.trim();
            return trimmed.matches("[a-z][a-z0-9._-]{1,63}") ? trimmed : DEFAULT_ACTION_FALLBACK;
        }
    }

    private static final ExecutorService IO = Executors.newSingleThreadExecutor();
    private static final Diagnostics recorder = new Diagnostics(DEFAULT_ACTION_FALLBACK);
    private static volatile Config config = new Config("", DEFAULT_ACTION_FALLBACK);
    private static volatile Context application;
    private static volatile long revision;

    static long now() { return System.nanoTime() / 1000000L; }

    /**
     * Use `next`, before {@link #initialize} or after it. A public key or directory action it does not give stays as it is
     * known, from the manifest or an earlier call; null takes everything back.
     */
    public static synchronized void configure(Config next) {
        config = next == null ? new Config("", DEFAULT_ACTION_FALLBACK)
            : new Config(next.reportRoute, next.defaultAction,
                next.directoryGiven ? next.directoryAction : config.directoryAction,
                next.publicKey.isEmpty() ? config.publicKey : next.publicKey);
        recorder.setDefaultAction(config.defaultAction);
    }

    public static Config currentConfig() { return config; }

    public static boolean defaultDiagnosticsEnabled() { return DEFAULT_DIAGNOSTICS_ENABLED; }

    public static synchronized void initialize(Context host) {
        if (application != null) return;
        Context app = host.getApplicationContext();
        if (app == null) return;
        application = app;
        loadManifestConfig(app);
        loadPreference(app);
    }

    private static void loadManifestConfig(Context app) {
        try {
            ApplicationInfo info = app.getPackageManager()
                .getApplicationInfo(app.getPackageName(), PackageManager.GET_META_DATA);
            Bundle meta = info != null ? info.metaData : null;
            if (meta == null) return;
            String route = meta.getString(META_REPORT_ROUTE, config.reportRoute);
            String action = meta.getString(META_DEFAULT_ACTION, config.defaultAction);
            String dirAction = meta.getString(META_DIRECTORY_ACTION, config.directoryAction);
            String key = meta.getString(META_PUBLIC_KEY, config.publicKey);
            configure(new Config(route, action, dirAction, key));
        } catch (Exception ignored) { /* keep existing programmatic config */ }
    }

    private static synchronized void loadPreference(Context app) {
        long ticket = ++revision;
        IO.execute(() -> {
            try {
                android.content.SharedPreferences prefs = app.getSharedPreferences("report-form", 0);
                String url = bundled(app);
                boolean enabled = prefs.getBoolean(ENABLED, DEFAULT_DIAGNOSTICS_ENABLED);
                synchronized (IssueReport.class) {
                    if (revision == ticket) recorder.reports(enabled, url, now());
                }
            } catch (RuntimeException locked) {
                synchronized (IssueReport.class) { if (revision == ticket) application = null; }
            }
        });
    }

    public static synchronized void stopSharing() {
        recorder.stop();
        if (application != null) loadPreference(application);
    }

    public static void trace(String code) {
        long token = recorder.record(code, now());
        if (token >= 0) new android.os.Handler(android.os.Looper.getMainLooper())
            .postDelayed(() -> IO.execute(() -> recorder.flush(token)), 5000);
    }

    static String endpoint(String url) {
        java.net.URI route = java.net.URI.create(url);
        String path = route.getPath();
        return route.resolve(path.substring(0, path.indexOf('/', 1)) + "/-/do/submitReport").toString();
    }

    static JSONObject packet(String url, String format) throws Exception {
        String path = java.net.URI.create(url).getPath();
        return new JSONObject()
            .put("format", format)
            .put("project", path.substring(path.indexOf('/', 1) + 1, path.indexOf("/-/issues/report")))
            .put("confidential", true);
    }

    private final Activity host;
    private final EditText body;
    private final TextView status;
    private final AlertDialog dialog;
    private final Switch telemetry;
    private long captured;
    private boolean configuring;
    private String preview = "";
    private String destination;
    private String operation, previous;
    private boolean sending;
    private final Button submit;

    public static void add(Activity host, PopupMenu menu) {
        menu.getMenu().add("Report an issue").setOnMenuItemClickListener(item -> { show(host); return true; });
    }

    public static Button menu(Activity host) {
        initialize(host);
        Button trigger = new Button(host, null, android.R.attr.borderlessButtonStyle);
        trigger.setText("\u22ee");
        trigger.setTextSize(24);
        trigger.setPadding(0, 0, 0, 0);
        trigger.setContentDescription("More options");
        int width = Math.round(48 * host.getResources().getDisplayMetrics().density);
        trigger.setMinWidth(width);
        trigger.setMinimumWidth(width);
        trigger.setMinHeight(width);
        trigger.setMinimumHeight(width);
        trigger.setFilterTouchesWhenObscured(true);
        trigger.setOnClickListener(view -> {
            PopupMenu popup = new PopupMenu(host, view, Gravity.END);
            add(host, popup);
            popup.show();
        });
        return trigger;
    }

    public static void show(Activity host) {
        if (host.isFinishing() || host.isDestroyed()) return;
        initialize(host);
        new IssueReport(host);
    }

    private IssueReport(Activity owner) {
        host = owner;
        IO.execute(() -> new AtomicFile(new File(owner.getNoBackupFilesDir(), ALIAS)).delete());
        AlertDialog.Builder builder = new AlertDialog.Builder(host);
        Context context = builder.getContext();
        ScrollView scroll = new ScrollView(context);
        LinearLayout form = new LinearLayout(context);
        form.setOrientation(LinearLayout.VERTICAL);
        int pad = Math.round(20 * context.getResources().getDisplayMetrics().density);
        form.setPadding(pad, pad, pad, pad);
        scroll.addView(form);
        boolean dark = (context.getResources().getConfiguration().uiMode & 48) == 32;
        int ink = dark ? 0xffe7f3f3 : 0xff172b35;
        int muted = dark ? 0xffb4c8c8 : 0xff48606b;
        int paper = dark ? 0xff16292e : 0xfffafcfc;
        int teal = dark ? 0xff88dfd2 : 0xff006d68;
        int line = dark ? 0xff465e61 : 0xffb5caca;
        form.setBackgroundColor(paper);
        TextView heading = new TextView(context);
        heading.setText("Report an issue");
        heading.setTextSize(24);
        heading.setTextColor(ink);
        heading.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        if (Build.VERSION.SDK_INT >= 28) heading.setAccessibilityHeading(true);
        form.addView(heading);
        TextView note = new TextView(context);
        note.setText("Leave out personal details and passwords.");
        note.setTextColor(muted);
        note.setTextSize(14);
        note.setPadding(0, pad / 3, 0, pad);
        form.addView(note);
        body = field(form, "What went wrong?", 4000, true);
        body.setTextColor(ink);
        body.setHintTextColor(muted);
        body.setTextSize(17);
        body.setPadding(pad * 2 / 3, pad * 2 / 3, pad * 2 / 3, pad * 2 / 3);
        body.setBackground(surface(paper, line, pad));
        body.setMaxLines(7);
        body.setVerticalScrollBarEnabled(true);
        status = new TextView(context);
        status.setTextColor(muted);
        status.setPadding(0, pad / 2, 0, 0);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        form.addView(status);
        telemetry = new Switch(context);
        telemetry.setText("Include recent app actions");
        telemetry.setTextColor(ink);
        telemetry.setMinHeight(pad * 3);
        telemetry.setVisibility(View.GONE);
        form.addView(telemetry);
        TextView details = new TextView(context);
        details.setTextColor(muted);
        details.setVisibility(View.GONE);
        form.addView(details);
        Button inspect = action(form, "Show details", v -> {
            boolean open = details.getVisibility() != View.VISIBLE;
            telemetry.setVisibility(open || !preview.isEmpty() ? View.VISIBLE : View.GONE);
            details.setVisibility(open ? View.VISIBLE : View.GONE);
            ((Button) v).setText(open ? "Hide details" : "Show details");
        });
        inspect.setVisibility(View.GONE);
        telemetry.setOnCheckedChangeListener((button, checked) -> {
            if (configuring) return;
            synchronized (IssueReport.class) {
                revision++;
                host.getSharedPreferences("report-form", 0).edit().putBoolean(ENABLED, checked).apply();
                recorder.reports(checked, destination, now());
            }
            if (!checked) {
                preview = "";
                details.setText("");
                details.setVisibility(View.GONE);
                inspect.setText("Show details");
                telemetry.setText("Include actions in future reports");
            }
        });
        submit = action(form, "Send", v -> submitReport());
        submit.setBackground(surface(teal, teal, pad));
        submit.setTextColor(paper);
        LinearLayout panel = new LinearLayout(context);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setBackgroundColor(paper);
        panel.addView(scroll, new LinearLayout.LayoutParams(-1, -2, 1f));
        form.removeView(submit);
        LinearLayout.LayoutParams footer = new LinearLayout.LayoutParams(-1, -2);
        footer.setMargins(pad, 0, pad, pad / 2);
        panel.addView(submit, footer);
        dialog = builder.setView(panel).setNegativeButton("Cancel", null).create();
        dialog.setOnDismissListener(ignored -> {
            preview = "";
            previous = operation = null;
            body.getText().clear();
        });
        if (Build.VERSION.SDK_INT >= 26) scroll.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        if (Build.VERSION.SDK_INT >= 29) scroll.setImportantForContentCapture(View.IMPORTANT_FOR_CONTENT_CAPTURE_NO_EXCLUDE_DESCENDANTS);
        submit.setEnabled(false);
        dialog.show();
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        IO.execute(() -> {
            String route = bundled(owner);
            owner.runOnUiThread(() -> {
                if (!dialog.isShowing()) return;
                destination = route;
                if (route == null) {
                    status.setText(unavailable(config));
                    return;
                }
                status.setText("Anonymous report to " + Uri.parse(route).getHost());
                boolean enabled = owner.getSharedPreferences("report-form", 0)
                    .getBoolean(ENABLED, DEFAULT_DIAGNOSTICS_ENABLED);
                if (enabled && !recorder.matches(recorder.version(), route, now())) recorder.reports(true, route, now());
                captured = recorder.version();
                preview = enabled ? recorder.snapshot(route, now()) : "";
                configuring = true;
                telemetry.setChecked(enabled);
                configuring = false;
                if (!preview.isEmpty()) {
                    details.setText(describe(preview));
                    inspect.setVisibility(View.VISIBLE);
                    telemetry.setVisibility(View.VISIBLE);
                } else {
                    telemetry.setText("Include actions in future reports");
                    details.setText("No recent activity attached.");
                    inspect.setVisibility(View.VISIBLE);
                }
                submit.setEnabled(true);
            });
        });
    }

    static String subject(String detail) {
        String first = detail.split("[\\r\\n]", 2)[0];
        return first.substring(0, first.offsetByCodePoints(0, Math.min(80, first.codePointCount(0, first.length()))));
    }

    /** Why the form cannot send, as the person reads it. */
    static String unavailable(Config cfg) { return publicKey(cfg.publicKey) == null ? NO_KEY_TEXT : NO_ROUTE_TEXT; }

    /** The key of the issue service, null for none or one that is no EC public key. */
    private static java.security.PublicKey publicKey(String key) {
        if (key == null || key.trim().isEmpty()) return null;
        try {
            return java.security.KeyFactory.getInstance("EC").generatePublic(
                new java.security.spec.X509EncodedKeySpec(java.util.Base64.getDecoder().decode(key.trim())));
        } catch (Exception invalid) { return null; }
    }

    /** Whether the app gave its issue service's key; the developer is told when it did not. */
    private static boolean keyed() {
        if (publicKey(config.publicKey) != null) return true;
        log.accept(NO_KEY_LOG);
        return false;
    }

    static String outcomeMessage(DeliveryOutcome outcome) {
        if (outcome == null) return "Could not send. Retry.";
        switch (outcome) {
        case ACCEPTED: return "Report submitted";
        case REJECTED: return "The issue service rejected this report. Retry later.";
        case INVALID_RECEIPT: return "Unrecognized confirmation from the issue service. Retry.";
        case UNREACHABLE:
        default: return "Could not reach the issue service. Check your connection and retry.";
        }
    }

    private void submitReport() {
        if (sending || destination == null) return;
        String text = body.getText().toString().trim();
        if (text.isEmpty()) { body.setError("Describe the problem"); return; }
        try {
            String url = endpoint(destination);
            JSONObject data = packet(destination, "local.issue.v1").put("title", subject(text)).put("body", text);
            if (telemetry.isChecked() && !preview.isEmpty() && recorder.matches(captured, destination, now()))
                data.put("evidence", new JSONObject(preview));
            String content = url + data.toString();
            if (!content.equals(previous)) {
                operation = UUID.randomUUID().toString();
                previous = content;
            }
            String id = operation;
            String json = data.put("operationId", id).toString();
            busy(true);
            IO.execute(() -> {
                DeliveryOutcome outcome = deliver(url, json, id, -1);
                host.runOnUiThread(() -> {
                    if (!dialog.isShowing()) return;
                    if (outcome == DeliveryOutcome.ACCEPTED) {
                        dialog.dismiss();
                        Toast.makeText(host, outcomeMessage(outcome), Toast.LENGTH_SHORT).show();
                    } else {
                        busy(false);
                        status.setText(outcomeMessage(outcome));
                    }
                });
            });
        } catch (Exception error) {
            busy(false);
            status.setText("Could not send. Retry.");
        }
    }

    private void busy(boolean value) {
        sending = value;
        submit.setEnabled(!value);
        body.setEnabled(!value);
        telemetry.setEnabled(!value);
        submit.setText(value ? "Sending\u2026" : "Retry");
    }

    private static android.graphics.drawable.GradientDrawable surface(int color, int border, int pad) {
        android.graphics.drawable.GradientDrawable shape = new android.graphics.drawable.GradientDrawable();
        shape.setColor(color);
        shape.setStroke(Math.max(1, pad / 14), border);
        shape.setCornerRadius(pad / 2f);
        return shape;
    }

    private EditText field(LinearLayout parent, String label, int limit, boolean multi) {
        EditText field = new EditText(parent.getContext());
        field.setHint(label);
        field.setSaveEnabled(false);
        field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS |
            (multi ? InputType.TYPE_TEXT_FLAG_MULTI_LINE : 0));
        field.setImeOptions(android.view.inputmethod.EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        field.setMinLines(multi ? 3 : 1);
        field.setGravity(Gravity.TOP | Gravity.START);
        field.setFilters(new InputFilter[]{new InputFilter.LengthFilter(limit)});
        parent.addView(field);
        return field;
    }

    private Button action(LinearLayout form, String label, View.OnClickListener listener) {
        Button button = new Button(form.getContext());
        button.setText(label);
        button.setMinHeight(Math.round(48 * form.getResources().getDisplayMetrics().density));
        button.setAllCaps(false);
        button.setFilterTouchesWhenObscured(true);
        button.setOnClickListener(listener);
        form.addView(button);
        return button;
    }

    private String describe(String data) {
        StringBuilder out = new StringBuilder();
        try {
            org.json.JSONArray rows = new JSONObject(data).getJSONArray("events");
            for (int i = 0; i < rows.length(); i++) {
                JSONObject row = rows.getJSONObject(i);
                out.append("\n").append(row.getString("action")).append(" \u00b7 ").append(row.getString("step"))
                    .append(" \u00b7 ").append(row.getString("outcome")).append(" +").append(row.getInt("ms")).append(" ms");
            }
        } catch (Exception ignored) { return "Unavailable"; }
        return out.toString();
    }

    static boolean send(String endpoint, String json, String id) {
        return deliver(endpoint, json, id, -1) == DeliveryOutcome.ACCEPTED;
    }

    static boolean send(String endpoint, String json, String id, long token) {
        return deliver(endpoint, json, id, token) == DeliveryOutcome.ACCEPTED;
    }

    public static DeliveryOutcome deliver(String endpoint, String json, String id) {
        return deliver(endpoint, json, id, -1);
    }

    static DeliveryOutcome deliver(String endpoint, String json, String id, long token) {
        if (!keyed()) return DeliveryOutcome.UNREACHABLE;
        HttpURLConnection connection = null;
        try {
            java.net.URL parsed = new java.net.URL(endpoint);
            String proto = parsed.getProtocol();
            String hostName = parsed.getHost();
            boolean loopbackHttp = "http".equals(proto) && ("127.0.0.1".equals(hostName) || "localhost".equals(hostName));
            if (!"https".equals(proto) && !loopbackHttp) return DeliveryOutcome.UNREACHABLE;
            connection = (HttpURLConnection) parsed.openConnection();
            if (token >= 0 && !recorder.register(token, connection)) return DeliveryOutcome.UNREACHABLE;
            connection.setInstanceFollowRedirects(false);
            connection.setUseCaches(false);
            connection.setConnectTimeout(8000);
            connection.setReadTimeout(15000);
            connection.setRequestMethod("POST");
            connection.setDoOutput(true);
            connection.setRequestProperty("X-App-Report", "1");
            connection.setRequestProperty("Accept", "application/json");
            connection.setRequestProperty("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8");
            byte[] bytes = ("packet=" + java.net.URLEncoder.encode(json, "UTF-8")).getBytes(StandardCharsets.UTF_8);
            connection.setFixedLengthStreamingMode(bytes.length);
            try (OutputStream out = connection.getOutputStream()) { out.write(bytes); }
            int code = connection.getResponseCode();
            if (code != 200) return DeliveryOutcome.REJECTED;
            try (InputStream in = connection.getInputStream()) {
                ByteArrayOutputStream buffer = new ByteArrayOutputStream();
                byte[] block = new byte[512];
                for (int n; (n = in.read(block)) != -1;) {
                    if (buffer.size() + n > 2048) return DeliveryOutcome.INVALID_RECEIPT;
                    buffer.write(block, 0, n);
                }
                String text = buffer.toString("UTF-8");
                if (text.indexOf(0) >= 0) return DeliveryOutcome.INVALID_RECEIPT;
                org.json.JSONTokener reader = new org.json.JSONTokener(text);
                Object parsedObj = reader.nextValue();
                if (!(parsedObj instanceof JSONObject) || reader.nextClean() != 0) {
                    return DeliveryOutcome.INVALID_RECEIPT;
                }
                JSONObject receipt = (JSONObject) parsedObj;
                if (Boolean.FALSE.equals(receipt.opt("accepted"))) return DeliveryOutcome.REJECTED;
                if (Boolean.TRUE.equals(receipt.opt("accepted")) && id.equals(receipt.opt("operationId"))) {
                    return DeliveryOutcome.ACCEPTED;
                }
                return DeliveryOutcome.INVALID_RECEIPT;
            }
        } catch (org.json.JSONException malformed) {
            return DeliveryOutcome.INVALID_RECEIPT;
        } catch (Exception unavailable) {
            return DeliveryOutcome.UNREACHABLE;
        } finally {
            if (connection != null) connection.disconnect();
        }
    }

    public static boolean validRoute(String value) {
        return value != null && value.matches(
            "https://[A-Za-z0-9.-]+(?::[0-9]{1,5})?/[a-zA-Z0-9_-]+(?:/[a-zA-Z0-9_-][a-zA-Z0-9._-]*){2,5}/-/issues/report(?:#[a-z][a-z0-9-]{0,31}\\.issue\\.v1)?");
    }

    private static String asset(Context context) {
        try (BufferedReader in = new BufferedReader(new InputStreamReader(
                context.getAssets().open("report-endpoint.txt"), StandardCharsets.UTF_8))) {
            String value = in.readLine();
            return validRoute(value) && in.readLine() == null ? value : null;
        } catch (IOException absent) { return null; }
    }

    public static String verified(String base, String proof) {
        Config cfg = config;
        return verified(base, proof, cfg.reportRoute, cfg.publicKey);
    }

    public static String verified(String base, String proof, String reportRoute, String publicKey) {
        try {
            if (base == null || base.length() > 512 || proof == null || proof.length() > 128) return null;
            if (reportRoute == null || reportRoute.trim().isEmpty()) return null;
            java.security.PublicKey key = publicKey(publicKey);
            if (key == null) return null;
            java.security.Signature verifier = java.security.Signature.getInstance("SHA256withECDSA");
            verifier.initVerify(key);
            verifier.update(base.getBytes(StandardCharsets.UTF_8));
            if (!verifier.verify(java.util.Base64.getDecoder().decode(proof))) return null;
            String normalizedBase = base.endsWith("/") ? base : base + "/";
            String slug = reportRoute.trim();
            while (slug.startsWith("/")) slug = slug.substring(1);
            String route = slug.endsWith("/-/issues/report")
                ? normalizedBase + slug
                : normalizedBase + slug + "/-/issues/report";
            return validRoute(route) ? route : null;
        } catch (Exception invalid) { return null; }
    }

    private static String bundled(Context context) {
        if (!keyed()) return null;
        String local = asset(context);
        if (local != null) return local;
        Config cfg = config;
        if (validRoute(cfg.reportRoute)) return cfg.reportRoute;
        try {
            android.content.Intent query = new android.content.Intent(cfg.directoryAction);
            for (android.content.pm.ResolveInfo result : context.getPackageManager().queryIntentActivities(
                    query, android.content.pm.PackageManager.GET_META_DATA)) {
                android.os.Bundle info = result.activityInfo.metaData;
                if (info == null) continue;
                String route = verified(
                    info.getString(cfg.directoryAction),
                    info.getString(cfg.directoryAction + ".signature"),
                    cfg.reportRoute,
                    cfg.publicKey);
                if (route != null) return route;
            }
        } catch (RuntimeException unavailable) { return null; }
        return null;
    }
}

// Process memory only. One destination per consent. No free-form event attributes.
final class Diagnostics {
    private static final long RETRY = 120000, SESSION = 1800000;
    private static final int LIMIT = 100;
    private final java.util.ArrayDeque<JSONObject> recent = new java.util.ArrayDeque<>();
    private org.json.JSONArray pending = new org.json.JSONArray();
    private long expires, last, generation;
    private String mode, destination;
    private String defaultAction;
    private boolean scheduled;
    private HttpURLConnection flight;

    Diagnostics() {
        this(IssueReport.DEFAULT_ACTION_FALLBACK);
    }

    Diagnostics(String defaultAction) {
        setDefaultAction(defaultAction);
    }

    synchronized void setDefaultAction(String action) {
        this.defaultAction = (action != null && action.matches("[a-z][a-z0-9._-]{1,63}"))
            ? action : IssueReport.DEFAULT_ACTION_FALLBACK;
    }

    synchronized String getDefaultAction() { return defaultAction; }

    synchronized void stop() {
        generation++;
        expires = last = 0;
        recent.clear();
        pending = new org.json.JSONArray();
        mode = destination = null;
        scheduled = false;
        if (flight != null) flight.disconnect();
        flight = null;
    }

    synchronized long start(String kind, String route, long now) {
        stop();
        if (!("shared".equals(kind) || "once".equals(kind)) || !IssueReport.validRoute(route)) return -1;
        mode = kind;
        destination = route;
        expires = now + ("once".equals(kind) ? RETRY : SESSION);
        return generation;
    }

    synchronized void reports(boolean enabled, String route, long now) {
        stop();
        if (!enabled || !IssueReport.validRoute(route)) return;
        mode = "report";
        destination = route;
        expires = Long.MAX_VALUE;
    }

    synchronized boolean matches(long token, String route, long now) {
        return token == generation && active(now) && destination.equals(route);
    }

    synchronized long version() { return generation; }
    synchronized void expire(long token) { if (generation == token) stop(); }

    synchronized boolean active(long now) {
        if (mode != null && now >= expires) stop();
        return mode != null;
    }

    synchronized String current(long now) { return active(now) ? mode : ""; }

    synchronized long record(String code, long now) {
        if (!active(now) || code == null || !code.matches("A(0[1-9]|1[0-6])|E0[1-4]|[RLW]0[012]|[FDSUI][0-9]{2}")) return -1;
        String action = "ui.control.activate", step = "input", outcome = "unknown";
        switch (code) {
        case "R00": case "R01": case "R02":
        case "L00": case "L01": case "L02":
        case "W00": case "W01": case "W02":
            action = code.startsWith("R") ? "ui.report.submit" : code.startsWith("L") ? "ui.list.load" : "ui.data.write";
            if (!code.endsWith("0")) {
                step = code.startsWith("R") ? "service" : "data";
                outcome = code.endsWith("1") ? "ok" : "failed";
            }
            break;
        case "A02": action = "ui.navigation.change"; break;
        case "A13": action = "ui.service.request"; break;
        case "E01": case "E02": step = "ui"; outcome = "failed"; break;
        case "E03": case "E04": action = "ui.service.request"; step = "service"; outcome = "failed"; break;
        default:
            if (code.charAt(0) != 'A') {
                action = defaultAction;
                switch (code.charAt(0)) {
                case 'S': step = "service"; break;
                case 'D': step = "data"; break;
                case 'U': step = "ui"; break;
                case 'F': step = "system"; break;
                default: step = "input";
                }
                switch (code.substring(1)) {
                case "00": break;
                case "01": outcome = "ok"; break;
                case "02": outcome = "failed"; break;
                case "03": outcome = "blocked"; break;
                case "04": outcome = "timeout"; break;
                case "05": outcome = "cancelled"; break;
                default: return -1;
                }
            }
        }
        try {
            JSONObject event = new JSONObject().put("action", action).put("step", step)
                .put("outcome", outcome).put("ms", last == 0 ? 0 : Math.min(60000, Math.max(0, now - last)));
            last = now;
            if (recent.size() == LIMIT) recent.removeFirst();
            recent.addLast(event);
            if ("shared".equals(mode) && pending.length() < LIMIT) {
                pending.put(event);
                if (!scheduled) { scheduled = true; return generation; }
            }
        } catch (Exception ignored) { stop(); }
        return -1;
    }

    synchronized long submission(String route, long now) {
        if (!active(now) || !"shared".equals(mode) || !destination.equals(route)) return -1;
        IssueReport.trace("R00");
        return generation;
    }

    synchronized void receipt(long token, boolean accepted, long now) {
        if (token == generation && active(now)) IssueReport.trace(accepted ? "R01" : "R02");
    }

    synchronized String snapshot(String route, long now) {
        if (!active(now) || !destination.equals(route) || recent.isEmpty()) return "";
        try {
            return new JSONObject()
                .put("mode", "report".equals(mode) ? "once" : mode)
                .put("events", new org.json.JSONArray(recent))
                .toString();
        } catch (Exception ignored) { return ""; }
    }

    synchronized boolean register(long token, HttpURLConnection connection) {
        if (token != generation || !active(IssueReport.now())) return false;
        flight = connection;
        return true;
    }

    void flush(long token) {
        String route;
        org.json.JSONArray batch;
        synchronized (this) {
            if (generation != token || !active(IssueReport.now()) || !"shared".equals(mode)) return;
            route = destination;
            batch = pending;
            pending = new org.json.JSONArray();
            scheduled = false;
        }
        try {
            String id = UUID.randomUUID().toString();
            JSONObject evidence = new JSONObject().put("mode", "shared").put("events", batch);
            JSONObject packet = IssueReport.packet(route, "local.telemetry.v1")
                .put("operationId", id).put("evidence", evidence);
            IssueReport.send(IssueReport.endpoint(route), packet.toString(), id, token);
        } catch (Exception ignored) { /* Never persist diagnostics on failure. */ }
        finally { synchronized (this) { if (token == generation) flight = null; } }
    }
}
