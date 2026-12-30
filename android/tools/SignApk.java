import com.android.apksig.ApkSigner;

import java.io.File;
import java.io.FileInputStream;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.cert.X509Certificate;
import java.util.Collections;

/**
 * Signs an APK with Google's apksig library (com.android.tools.build:apksig from Maven
 * Central), for machines without the Android SDK's apksigner.
 * Usage: java -cp apksig.jar:. SignApk key.p12 alias in.apk out.apk   (password in KEYSTORE_PASS)
 */
public class SignApk {
    public static void main(String[] a) throws Exception {
        char[] pass = System.getenv("KEYSTORE_PASS").toCharArray();
        KeyStore ks = KeyStore.getInstance("PKCS12");
        try (FileInputStream in = new FileInputStream(a[0])) { ks.load(in, pass); }
        PrivateKey key = (PrivateKey) ks.getKey(a[1], pass);
        X509Certificate cert = (X509Certificate) ks.getCertificate(a[1]);
        ApkSigner.SignerConfig signer = new ApkSigner.SignerConfig.Builder(
                "DXFVIEW", key, Collections.singletonList(cert)).build();
        new ApkSigner.Builder(Collections.singletonList(signer))
                .setInputApk(new File(a[2]))
                .setOutputApk(new File(a[3]))
                .setV1SigningEnabled(false) // minSdk 26: v2 is all Android needs
                .setV2SigningEnabled(true)
                .build()
                .sign();
        System.out.println("Signed " + a[3]);
    }
}
