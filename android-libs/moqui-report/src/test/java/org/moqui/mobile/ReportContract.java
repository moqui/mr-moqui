// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
// Run on the host JVM with the Android API and org.json on the classpath.
package org.moqui.mobile;

import java.util.UUID;
import org.json.JSONObject;

public final class ReportContract {
    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    public static void verify() throws Exception {
        String route = "https://example.test/org/example/project/-/issues/report";
        String detail = "Cannot load\nAfter reconnecting";
        String id = UUID.randomUUID().toString();
        JSONObject report = IssueReport.packet(route, "local.issue.v1")
            .put("title", IssueReport.subject(detail))
            .put("body", detail)
            .put("operationId", id);
        check("https://example.test/org/-/do/submitReport".equals(IssueReport.endpoint(route)), "endpoint");
        check(report.getBoolean("confidential"), "confidential");
        check("example/project".equals(report.getString("project")), "project");
        check("Cannot load".equals(report.getString("title")), "title");
        check(detail.equals(report.getString("body")), "body");
        check(!report.has("reason") && !report.has("evidence"), "no unexpected fields");
        StringBuilder longLine = new StringBuilder();
        for (int i = 0; i < 100; i++) longLine.appendCodePoint(0x1f600);
        check(IssueReport.subject(longLine.toString()).length() == 160, "code point truncation");
        Diagnostics d = new Diagnostics("sync.retry");
        d.reports(true, route, 1);
        d.record("A02", 2);
        check(!d.snapshot(route, 3).isEmpty(), "snapshot active");
        d.reports(false, route, 4);
        check(d.snapshot(route, 5).isEmpty(), "snapshot cleared on opt-out");
        check(IssueReport.verified("https://example.test/org/", "invalid") == null, "reject invalid proof");
    }

    public static void main(String[] args) throws Exception {
        verify();
        System.out.println("PASS ReportContract");
    }
}
