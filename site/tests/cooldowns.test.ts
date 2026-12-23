import { existsSync } from "node:fs";
import { expect, it } from "vitest";
import { cooldownsFigure } from "../src/figures/cooldowns";
import {
  bands,
  clock,
  initialTick,
  inspection,
  lead,
  reading,
  scenario,
  score,
  windows,
} from "../src/lib/cooldowns-data";

const [opening, comparison, late] = windows;

it("builds fight 20 paused on the Wall cast with the other two windows hidden", () => {
  const { open } = cooldownsFigure("/gem-dota/");
  expect(open).toContain('data-fight="20" aria-pressed="true"');
  expect(open).toContain('data-window="26" hidden');
  expect(open).toContain('data-window="30" hidden');
  expect(open).toContain("/gem-dota/figures/readiness/heroes/razor.png");
  expect(open).toContain('value="59630" aria-valuetext="20:01"');
  expect(open).toContain("Wall of Replica hits Bounty Hunter");
  expect(initialTick).toBe(59630);
  expect(opening.lanes.map((l) => reading(l, initialTick))).toEqual(["45.0s", "100.0s", "0.0s", "0.0s"]);
});

it("keeps the opening values separate from what was cast in each window", () => {
  expect(windows.map((f) => f.lanes.map((l) => reading(l, f.start)))).toEqual([
    ["56.8s", "5.2s", "5.7s", "8.1s"],
    ["0.0s", "52.9s", "0.0s", "0.0s"],
    ["10.5s", "67.4s", "82.0s", "60.3s"],
  ]);
  expect(windows.map(score)).toEqual(["Dire 3–0", "Dire 4–0", "Draw 1–1"]);
  expect(opening.lanes[0]).toMatchObject({ previous: "19:36", casts: [], next: "21:55" });
  expect(opening.stormDamage).toBe(132);
  expect(opening.lanes[2].casts).toEqual([]);
  expect(lead.eventAt(59726).label).toBe("First death");
  expect(comparison.lanes[3].observed).toBe(comparison.start - 14046);
  expect(scenario(comparison).eventAt(77526).label).toBe("Curse cast");
  expect(scenario(comparison).eventAt(77532).detail).toContain("Eye of the Storm");
});

it("keeps a small positive tail and four true zero ticks before the recast at 34:24", () => {
  const eye = late.lanes[0];
  const { jumps, eventAt } = scenario(late);
  expect(jumps.slice(1, 3).map((j) => clock(late, j.tick))).toEqual(["34:24", "34:24"]);
  expect(reading(eye, late.start - 1)).toBe("—");
  expect(reading(eye, 85505)).toBe("<0.1s");
  expect(reading(eye, 85506)).toBe("0.0s");
  expect(eventAt(85509).label).toBe("Eye at zero");
  expect(eventAt(85510).label).toBe("Eye cast");
  expect(reading(eye, 85510)).toBe("60.0s");
  expect(bands(eye, late.end)[1]).toEqual({ zero: true, length: 4 });
});

it.each(windows)("covers the full slider and all jumps in fight $number", (fight) => {
  const { jumps, eventAt } = scenario(fight);
  expect(jumps[0].tick).toBe(fight.start);
  for (const jump of jumps) {
    expect(jump.tick).toBeLessThanOrEqual(fight.end);
    expect(eventAt(jump.tick)).toEqual(jump);
  }
  expect(eventAt(fight.end).label).toBe("Window closed");
  for (const lane of fight.lanes) {
    expect(existsSync(new URL(`../public/figures/readiness/heroes/${lane.icon}.png`, import.meta.url))).toBe(true);
    expect(lane.observed).toBeLessThanOrEqual(fight.start);
    expect(lane.changes[0][0]).toBe(fight.start);
    expect(bands(lane, fight.end).reduce((n, b) => n + b.length, 0)).toBe(fight.end - fight.start);
  }
});

it("inspects the original observation and distinguishes a later cast from one inside the window", () => {
  expect(inspection(comparison, comparison.lanes[3]).detail).toContain("14,046 ticks old");
  const willow = inspection(opening, opening.lanes[2]);
  expect(willow.context).toContain("After open 22:39");
  expect(willow.detail).toContain("First zero at 19:55. No cast in this window.");
  expect(inspection(opening, opening.lanes[0]).detail).toContain("132 damage");
  expect(inspection(late, late.lanes[3]).context).toContain("none logged");
});
