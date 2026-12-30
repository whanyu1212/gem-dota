import { expect, it } from "vitest";
import pushes from "../src/data/unit-pushes.json";
import { breakdown, contributionsFigure } from "../src/figures/unit-contributions";
import { damage, pushesFigure } from "../src/figures/unit-pushes";

it("starts on Enigma and preserves totals across phase and fight filters", () => {
  expect(contributionsFigure().open).toContain("Eidolons · 80.6% of 568");
  const all = breakdown(0, "Last hits", 0, false);
  expect(all.totals.at(-1)).toEqual([110, 458]);
  const phases = [1, 2, 3].map((phase) => breakdown(0, "Last hits", phase, true));
  expect(phases.reduce((n, p) => n + p.units, 0)).toBe(458);
  expect(phases.flatMap((p) => p.details).reduce((n, [, pair]) => n + pair[0], 0)).toBe(110);
  expect(breakdown(1, "Barracks", 0, false).details).toEqual([]);
});

it("compares each hit, keeping the boundary near and dead separate from unknown", () => {
  expect(
    damage(
      [
        [0, 10, 1600],
        [1, 20, 1601],
        [2, 30, "unknown"],
        [3, 40, "dead"],
      ],
      1600,
    ),
  ).toEqual({ near: 10, remote: 20, unknown: 30, dead: 40, all: 100 });
});

it("opens on the mixed-distance Invoker push and accounts for every building hit", () => {
  const { open } = pushesFigure("/gem-dota/");
  expect(open).toContain("/gem-dota/figures/map.webp");
  expect(open).toContain("1,357 unit damage · 879 remote");
  expect(open).toContain("HP 2,265 → 500");
  for (const [index, sample] of pushes.entries()) {
    const hits = sample.clips.flatMap((clip) => clip.hits);
    const buildingDamage = breakdown(index, "Towers", 0, false).units + breakdown(index, "Barracks", 0, false).units;
    expect(hits.reduce((total, hit) => total + Number(hit[1]), 0)).toBe(buildingDamage);
    for (const clip of sample.clips) {
      expect(clip.frames.length).toBeGreaterThan(1);
      expect(clip.frames.at(-1)!.t).toBeGreaterThanOrEqual(Number(clip.hits.at(-1)![0]));
      if (!clip.building) expect(clip.hits.every((hit) => hit[2] === "unknown")).toBe(true);
    }
  }
});
