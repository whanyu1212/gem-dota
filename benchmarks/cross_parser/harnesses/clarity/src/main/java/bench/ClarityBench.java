package bench;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

import skadistats.clarity.model.CombatLogEntry;
import skadistats.clarity.model.Entity;
import skadistats.clarity.model.FieldPath;
import skadistats.clarity.processor.entities.OnEntityCreated;
import skadistats.clarity.processor.entities.OnEntityDeleted;
import skadistats.clarity.processor.entities.OnEntityUpdated;
import skadistats.clarity.processor.entities.UsesEntities;
import skadistats.clarity.processor.gameevents.OnCombatLogEntry;
import skadistats.clarity.processor.runner.Context;
import skadistats.clarity.processor.runner.SimpleRunner;
import skadistats.clarity.source.MappedFileSource;
import skadistats.clarity.source.Source;

public class ClarityBench {
    private static final int SAMPLE_INTERVAL_TICKS = 30;
    private static final String HERO_PREFIX = "CDOTA_Unit_Hero_";

    @UsesEntities
    public static class Processor {
        int endTick = 0;
        long combatLogEntries = 0;
        long heroSamples = 0;
        double coordChecksum = 0.0;
        final Map<Integer, Integer> lastSampleTick = new HashMap<>();

        @OnCombatLogEntry
        public void onCombatLogEntry(Context ctx, CombatLogEntry entry) {
            combatLogEntries++;
        }

        private void maybeSample(Context ctx, Entity entity) {
            int tick = ctx.getTick();
            if (tick > endTick) {
                endTick = tick;
            }
            String dtName = entity.getDtClass().getDtName();
            if (!dtName.startsWith(HERO_PREFIX)) {
                return;
            }
            int idx = entity.getIndex();
            Integer last = lastSampleTick.get(idx);
            if (last != null && tick < last + SAMPLE_INTERVAL_TICKS) {
                return;
            }
            Object cxObj = entity.getProperty("CBodyComponent.m_cellX");
            Object cyObj = entity.getProperty("CBodyComponent.m_cellY");
            Object vxObj = entity.getProperty("CBodyComponent.m_vecX");
            Object vyObj = entity.getProperty("CBodyComponent.m_vecY");
            if (cxObj instanceof Number cx && cyObj instanceof Number cy
                    && vxObj instanceof Number vx && vyObj instanceof Number vy) {
                double x = cx.longValue() * 128.0 + vx.doubleValue();
                double y = cy.longValue() * 128.0 + vy.doubleValue();
                coordChecksum += x + y;
                heroSamples++;
                lastSampleTick.put(idx, tick);
            }
        }

        @OnEntityCreated
        public void onCreated(Context ctx, Entity entity) {
            maybeSample(ctx, entity);
        }

        @OnEntityUpdated
        public void onUpdated(Context ctx, Entity entity, FieldPath[] changedPaths, int numChanged) {
            maybeSample(ctx, entity);
        }

        @OnEntityDeleted
        public void onDeleted(Context ctx, Entity entity) {
            if (entity.getDtClass().getDtName().startsWith(HERO_PREFIX)) {
                lastSampleTick.remove(entity.getIndex());
            }
        }
    }

    private static String jsonEscape(String s) {
        return s.replace("\\", "\\\\").replace("\"", "\\\"");
    }

    private static void runOne(String path, boolean printResult, String engineLabel) throws Exception {
        long startNs = System.nanoTime();
        Processor proc = new Processor();
        try (Source source = new MappedFileSource(path)) {
            new SimpleRunner(source).runWith(proc);
        }
        double wallS = (System.nanoTime() - startNs) / 1e9;
        if (printResult) {
            System.out.printf(
                    Locale.ROOT,
                    "{\"engine\":\"%s\",\"file\":\"%s\",\"wall_s\":%.6f,\"end_tick\":%d,\"combat_log_entries\":%d,\"hero_samples\":%d,\"coord_checksum\":%.2f}%n",
                    engineLabel,
                    jsonEscape(path),
                    wallS,
                    proc.endTick,
                    proc.combatLogEntries,
                    proc.heroSamples,
                    proc.coordChecksum
            );
            System.out.flush();
        }
    }

    public static void main(String[] args) throws Exception {
        int warmupCount = 0;
        String engineLabel = "clarity";
        List<String> files = new ArrayList<>();
        for (int i = 0; i < args.length; i++) {
            if ("--warmup".equals(args[i]) && i + 1 < args.length) {
                warmupCount = Integer.parseInt(args[++i]);
            } else if ("--label".equals(args[i]) && i + 1 < args.length) {
                engineLabel = args[++i];
            } else {
                files.add(args[i]);
            }
        }
        if (files.isEmpty()) {
            System.err.println("Usage: ClarityBench [--warmup N] [--label name] <replay.dem>...");
            System.exit(2);
        }
        for (int i = 0; i < files.size(); i++) {
            boolean emit = i >= warmupCount;
            runOne(files.get(i), emit, engineLabel);
        }
    }
}
