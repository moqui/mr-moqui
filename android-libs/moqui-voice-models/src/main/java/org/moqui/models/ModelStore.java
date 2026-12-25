// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.models;

import java.io.*;
import java.net.*;
import java.security.*;
import java.util.*;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Generic on-device speech model store with SHA-256 verification and resumable partial downloads.
 * Only complete, verified files are visible to inference.
 */
public final class ModelStore {
    public final File root;
    public final String base;
    public final List<Entry> models = new ArrayList<>();

    public static final class Entry {
        public final File file;
        public final String path, sha;
        public final long size;

        public Entry(File root, String line) {
            String[] fields = line.split(" ");
            sha = fields[0];
            size = Long.parseLong(fields[1]);
            path = fields[2];
            file = new File(root, path);
        }

        public boolean ready() { return file.isFile() && file.length() == size; }
    }

    public ModelStore(File root, InputStream manifest) throws IOException {
        this.root = root;
        try (BufferedReader reader = new BufferedReader(new InputStreamReader(manifest, "UTF-8"))) {
            base = reader.readLine();
            for (String line; (line = reader.readLine()) != null;) {
                String trimmed = line.trim();
                if (!trimmed.isEmpty()) models.add(new Entry(root, trimmed));
            }
        }
    }

    public List<Entry> order(boolean voiceOnly) {
        if (!voiceOnly) return Collections.unmodifiableList(models);
        List<Entry> voice = new ArrayList<>();
        for (Entry e : models) if (e.path.startsWith("voice/")) voice.add(e);
        return voice;
    }

    public boolean ready(String prefix) {
        boolean found = false;
        for (Entry entry : models) if (entry.path.startsWith(prefix)) {
            if (!entry.ready()) return false;
            found = true;
        }
        return found;
    }

    public static String digest(File file) throws IOException {
        MessageDigest d;
        try { d = MessageDigest.getInstance("SHA-256"); }
        catch (GeneralSecurityException e) { throw new AssertionError(e); }
        byte[] buf = new byte[131072];
        try (InputStream in = new FileInputStream(file)) {
            for (int n; (n = in.read(buf)) != -1;) d.update(buf, 0, n);
        }
        StringBuilder hex = new StringBuilder();
        for (byte b : d.digest()) hex.append(String.format(Locale.ROOT, "%02x", b));
        return hex.toString();
    }

    /** Import only original verified bytes from legacy/cache roots without touching partial downloads. */
    public void recover(File... roots) {
        for (Entry e : models) {
            if (e.ready()) continue;
            for (File dir : roots) {
                if (dir == null) continue;
                File old = new File(dir, e.path);
                if (!old.isFile() || old.length() != e.size) continue;
                File tmp = null;
                try {
                    File parent = e.file.getParentFile();
                    if (!parent.isDirectory() && !parent.mkdirs()) continue;
                    if (parent.getUsableSpace() < e.size + 16777216L) continue;
                    tmp = File.createTempFile("restore", ".tmp", parent);
                    try (InputStream in = new FileInputStream(old); FileOutputStream out = new FileOutputStream(tmp)) {
                        byte[] buf = new byte[131072];
                        for (int n; (n = in.read(buf)) != -1;) out.write(buf, 0, n);
                        out.getFD().sync();
                    }
                    if (e.sha.equals(digest(tmp)) && tmp.renameTo(e.file)) break;
                } catch (IOException ignored) {
                    // Eviction during recovery is safe; downloader can resume.
                } finally { if (tmp != null && tmp.exists()) tmp.delete(); }
            }
        }
    }

    public void install(Entry entry, AtomicBoolean stopped) throws IOException {
        install(entry, stopped, () -> {});
    }

    public void install(Entry entry, AtomicBoolean stopped, Runnable progress) throws IOException {
        if (entry.ready()) return;
        File target = entry.file;
        File dir = target.getParentFile();
        if (!dir.isDirectory() && !dir.mkdirs()) throw new IOException("Model directory unavailable");
        File part = new File(dir, target.getName() + ".part");
        if (part.length() > entry.size && !part.delete()) throw new IOException("Invalid partial file");
        long offset = part.length();
        if (offset < entry.size) {
            if (dir.getUsableSpace() < entry.size - offset + 16777216L) throw new IOException("Insufficient storage");
            URL url = new URL(base + entry.path.replace('/', '-'));
            HttpURLConnection c = (HttpURLConnection) url.openConnection();
            try {
                c.setConnectTimeout(15000);
                c.setReadTimeout(30000);
                c.setRequestProperty("Accept-Encoding", "identity");
                if (offset > 0) c.setRequestProperty("Range", "bytes=" + offset + "-");
                int code = c.getResponseCode();
                if (code == 200) offset = 0;
                else if (code != 206 || !("bytes " + offset + "-" + (entry.size - 1) + "/" + entry.size)
                        .equals(c.getHeaderField("Content-Range"))) throw new IOException("Invalid model response " + code);
                if (code == 200 && part.length() > 0 && c.getContentLengthLong() != entry.size)
                    throw new IOException("Server did not resume download");
                long next = offset + 1;
                try (InputStream in = c.getInputStream(); FileOutputStream out = new FileOutputStream(part, offset > 0)) {
                    byte[] buf = new byte[131072];
                    for (int n; (n = in.read(buf)) != -1;) {
                        if (stopped.get()) throw new InterruptedIOException();
                        offset += n;
                        if (offset > entry.size) throw new IOException("Oversize model");
                        out.write(buf, 0, n);
                        if (offset >= next) { progress.run(); next = offset + 1000000; }
                    }
                    out.getFD().sync();
                }
            } finally { c.disconnect(); }
        }
        if (part.length() != entry.size) throw new EOFException("Incomplete model");
        if (!entry.sha.equals(digest(part))) {
            part.delete();
            throw new IOException("Model checksum mismatch");
        }
        if (!part.renameTo(target)) throw new IOException("Cannot install model");
    }
}
