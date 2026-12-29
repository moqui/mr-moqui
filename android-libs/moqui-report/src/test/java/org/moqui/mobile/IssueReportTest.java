// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.mobile;

import com.sun.net.httpserver.HttpServer;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.Signature;
import java.security.spec.ECGenParameterSpec;
import java.util.Base64;
import java.util.UUID;
import org.json.JSONArray;
import org.json.JSONObject;

/** Host-JVM unit tests for shared IssueReport library. */
public final class IssueReportTest {
    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    public static void main(String[] args) throws Exception {
        ReportContract.verify();

        // 1. Diagnostics MUST be OFF by default.
        check(!IssueReport.defaultDiagnosticsEnabled(), "Diagnostics must be off by default");
        check(!IssueReport.DEFAULT_DIAGNOSTICS_ENABLED, "DEFAULT_DIAGNOSTICS_ENABLED must be false");

        // 2. Parameterized route & defaultAction (zero hardcoded app routes).
        IssueReport.configure(new IssueReport.Config("example/app-one", "sync.custom.retry"));
        check("example/app-one".equals(IssueReport.currentConfig().reportRoute), "configured reportRoute");
        check("sync.custom.retry".equals(IssueReport.currentConfig().defaultAction), "configured defaultAction");

        Diagnostics diag = new Diagnostics(IssueReport.currentConfig().defaultAction);
        String route = "https://example.test/org/example/app-one/-/issues/report";
        diag.reports(true, route, 10);
        diag.record("S02", 20);
        JSONObject snap = new JSONObject(diag.snapshot(route, 25));
        JSONArray events = snap.getJSONArray("events");
        check(events.length() == 1, "one event recorded");
        check("sync.custom.retry".equals(events.getJSONObject(0).getString("action")), "custom defaultAction used");
        check("service".equals(events.getJSONObject(0).getString("step")), "service step");
        check("failed".equals(events.getJSONObject(0).getString("outcome")), "failed outcome");

        // 3. ECDSA verification uses parameterized route slug + key.
        KeyPairGenerator kpg = KeyPairGenerator.getInstance("EC");
        kpg.initialize(new ECGenParameterSpec("secp256r1"));
        KeyPair kp = kpg.generateKeyPair();
        String pubB64 = Base64.getEncoder().encodeToString(kp.getPublic().getEncoded());
        String base = "https://example.test/org/";
        Signature sig = Signature.getInstance("SHA256withECDSA");
        sig.initSign(kp.getPrivate());
        sig.update(base.getBytes(StandardCharsets.UTF_8));
        String proofB64 = Base64.getEncoder().encodeToString(sig.sign());

        String verified = IssueReport.verified(base, proofB64, "example/app-one", pubB64);
        check("https://example.test/org/example/app-one/-/issues/report".equals(verified), "verified parameterized route");
        check(IssueReport.verified(base, proofB64, "", pubB64) == null, "empty route must be rejected");
        check(IssueReport.verified("http://example.test/org/", proofB64, "example/app-one", pubB64) == null, "non-https rejected");

        check(IssueReport.verified(base, proofB64, "example/app-one", "") == null, "no key: nothing is verified");

        // 4. With no key of the app's own, or one that is none, nothing is sent; the developer and the person are told.
        java.util.List<String> logged = new java.util.ArrayList<>();
        IssueReport.log = logged::add;
        int[] asked = {0};
        HttpServer silent = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        silent.createContext("/", ex -> { asked[0]++; ex.sendResponseHeaders(200, -1); ex.close(); });
        silent.start();
        try {
            String endpoint = "http://127.0.0.1:" + silent.getAddress().getPort() + "/report";
            for (String key : new String[]{null, " ", "bm90IGEga2V5"}) {
                IssueReport.configure(new IssueReport.Config("example/app-one", "sync.custom.retry", null, key));
                logged.clear();
                check(IssueReport.deliver(endpoint, "{}", "id") == IssueReport.DeliveryOutcome.UNREACHABLE, "not sent without a key");
                check(logged.size() == 1 && logged.get(0).contains(IssueReport.META_PUBLIC_KEY), "the developer is told: " + logged);
                check("This app is not set up to send reports.".equals(IssueReport.unavailable(IssueReport.currentConfig())), "the person is told");
            }
            check(asked[0] == 0, "no request without a key");
            IssueReport.configure(new IssueReport.Config("example/app-one", "sync.custom.retry", null, pubB64));
            logged.clear();
            IssueReport.deliver(endpoint, "{}", "id");
            check(asked[0] == 1 && logged.isEmpty(), "sent with the app's key");
            check(IssueReport.NO_ROUTE_TEXT.equals(IssueReport.unavailable(IssueReport.currentConfig())), "a key and no service found");

            // a route and action set later leave the key and the directory action, as the manifest gave them; null takes all back
            IssueReport.configure(new IssueReport.Config("example/app-one", "sync.custom.retry", "example.DIRECTORY", pubB64));
            IssueReport.configure(new IssueReport.Config("example/app-two", "sync.other.retry"));
            IssueReport.Config later = IssueReport.currentConfig();
            check("example/app-two".equals(later.reportRoute) && "sync.other.retry".equals(later.defaultAction), "the later route and action");
            check(pubB64.equals(later.publicKey) && "example.DIRECTORY".equals(later.directoryAction), "the key and the directory action stay");
            IssueReport.configure(null);
            later = IssueReport.currentConfig();
            check(later.publicKey.isEmpty() && IssueReport.DEFAULT_DIRECTORY_ACTION.equals(later.directoryAction), "none after null");
            IssueReport.configure(new IssueReport.Config("example/app-one", "sync.custom.retry", null, pubB64));
        } finally {
            silent.stop(0);
        }

        // 5. Four distinct delivery outcomes over local loopback HTTP server.
        String opId = UUID.randomUUID().toString();
        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        int port = server.getAddress().getPort();
        // made here: org.json's exception is a checked one in Android and in its old jars
        byte[] receipt = new JSONObject().put("accepted", true).put("operationId", opId).toString().getBytes(StandardCharsets.UTF_8);
        byte[] otherReceipt = new JSONObject().put("accepted", true).put("operationId", "wrong-id").toString().getBytes(StandardCharsets.UTF_8);
        server.createContext("/accepted", ex -> {
            byte[] body = receipt;
            ex.sendResponseHeaders(200, body.length);
            try (OutputStream out = ex.getResponseBody()) { out.write(body); }
        });
        server.createContext("/rejected", ex -> {
            byte[] body = "{\"accepted\":false}".getBytes(StandardCharsets.UTF_8);
            ex.sendResponseHeaders(422, body.length);
            try (OutputStream out = ex.getResponseBody()) { out.write(body); }
        });
        server.createContext("/invalid-receipt", ex -> {
            byte[] body = otherReceipt;
            ex.sendResponseHeaders(200, body.length);
            try (OutputStream out = ex.getResponseBody()) { out.write(body); }
        });
        server.createContext("/garbled", ex -> {
            byte[] body = "not-json{".getBytes(StandardCharsets.UTF_8);
            ex.sendResponseHeaders(200, body.length);
            try (OutputStream out = ex.getResponseBody()) { out.write(body); }
        });
        server.start();
        try {
            String payload = "{\"title\":\"t\",\"body\":\"b\"}";
            check(IssueReport.deliver("http://127.0.0.1:" + port + "/accepted", payload, opId)
                == IssueReport.DeliveryOutcome.ACCEPTED, "ACCEPTED outcome");
            check(IssueReport.deliver("http://127.0.0.1:" + port + "/rejected", payload, opId)
                == IssueReport.DeliveryOutcome.REJECTED, "REJECTED outcome");
            check(IssueReport.deliver("http://127.0.0.1:" + port + "/invalid-receipt", payload, opId)
                == IssueReport.DeliveryOutcome.INVALID_RECEIPT, "INVALID_RECEIPT mismatched id");
            check(IssueReport.deliver("http://127.0.0.1:" + port + "/garbled", payload, opId)
                == IssueReport.DeliveryOutcome.INVALID_RECEIPT, "INVALID_RECEIPT garbled json");
        } finally {
            server.stop(0);
        }
        // Closed port -> UNREACHABLE
        check(IssueReport.deliver("http://127.0.0.1:" + port + "/accepted", "{}", opId)
            == IssueReport.DeliveryOutcome.UNREACHABLE, "UNREACHABLE outcome");
        check(IssueReport.DeliveryOutcome.values().length == 4, "exactly 4 delivery outcomes");

        System.out.println("PASS IssueReportTest (diagnostics default off, parameterized config, no key no report, ECDSA, 4 delivery outcomes)");
    }
}
