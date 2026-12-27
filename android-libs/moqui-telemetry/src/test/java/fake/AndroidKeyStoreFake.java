// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package fake;

import java.io.*;
import java.nio.file.Files;
import java.security.*;
import java.security.cert.Certificate;
import java.security.spec.AlgorithmParameterSpec;
import java.security.spec.KeySpec;
import java.util.*;
import javax.crypto.*;
import javax.crypto.spec.SecretKeySpec;

/**
 * Software stand-in for the Android Keystore provider for host-JVM tests.
 * Keys live as files in the test device storage folder; getEncoded() returns null like hardware keys,
 * and only this provider's AES/GCM/NoPadding cipher can use them.
 */
public final class AndroidKeyStoreFake extends Provider {
    public AndroidKeyStoreFake() {
        super("AndroidKeyStore", "1.0", "Host-JVM fake of the Android Keystore");
        put("KeyStore.AndroidKeyStore", Store.class.getName());
        put("KeyGenerator.AES", Generator.class.getName());
        put("SecretKeyFactory.AES", Factory.class.getName());
        put("Cipher.AES/GCM/NoPadding", Gcm.class.getName());
    }

    static File dir() {
        String base = System.getProperty("journey.device");
        if (base == null || base.isEmpty()) base = System.getProperty("java.io.tmpdir");
        File d = new File(base, "keystore");
        d.mkdirs();
        return d;
    }

    /** A key with hidden bytes. */
    public static final class HardwareKey implements SecretKey {
        final String alias;
        final byte[] bytes;
        HardwareKey(String alias, byte[] bytes) { this.alias = alias; this.bytes = bytes; }
        public String getAlgorithm() { return "AES"; }
        public String getFormat() { return null; }
        public byte[] getEncoded() { return null; }
    }

    static HardwareKey load(String alias) {
        File f = new File(dir(), alias);
        if (!f.exists()) return null;
        try { return new HardwareKey(alias, Files.readAllBytes(f.toPath())); }
        catch (IOException e) { throw new UncheckedIOException(e); }
    }

    public static boolean has(String alias) { return new File(dir(), alias).exists(); }
    public static void delete(String alias) { new File(dir(), alias).delete(); }

    public static final class Store extends KeyStoreSpi {
        public Key engineGetKey(String alias, char[] password) { return load(alias); }
        public Certificate[] engineGetCertificateChain(String alias) { return null; }
        public Certificate engineGetCertificate(String alias) { return null; }
        public Date engineGetCreationDate(String alias) { return null; }
        public void engineSetKeyEntry(String a, Key k, char[] p, Certificate[] c) { throw new UnsupportedOperationException(); }
        public void engineSetKeyEntry(String a, byte[] k, Certificate[] c) { throw new UnsupportedOperationException(); }
        public void engineSetCertificateEntry(String a, Certificate c) { throw new UnsupportedOperationException(); }
        public void engineDeleteEntry(String alias) { delete(alias); }
        public Enumeration<String> engineAliases() {
            String[] names = dir().list();
            return Collections.enumeration(names == null ? Collections.emptyList() : Arrays.asList(names));
        }
        public boolean engineContainsAlias(String alias) { return has(alias); }
        public int engineSize() {
            String[] names = dir().list();
            return names == null ? 0 : names.length;
        }
        public boolean engineIsKeyEntry(String alias) { return has(alias); }
        public boolean engineIsCertificateEntry(String alias) { return false; }
        public String engineGetCertificateAlias(Certificate c) { return null; }
        public void engineStore(OutputStream s, char[] p) {}
        public void engineLoad(InputStream s, char[] p) {}
    }

    public static final class Generator extends KeyGeneratorSpi {
        String alias;
        protected void engineInit(SecureRandom r) { throw new UnsupportedOperationException(); }
        protected void engineInit(int size, SecureRandom r) { throw new UnsupportedOperationException(); }
        protected void engineInit(AlgorithmParameterSpec spec, SecureRandom r) {
            try { alias = (String) spec.getClass().getMethod("getKeystoreAlias").invoke(spec); }
            catch (ReflectiveOperationException e) { throw new IllegalArgumentException(e); }
        }
        protected SecretKey engineGenerateKey() {
            byte[] key = new byte[32];
            new SecureRandom().nextBytes(key);
            try { Files.write(new File(dir(), alias).toPath(), key); }
            catch (IOException e) { throw new UncheckedIOException(e); }
            return new HardwareKey(alias, key);
        }
    }

    public static final class Factory extends SecretKeyFactorySpi {
        protected SecretKey engineGenerateSecret(KeySpec spec) { throw new UnsupportedOperationException(); }
        protected KeySpec engineGetKeySpec(SecretKey key, Class<?> type) {
            if (!(key instanceof HardwareKey)) throw new IllegalArgumentException("Not a keystore key");
            try { return (KeySpec) type.getConstructor(boolean.class).newInstance(true); }
            catch (ReflectiveOperationException e) { throw new IllegalArgumentException(e); }
        }
        protected SecretKey engineTranslateKey(SecretKey key) { return key; }
    }

    public static final class Gcm extends CipherSpi {
        Cipher real;
        protected void engineSetMode(String m) {}
        protected void engineSetPadding(String p) {}
        protected int engineGetBlockSize() { return 16; }
        protected int engineGetOutputSize(int n) { return real.getOutputSize(n); }
        protected byte[] engineGetIV() { return real.getIV(); }
        protected AlgorithmParameters engineGetParameters() { return real.getParameters(); }

        void init(int op, Key k, AlgorithmParameterSpec p) throws InvalidKeyException, InvalidAlgorithmParameterException {
            if (!(k instanceof HardwareKey)) throw new InvalidKeyException("Not a keystore key");
            if (!has(((HardwareKey) k).alias)) throw new InvalidKeyException("Key permanently invalidated");
            try { real = Cipher.getInstance("AES/GCM/NoPadding", "SunJCE"); }
            catch (GeneralSecurityException e) { throw new InvalidKeyException(e); }
            SecretKeySpec inner = new SecretKeySpec(((HardwareKey) k).bytes, "AES");
            if (p == null) real.init(op, inner); else real.init(op, inner, p);
        }

        protected void engineInit(int op, Key k, SecureRandom r) throws InvalidKeyException {
            try { init(op, k, null); } catch (InvalidAlgorithmParameterException e) { throw new InvalidKeyException(e); }
        }
        protected void engineInit(int op, Key k, AlgorithmParameterSpec p, SecureRandom r) throws InvalidKeyException, InvalidAlgorithmParameterException { init(op, k, p); }
        protected void engineInit(int op, Key k, AlgorithmParameters p, SecureRandom r) throws InvalidKeyException { throw new InvalidKeyException("Unsupported"); }
        protected byte[] engineUpdate(byte[] b, int o, int l) { return real.update(b, o, l); }
        protected int engineUpdate(byte[] b, int o, int l, byte[] out, int oo) throws ShortBufferException { return real.update(b, o, l, out, oo); }
        protected byte[] engineDoFinal(byte[] b, int o, int l) throws IllegalBlockSizeException, BadPaddingException { return real.doFinal(b, o, l); }
        protected int engineDoFinal(byte[] b, int o, int l, byte[] out, int oo) throws ShortBufferException, IllegalBlockSizeException, BadPaddingException { return real.doFinal(b, o, l, out, oo); }
    }
}
