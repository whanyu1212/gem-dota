import { existsSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";
import data from "../src/data/readiness/index.json";
import { readinessFigure } from "../src/figures/readiness";
import { inspector, lineups, seconds, type Opening } from "../src/lib/readiness-data";
import type { FightData } from "../src/lib/fight-playback";

const example = data.fights[24];
const huskar = example.rows.find(row => row.hero.name === "Huskar")!;

it("renders the article's example before hydration with the site's base path", () => {
  const { open } = readinessFigure("/gem-dota/");
  expect(open).toContain("Opening tick 74306");
  expect(open).toContain("28:10");
  expect(open.match(/<details /g)).toHaveLength(10);
  expect(open).toContain(`data-player="${huskar.id}" open`);
  expect(open).toContain('/gem-dota/figures/readiness/items/roshans_banner.png');
  expect(open).toContain("1,174");
  expect(open).toContain("3,455");
});

it("keeps separate age and observation columns for the selected hero", () => {
  const html = inspector(example, data.items, "/", huskar.id);
  expect(html).toContain("74304</span><span>2<");
  expect(html).toContain("73268</span><span>1,038<");
  expect(html).toContain("73820</span><span>486<");
  expect(html).toContain("Life Break");
  expect(html).toContain("Inner Fire");
});

it("shows a dead hero's zero timer next to the respawn countdown", () => {
  const fight = data.fights[29];
  const html = inspector(fight, data.items, "/", huskar.id);
  expect(html).toContain("Dead");
  expect(html).toMatch(/Respawn <b[^>]*>71.1s/);
  expect(html).toMatch(/Blink <b[^>]*>0s/);
  expect(lineups(fight, data.items, "/")).toContain("3 / 5 alive");
});

it("does not invent a team for an absent sample or turn unknown items into empty slots", () => {
  const fight: Opening = {
    ...example,
    rows: [
      { id: 0, hero: null },
      { id: 1, hero: { ...huskar.hero, slots: ["?", "unknown", null], name: "<script>" } },
      { id: 2, hero: { ...huskar.hero, slots: null } },
    ],
  };
  const html = lineups(fight, { unknown: '"><script>' }, "/");
  expect(html).toContain("Player slot 0");
  expect(html).toContain("2 / 2 alive");
  expect(html).toContain("Main inventory 1 · Unknown");
  expect(html).toContain("Main inventory 3 · Empty");
  expect(html).toContain("Inventory unavailable");
  expect(html).not.toContain("<script>");
});

it("distinguishes missing, zero and positive cooldowns below display precision", () => {
  expect([null, 0, 0.001, 52.901].map(seconds)).toEqual(["—", "0s", "<0.1s", "52.9s"]);
});

it("ships all 33 openings with matching playbacks, icons and causal observations", () => {
  expect(data.fights).toHaveLength(33);
  const icons = new Set<string>();
  for (const [index, fight] of data.fights.entries()) {
    const file = new URL(`../src/data/readiness/${index + 1}.json`, import.meta.url);
    const clip = JSON.parse(readFileSync(file, "utf8"));
    expect(clip).toMatchObject({ match: 8974053011, number: index + 1, tick: fight.tick });
    expect([fight.match, fight.number]).toEqual([clip.match, clip.number]);
    expect((clip.data as FightData).heroes.some(h => h.runs.length)).toBe(true);
    expect(new Set(fight.rows.map(row => row.id)).size).toBe(10);
    for (const { hero } of fight.rows) {
      icons.add(`heroes/${hero.icon}`);
      for (const item of hero.slots) if (item && item !== "?") icons.add(`items/${item}`);
      for (const tick of [hero.sample, hero.inventory, hero.bkb.tick, hero.blink.tick, hero.first.tick, hero.ultimate.tick, hero.respawn.tick]) {
        if (tick !== null) expect(tick).toBeLessThanOrEqual(fight.tick);
      }
    }
  }
  for (const icon of icons) {
    expect(existsSync(new URL(`../public/figures/readiness/${icon}.png`, import.meta.url)), icon).toBe(true);
  }
});

it.each([[17, "71.9s"], [18, "65.3s"]])("tracks Infest while Consume occupies slot 5 in fight %i", (n, remaining) => {
  const row = data.fights[Number(n) - 1].rows.find(r => r.hero.name === "Lifestealer")!;
  expect(row.hero.ultimate.name).toBe("Infest");
  expect(seconds(row.hero.ultimate.seconds)).toBe(remaining);
});
