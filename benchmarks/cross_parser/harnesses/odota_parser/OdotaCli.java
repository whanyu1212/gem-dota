import java.io.BufferedInputStream;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

import opendota.Parse;

/**
 * Direct CLI driver for odota/parser (cold single-run or warm multi-file loop)
 * without HTTP serialization overhead.
 */
public class OdotaCli {
    static final class CountingSink extends OutputStream {
        long count = 0;

        @Override
        public void write(int b) {
            count++;
        }

        @Override
        public void write(byte[] b, int off, int len) {
            count += len;
        }
    }

    private static String jsonEscape(String s) {
        return s.replace("\\", "\\\\").replace("\"", "\\\"");
    }

    public static void main(String[] args) throws Exception {
        int warmupCount = 0;
        boolean blob = true;
        String outFile = null;
        String label = "odota-parser-cli";
        List<String> files = new ArrayList<>();
        for (int i = 0; i < args.length; i++) {
            if ("--warmup".equals(args[i]) && i + 1 < args.length) {
                warmupCount = Integer.parseInt(args[++i]);
            } else if ("--ndjson".equals(args[i])) {
                blob = false;
            } else if ("--out".equals(args[i]) && i + 1 < args.length) {
                outFile = args[++i];
            } else if ("--label".equals(args[i]) && i + 1 < args.length) {
                label = args[++i];
            } else {
                files.add(args[i]);
            }
        }
        if (files.isEmpty()) {
            System.err.println("Usage: OdotaCli [--warmup N] [--ndjson] [--out path] [--label name] <replay.dem>...");
            System.exit(2);
        }
        for (int i = 0; i < files.size(); i++) {
            String path = files.get(i);
            boolean emit = i >= warmupCount;
            long startNs = System.nanoTime();
            long outBytes;
            try (BufferedInputStream is = new BufferedInputStream(new FileInputStream(path), 65536)) {
                if (outFile != null && emit && files.size() - warmupCount == 1) {
                    try (FileOutputStream fos = new FileOutputStream(outFile)) {
                        new Parse(is, fos, blob);
                        fos.flush();
                        outBytes = fos.getChannel().size();
                    }
                } else {
                    CountingSink sink = new CountingSink();
                    new Parse(is, sink, blob);
                    outBytes = sink.count;
                }
            }
            double wallS = (System.nanoTime() - startNs) / 1e9;
            if (outBytes == 0) {
                throw new IOException("odota/parser produced 0 output bytes for " + path);
            }
            if (emit) {
                System.out.printf(
                        Locale.ROOT,
                        "{\"engine\":\"%s\",\"file\":\"%s\",\"wall_s\":%.6f,\"output_bytes\":%d,\"blob\":%s}%n",
                        label,
                        jsonEscape(path),
                        wallS,
                        outBytes,
                        blob ? "true" : "false"
                );
                System.out.flush();
            }
        }
    }
}
