import com.localclip.android.NativeBridge;
import java.io.BufferedReader;
import java.io.InputStreamReader;

// A CLI-like harness that drives the JNI bridge: starts a node, prints events,
// and broadcasts stdin lines as clipboard text. Mirrors the Rust CLI so the
// existing smoke pattern (two peers, send a line, see it on the other side)
// works against the JNI layer.
//
// Usage: java -Dlocalclip.lib=<path-to-.dylib> HostHarness <code>
public class HostHarness {
    public static void main(String[] args) throws Exception {
        if (args.length < 1) { System.err.println("need group code"); System.exit(1); }
        String code = args[0];
        NativeBridge.nativeInitLogging();
        long h = NativeBridge.nativeStart("jni-host-aaaa", "jni-host", code, 0);
        if (h == 0) { System.err.println("nativeStart failed"); System.exit(1); }
        System.out.println(">> jni node started on port " + NativeBridge.nativeListenPort(h));

        Thread poller = new Thread(() -> {
            while (true) {
                String evt = NativeBridge.nativePollEvent(h);
                if (evt != null) {
                    // crude JSON sniffing is enough for the smoke check
                    if (evt.contains("\"peer_online\"")) System.out.println("[peer online] " + evt);
                    else if (evt.contains("\"peer_offline\"")) System.out.println("[peer offline] " + evt);
                    else if (evt.contains("\"clip_received_text\"")) {
                        String t = extract(evt, "\"text\":\"");
                        System.out.println("[clip] " + t);
                    } else if (evt.contains("\"clip_received_image\"")) {
                        System.out.println("[image] " + evt.substring(0, Math.min(80, evt.length())));
                    }
                } else {
                    try { Thread.sleep(120); } catch (InterruptedException e) { return; }
                }
            }
        });
        poller.setDaemon(true);
        poller.start();

        BufferedReader in = new BufferedReader(new InputStreamReader(System.in));
        String line;
        while ((line = in.readLine()) != null) {
            if (line.isEmpty()) continue;
            NativeBridge.nativeBroadcastText(h, line);
        }
        NativeBridge.nativeFree(h);
    }

    private static String extract(String json, String key) {
        int i = json.indexOf(key);
        if (i < 0) return "?";
        int start = i + key.length();
        int end = json.indexOf('"', start);
        return end < 0 ? "?" : json.substring(start, end);
    }
}
