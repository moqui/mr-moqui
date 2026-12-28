// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.models;

import com.sun.net.httpserver.HttpServer;
import java.io.*;
import java.net.*;
import java.nio.file.*;
import java.util.concurrent.atomic.*;

/** Host-JVM unit test for shared ModelStore and ModelJob policy. No external traffic. */
public final class ModelStoreTest {
    static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }

    static void mustFail(ModelStore store, ModelStore.Entry file) throws Exception {
        try {
            store.install(file, new AtomicBoolean());
            throw new AssertionError("Accepted bad response");
        } catch (IOException expected) {
            check(!file.file.exists(), "bad download must not install target");
        }
    }

    public static void main(String[] args) throws Exception {
        // 1. Unmetered network policy in ModelJob
        check(ModelJob.isUnmetered(true, true), "validated + not metered -> unmetered");
        check(!ModelJob.isUnmetered(true, false), "metered -> rejected");
        check(!ModelJob.isUnmetered(false, true), "unvalidated -> rejected");
        check("verify".equals(ModelJob.failureReason(new IOException("Model checksum mismatch"))), "checksum reason");
        check("storage".equals(ModelJob.failureReason(new IOException("Insufficient storage"))), "storage reason");

        // 2. SHA-256 verification, partial interruption, Range resume, full response, offline restart
        File root = Files.createTempDirectory("models").toFile();
        byte[] expected = "verified-model".getBytes("UTF-8");
        File reference = new File(root, "ref");
        Files.write(reference.toPath(), expected);
        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        AtomicInteger count = new AtomicInteger();
        AtomicReference<String> range = new AtomicReference<>();
        server.createContext("/voice-test", request -> {
            int round = count.incrementAndGet();
            range.set(request.getRequestHeaders().getFirst("Range"));
            byte[] data = expected.clone();
            if (round == 1) data[0] = 0; // corrupt payload -> SHA-256 mismatch
            int start = round == 3 ? 5 : 0;
            if (start > 0) request.getResponseHeaders().set("Content-Range", "bytes 5-13/14");
            int length = (round == 2 ? 5 : data.length) - start;
            request.sendResponseHeaders(start > 0 ? 206 : 200, length);
            try (OutputStream out = request.getResponseBody()) { out.write(data, start, length); }
        });
        String manifest = "http://127.0.0.1:" + server.getAddress().getPort() + "/\n"
                + ModelStore.digest(reference) + " 14 voice/test\n";
        server.start();
        try {
            ModelStore store = new ModelStore(root, new ByteArrayInputStream(manifest.getBytes("UTF-8")));
            ModelStore.Entry file = store.models.get(0);
            File partial = new File(root, "voice/test.part");
            check(!store.ready("voice/"), "initially not ready");
            mustFail(store, file); // round 1: corrupt SHA-256
            check(!partial.exists(), "corrupt partial deleted");
            mustFail(store, file); // round 2: truncated 5-byte partial
            check(partial.length() == 5, "partial preserved for resume");
            store.install(file, new AtomicBoolean()); // round 3: resume Range bytes=5-
            check("bytes=5-".equals(range.get()), "sent Range header bytes=5-");
            check(store.ready("voice/") && !partial.exists(), "ready and partial renamed");
            check(file.file.delete(), "delete target for full-response check");
            Files.write(partial.toPath(), new byte[]{1, 2, 3});
            store.install(file, new AtomicBoolean()); // round 4: full 200 replacement
            check("bytes=3-".equals(range.get()) && file.sha.equals(ModelStore.digest(file.file)), "full response verified");
        } finally {
            server.stop(0);
        }
        ModelStore offline = new ModelStore(root, new ByteArrayInputStream(manifest.getBytes("UTF-8")));
        check(offline.ready("voice/"), "offline restart stays ready");
        offline.install(offline.models.get(0), new AtomicBoolean());
        check(count.get() == 4, "no extra network request when already ready");
        System.out.println("PASS ModelStoreTest (unmetered policy, SHA-256 verify, interruption, Range resume, offline restart)");
    }
}
