import { existsSync } from "node:fs";
import { expect, it } from "vitest";
import { couriersFigure } from "../src/figures/couriers";
import { chart, scores } from "../src/lib/couriers-chart";
import {
  cargo,
  centaur,
  start,
  loadScenario,
  momentAt,
  journey,
  observedAt,
  options,
  reading,
  seek,
  toggleDetail,
} from "../src/lib/couriers-data";
import { inspector } from "../src/lib/couriers-inspector";

const wyvern = await loadScenario(2);
const shaker = await loadScenario(1);
const example = start(wyvern);
const { death, events, frameAt, nearest, replay, shipment } = wyvern;

it("renders Centaur’s death and Tango charges at build time under a base path", () => {
  const { open } = couriersFigure("/gem-dota/");
  expect(open).toContain("Tick 28252");
  expect(open).toContain("00:50");
  expect(open).toContain("Tango</span><span>3</span><span>0");
  expect(open).toContain("/gem-dota/figures/couriers/heroes/silencer.png");
  expect(open).toContain("824 / 880");
  expect(open).toContain("255 / 255");
  expect(open).toContain("Dire +57");
  expect(open).toContain('data-case="0" aria-pressed="true"');
  expect(open).toContain("Earthshaker");
  expect(open).toContain("Wyvern");
  expect(open).not.toContain("See all five");
});

it("renders the Wyvern death and both charge counts on a site under a base path", () => {
  const open = chart(example, "/gem-dota/figures/") + inspector(example, "/gem-dota/figures/");
  expect(open).toContain("Tick 33916");
  expect(open).toContain("05:44");
  expect(open).toContain("Bounty Hunter");
  expect(open).toContain("33792 · 124 ticks old");
  expect(open).toContain("33546 · 370 ticks old");
  expect(open).toContain("Ward Dispenser</span><span>1</span><span>1");
  expect(open).toContain("Magic Stick</span><span>0</span><span>0");
  expect(open).toContain("/gem-dota/figures/readiness/heroes/winter_wyvern.png");
  expect(open).toContain('data-jump="35716"');
});

it("separates mid visits from top lane assignments and reads all metrics at the exact tick", () => {
  expect(example.frame.states[1].location).toBe("mid");
  expect(replay.visits).toContainEqual([332, 406]);
  expect(replay.kills.map((k) => k.victim)).toEqual(["Underlord", "Underlord", "Dazzle", "Underlord"]);
  [319, 689, 6, 9].forEach((gap, metric) => expect(scores({ ...example, metric })).toContain("Dire +" + gap));
  expect(nearest(0).time).toBe("00:00");
  expect(nearest(600).time).toBe("10:00");
  expect(nearest(344).tick).not.toBe(death);
});

it("follows the same Magic Stick into the stash and main inventory while retaining the five items", () => {
  const stick = cargo(example).selected;
  expect(stick.handle).toBe(2361303);
  expect(journey(example, stick).map((s) => s.location)).toEqual([
    "stash",
    "courier",
    "death",
    "alive",
    "stash",
    "main",
  ]);
  const stored = seek(example, frameAt(36022), 1, true);
  const equipped = seek(stored, frameAt(36204), 1, true);
  expect(cargo(equipped).items).toBe(shipment);
  expect(cargo(equipped).label).toBe("Cargo at 05:44");
  expect(observedAt(equipped, stick)).toMatchObject({ location: "main", slot: 4 });
  expect(cargo(seek(equipped, nearest(430))).items).toHaveLength(0);
});

it("keeps the metric, handle and tick through zoom and back, including the brief backpack reading", () => {
  const ward = shipment[4];
  const zoom = toggleDetail({ ...example, metric: 1, handle: ward.handle });
  expect(chart(zoom, "/").match(/class="track gantt"/g)).toHaveLength(5);
  expect(options(zoom).every((e) => e.owner === 1)).toBe(true);
  const first = seek(zoom, frameAt(36204));
  const next = seek(first, frameAt(36206));
  expect(observedAt(first, ward)?.location).toBe("stash");
  expect(observedAt(next, ward)?.location).toBe("backpack");
  expect(inspector(next, "/")).toContain("1 primary · 1 secondary");
  expect(toggleDetail(next)).toMatchObject({ detail: false, metric: 1, handle: ward.handle, frame: { tick: 36206 } });
  expect(cargo(toggleDetail(next)).selected).toBe(ward);
});

it("distinguishes empty deaths, delivered items, stash returns and missing data", () => {
  const empty = seek(example, frameAt(30256), 0);
  expect(inspector(empty, "/")).toContain("All 25 slots were observed empty");
  const delivery = seek(empty, frameAt(24912));
  expect(cargo(delivery).items[0].key).toBe("tango");
  expect(inspector(delivery, "/")).toContain("Before transfer");
  expect(events.find((e) => e.tick === 36022)?.kind).toBe("stash");
  expect(events.find((e) => e.tick === 33318)?.kind).toBe("clear");
  expect(() => reading({}, 123)).toThrow("Missing courier observation");
  expect(() => frameAt(-1)).toThrow("Missing courier frame");
});

