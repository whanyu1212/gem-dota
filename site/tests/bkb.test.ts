import { existsSync } from "node:fs";
import { expect, it } from "vitest";
import data from "../src/data/bkb.json";
import { bkbFigure } from "../src/figures/bkb";

const { open } = bkbFigure("/gem-dota/");
const [ember, team, earth] = data.examples;

it("opens on Ember’s two readings and his activation, with all six disclosures rendered", () => {
  expect(open).toContain('id="bkb-case-0" name="bkb-case" checked');
  expect(open).toContain('name="bkb-event-8974053011" checked aria-controls="bkb-event-8974053011-2-panel"');
  expect(open.match(/<details class="bkb-damage">/g)).toHaveLength(6);
  expect(open).toContain("Damage <b>2,023</b>");
  expect(open).toContain("Damage <b>526</b>");
  expect(open).toContain("9,299 ticks");
  expect(open).toContain("74.6<span>s</span>");
  expect(ember.deaths.map(r => [r.time, r.handle, r.lastUse])).toEqual([
    ["30:04", 3066701, null], ["30:38", 3066701, "30:18"],
  ]);
});

it("keeps the three Black Hole deaths separate and includes pure and other damage", () => {
  expect(team.deaths.map(r => [r.hero, r.seconds.toFixed(1), r.query - r.observed])).toEqual([
    ["kunkka", "0.0", 10765], ["chaos_knight", "86.9", 1], ["earthshaker", "74.7", 1],
  ]);
  expect(open).toContain("pure<b>1,089</b>");
  expect(open).toContain("other<b>225</b>");
  expect(open).toContain("Earthshaker activates BKB");
});

it("shows the overlap on the game clock and preserves the empty slot", () => {
  expect(earth.deaths[0].slots[5]).toBeNull();
  expect(open).toContain("Slot 5 · Empty");
  expect(open).toContain("0.67 s");
  expect(open).toContain("Ice Blast dealt the final <b>394</b>");
});

it("links the selected controls to unique panels and every local image under the base path", () => {
  const ids = [...open.matchAll(/ id="([^"]+)"/g)].map(m => m[1]);
  expect(new Set(ids).size).toBe(ids.length);
  for (const [, target] of open.matchAll(/(?:for|aria-controls)="([^"]+)"/g)) expect(ids).toContain(target);
  for (const [, src] of open.matchAll(/<img src="([^"]+)"/g)) {
    expect(src).toMatch(/^\/gem-dota\/figures\//);
    expect(existsSync("public/" + src.slice("/gem-dota/".length)), src).toBe(true);
  }
});

it("matches every highlighted slot and uses strictly pre-death observations", () => {
  for (const r of [...ember.deaths, ...team.deaths, ...earth.deaths]) {
    expect(r.slots[r.slot]).toBe("black_king_bar");
    expect(r.query).toBe(r.death - 1);
    expect(r.inventory).toBeLessThanOrEqual(r.query);
    expect(r.observed).toBeLessThanOrEqual(r.query);
    if (r.lastUseTick !== null) expect(r.lastUseTick).toBeLessThan(r.death);
  }
});