it.each([centaur, shaker, wyvern])("resolves every event, journey, observation and icon for $item", (scenario) => {
  const { events, frameAt, replay } = scenario;
  const example = start(scenario);
  expect(events).toHaveLength([11, 8, 25][scenario.index]);
  for (const { tick, owner } of events) {
    const view = seek(example, frameAt(tick), owner);
    expect(inspector(view, "/")).not.toMatch(/undefined|NaN/);
    for (const item of cargo(view).items) {
      const icon = replay.items[item.key].icon;
      expect(existsSync(new URL(`../public/figures/${icon}`, import.meta.url)), icon).toBe(true);
      for (const step of journey(view, item)) {
        if (step.tick >= replay.frames[0].tick) expect(frameAt(step.tick).time).toBe(step.time);
      }
    }
  }
  for (const f of replay.frames)
    for (const [i, state] of f.states.entries()) {
      expect(state.maxHp).toBeGreaterThan(0);
      expect(state.maxMana).toBeGreaterThan(0);
      expect(state.sample).toBeLessThanOrEqual(f.tick);
      expect(state.inventory).toBeLessThanOrEqual(f.tick);
      expect(replay.couriers[i].inventories[state.inventory]).toBeDefined();
    }
});

it("uses the selected item's first pickup tick even when the clock reads 07:00 for both", () => {
  const focus = toggleDetail(example);
  for (const item of shipment) {
    const view = { ...focus, handle: item.handle };
    const pickup = options(view).find((e) => e.kind === "pickup")!;
    expect(pickup.tick).toBe(item.slot < 3 ? 36204 : 36206);
    expect(observedAt(seek(view, frameAt(pickup.tick)), item)?.location).toBe(item.slot < 3 ? "main" : "backpack");
  }
});

it("reports an unavailable lane when the sampled hero is outside the lane grid", () => {
  const view = seek(example, frameAt(36594), 0);
  expect(inspector(view, "/")).toContain("Lane unknown");
});

it("aligns Centaur’s low HP and direct delivery with the Tango’s exact handle", () => {
  const view = start(centaur);
  const item = cargo(view).selected;
  expect(item.handle).toBe(15124210);
  expect(
    journey(view, item)
      .slice(0, 4)
      .map((step) => step.tick),
  ).toEqual([27232, 27244, 28252, 31016]);
  const low = seek(view, centaur.nearest(131));
  expect(chart(low, "/")).toContain("316 / 960");
  expect(observedAt(low, item)?.location).toBe("courier");
  const delivered = seek(low, centaur.frameAt(31016));
  expect(observedAt(delivered, item)).toMatchObject({ location: "main", slot: 2 });
  expect(scores(delivered)).toContain("Dire +176");
  expect(scores(seek(view, centaur.nearest(360)))).toContain("Dire +1,510");
  expect(toggleDetail(view)).toBe(view);
});

it("changes matches without carrying a pinned item, selected owner or zoom across replays", () => {
  const old = toggleDetail({ ...example, metric: 1 });
  const mid = start(shaker, old.metric);
  expect(mid).toMatchObject({ owner: 0, detail: false, metric: 1, handle: 9832772, frame: { tick: 32108 } });
  expect(chart(mid, "/")).toContain("Mid lane");
  expect(chart(mid, "/")).not.toContain("Wyvern mid");
  expect(inspector(mid, "/")).toContain("Sand King");
  const low = seek(mid, shaker.nearest(268));
  expect(chart(low, "/")).toContain("12 / 423");
  expect(observedAt(low, cargo(low).selected)?.location).toBe("courier");
  expect(observedAt(seek(mid, shaker.frameAt(34898)), cargo(low).selected)).toMatchObject({
    location: "main",
    slot: 4,
  });
  expect(scores(seek(start(shaker), shaker.nearest(360)))).toContain("Radiant +334");
});

it("keeps the owner’s HP and mana aligned when switching to Razor", () => {
  const razor = seek(example, example.frame, 0);
  expect(chart(razor, "/")).toContain("Razor sampled health");
  expect(chart(razor, "/")).not.toContain("Winter Wyvern sampled health");
  expect(chart(razor, "/")).toContain(razor.frame.states[0].hp + " / " + razor.frame.states[0].maxHp);
});

it("selects the Ward Dispenser when jumping from Razor to the 07:18 moment", () => {
  const razor = seek(example, example.frame, 0);
  const wards = momentAt(razor, 36726);
  expect(wards).toMatchObject({ owner: 1, handle: 1099454, frame: { tick: 36726 } });
  expect(observedAt(wards, cargo(wards).selected)).toMatchObject({ location: "main", slot: 5 });
  expect(cargo(wards).items).toBe(shipment);
});
