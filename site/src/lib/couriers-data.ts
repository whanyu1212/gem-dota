/** The two views share one tick, metric and selected full item handle. */
import snapshot from "../data/couriers-centaur.json";

export interface Item {
  key: string;
  slot: number;
  handle: number;
  charges: number | null;
  secondary: number | null;
}

interface Step {
  tick: number;
  time: string;
  location: string;
  slot: number | null;
}

interface CourierEvent {
  tick: number;
  kind: string;
  killer?: string;
}

interface Courier {
  handle: number;
  owner: number;
  events: CourierEvent[];
  inventories: Partial<Record<number, Item[]>>;
  traces: Partial<Record<number, Step[]>>;
}

export interface Frame {
  tick: number;
  time: string;
  s: number;
  dire: number[];
  radiant: number[];
  states: {
    location: string;
    alive: boolean;
    sample: number;
    inventory: number;
    hp: number;
    maxHp: number;
    mana: number;
    maxMana: number;
  }[];
}

interface Replay {
  match: number;
  frames: Frame[];
  couriers: Courier[];
  items: Record<string, { name: string; icon: string }>;
  kills: { tick: number; victim: string }[];
  visits: number[][];
}

// A handle and its observation ticks are scoped to the selected replay.
// Missing keys are data errors, never evidence of an empty inventory.
export function reading<T>(rows: Partial<Record<number, T[]>>, key: number): T[] {
  const row = rows[key];
  if (!row) throw new Error("Missing courier observation for " + key);
  return row;
}

export const metrics = ["Net worth", "XP", "Last hits", "Denies"];
const names: Record<string, string> = {
  load: "Cargo loaded",
  delivery: "Delivered",
  clear: "Cargo cleared",
  stash: "Back to stash",
  death: "Courier killed",
  alive: "Observed alive",
  pickup: "Hero inventory",
};

export const cases = [
  { name: "Centaur", icon: "centaur", title: "Under pressure" },
  { name: "Earthshaker", icon: "earthshaker", title: "Playing through it" },
  { name: "Wyvern", icon: "winter_wyvern", title: "Winning despite it" },
] as const;

interface Setting {
  index: number;
  lane: string;
  dire: string[];
  radiant: string[];
  owners: string[];
  owner: number;
  death: number;
  item: string;
  // Fixed observations from the replay, distinct from scrubber samples.
  moments: { label: string; tick: number; item?: string }[];
  takeaway: string;
}

function scenario(replay: Replay, config: Setting) {
  const byTick = new Map(replay.frames.map((f) => [f.tick, f]));
  function frameAt(tick: number): Frame {
    const frame = byTick.get(tick);
    if (!frame) throw new Error(`Missing courier frame at tick ${tick}`);
    return frame;
  }
  function nearest(second: number): Frame {
    return replay.frames.reduce((a, b) => (Math.abs(b.s - second) < Math.abs(a.s - second) ? b : a));
  }
  const { death, owner, item } = config;
  const opening = frameAt(death);
  const shipment = reading(replay.couriers[owner].inventories, opening.states[owner].inventory);
  const selected = shipment.find((i) => i.key === item);
  if (!selected) throw new Error(`Missing ${item} in match ${replay.match}`);
  const events = replay.couriers
    .flatMap((c, i) => c.events.map((e) => ({ ...e, label: names[e.kind], owner: i })))
    .sort((a, b) => a.tick - b.tick);
  const moments = [
    { tick: death, label: "Courier killed" },
    ...config.moments,
    { tick: nearest(360).tick, label: "Lane at 6 min" },
  ]
    .sort((a, b) => a.tick - b.tick)
    .map((m) => ({ ...m, frame: frameAt(m.tick) }));
  const limits = metrics.map((_, i) => {
    const values = replay.frames.map((f) => f.dire[i] - f.radiant[i]);
    const step = i < 2 ? 100 : 2;
    return [
      Math.max(1, Math.ceil(Math.max(...values) / step)) * step,
      Math.min(-1, Math.floor(Math.min(...values) / step)) * step,
    ];
  });
  return { ...config, replay, events, frameAt, nearest, opening, shipment, handle: selected.handle, moments, limits };
}

export type Scenario = ReturnType<typeof scenario>;
export const centaur = scenario(snapshot, {
  index: 0,
  lane: "Top",
  dire: ["Lycan", "Silencer"],
  radiant: ["Centaur", "Ringmaster"],
  owners: ["Centaur Warrunner"],
  owner: 0,
  death: 28252,
  item: "tango",
  moments: [
    { tick: 30680, label: "316 HP" },
    { tick: 31016, label: "Tangos arrive" },
    { tick: 31658, label: "First Tango" },
    { tick: 32804, label: "Kill trade" },
  ],
  takeaway:
    "Centaur stayed top while he waited. His pair trailed by 176 net worth at 02:22 and by 1,510 at 06:00. Most of the gap opened after delivery.",
});

const wyvernDeath = 33916;
const later = 35716;
export async function loadScenario(index: number): Promise<Scenario> {
  if (index === 0) return centaur;
  if (!cases[index]) throw new Error("Unknown courier scenario");
  if (index === 1) {
    const { default: mid } = await import("../data/couriers-earthshaker.json");
    return scenario(mid, {
      index: 1,
      lane: "Mid",
      dire: ["Sand King"],
      radiant: ["Earthshaker"],
      owners: ["Earthshaker"],
      owner: 0,
      death: 32108,
      item: "magic_stick",
      moments: [
        { tick: 34311, label: "12 mana" },
        { tick: 34581, label: "357 HP" },
        { tick: 34898, label: "Stick arrives" },
        { tick: 35102, label: "First charge" },
      ],
      takeaway:
        "Earthshaker had an empty Bottle and about 12 mana at 04:28. He stayed mid and led Sand King by 334 net worth at 06:00.",
    });
  }
  const { default: top } = await import("../data/couriers.json");
  return scenario(top, {
    index: 2,
    lane: "Top",
    dire: ["Razor", "Winter Wyvern"],
    radiant: ["Underlord", "Bounty Hunter"],
    owners: ["Razor", "Winter Wyvern"],
    owner: 1,
    death: wyvernDeath,
    item: "magic_stick",
    moments: [
      { tick: later, label: "Seen alive" },
      { tick: 36022, label: "Stash" },
      { tick: 36204, label: "Stick on hero" },
      { tick: 36726, label: "Wards in slot 5", item: "ward_dispenser" },
    ],
    takeaway:
      "Wyvern was in mid at 05:44. Razor killed Underlord and Dazzle on top before the five items reached Wyvern. The Dire pair led by 1,520 net worth at 10:00.",
  });
}

export interface View {
  scenario: Scenario;
  frame: Frame;
  metric: number;
  owner: number;
  handle: number;
  detail: boolean;
  // A journey step can be outside the period during which the item was aboard.
  pinned?: Frame;
}
export function start(scenario: Scenario, metric = 0): View {
  return { scenario, frame: scenario.opening, metric, owner: scenario.owner, handle: scenario.handle, detail: false };
}
export function belongs(scenario: Scenario, handle: number) {
  return scenario.shipment.some((i) => i.handle === handle);
}
function inWindow(scenario: Scenario, tick: number) {
  if (tick < scenario.replay.frames[0].tick) return false;
  const { s } = scenario.frameAt(tick);
  return s >= 300 && s <= 450;
}
export function options(view: View) {
  const { events, replay } = view.scenario;
  if (!view.detail) return events;
  // The five items moved to the hero on two different ticks within 07:00.
  const pickup = reading(replay.couriers[1].traces, view.handle).find(
    (step) => step.tick > later && (step.location === "main" || step.location === "backpack"),
  );
  const choices = events.filter((e) => e.owner === 1 && inWindow(view.scenario, e.tick));
  choices.push({ tick: later, kind: "alive", label: names.alive, owner: 1 });
  if (pickup) choices.push({ tick: pickup.tick, kind: "pickup", label: names.pickup, owner: 1 });
  return choices.sort((a, b) => a.tick - b.tick);
}

export function cargo(view: View) {
  const { replay, events, shipment } = view.scenario;
  const frame = view.pinned ?? view.frame;
  const courier = replay.couriers[view.owner];
  const event = events.find((e) => e.tick === frame.tick && e.owner === view.owner);
  const outgoing = event && ["delivery", "clear", "stash"].includes(event.kind);
  const inventory = outgoing
    ? Math.max(
        ...Object.keys(courier.inventories)
          .map(Number)
          .filter((t) => t < frame.tick),
      )
    : frame.states[view.owner].inventory;
  const items = view.detail ? shipment : reading(courier.inventories, inventory);
  const selected = items.find((i) => i.handle === view.handle) ?? items[0];
  const label = view.detail ? "Cargo at death" : outgoing ? "Before transfer" : `Cargo at ${frame.time}`;
  return { items, selected, label, courier };
}

/** Navigation resets pinned cargo except while following the same item. */
export function seek(view: View, frame: Frame, owner = view.owner, follow = false): View {
  const pinned = follow ? (view.pinned ?? view.frame) : undefined;
  const next = { ...view, frame, owner, pinned };
  return { ...next, handle: cargo(next).selected?.handle ?? view.handle };
}

/** Keep the shipment at death visible while inspecting a later hero observation. */
export function momentAt(view: View, tick: number): View {
  const { scenario, metric } = view;
  const moment = scenario.moments.find((m) => m.tick === tick);
  if (!moment) throw new Error("Unknown scenario moment");
  const handle = scenario.shipment.find((item) => item.key === (moment.item ?? scenario.item))?.handle;
  if (handle === undefined) throw new Error("Missing item at scenario moment");
  return { ...start(scenario, metric), handle, frame: moment.frame, pinned: scenario.opening };
}

export function toggleDetail(view: View): View {
  if (view.scenario.index !== 2) return view;
  const example = start(view.scenario);
  const detail = !view.detail;
  const frame = inWindow(view.scenario, view.frame.tick) ? view.frame : example.frame;
  const handle = belongs(view.scenario, view.handle) ? view.handle : example.handle;
  return { ...view, detail, frame, owner: 1, handle, pinned: detail ? undefined : example.frame };
}

export function journey(view: View, item: Item): Step[] {
  const { replay, frameAt, death } = view.scenario;
  const trace = reading(replay.couriers[view.owner].traces, item.handle);
  if (!belongs(view.scenario, item.handle)) return trace;

  const steps = death === wyvernDeath ? trace.filter((s) => inWindow(view.scenario, s.tick)) : [...trace];
  steps.push({ tick: death, location: "death", slot: null, time: frameAt(death).time });
  if (death === wyvernDeath) steps.push({ tick: later, location: "alive", slot: null, time: frameAt(later).time });
  return steps.sort((a, b) => a.tick - b.tick);
}

export function observedAt(view: View, item: Item) {
  return reading(view.scenario.replay.couriers[view.owner].traces, item.handle)
    .filter((s) => s.tick <= view.frame.tick)
    .at(-1);
}

export function locationLabel(step: Step | undefined): string {
  if (!step) return "Not yet seen";
  const locations: Record<string, string> = {
    main: "Main inventory",
    backpack: "Backpack",
    stash: "Stash",
    courier: "Courier",
    unknown: "Untracked",
    tp: "TP",
    death: names.death,
    alive: names.alive,
  };
  const label = locations[step.location];
  return step.slot === null ? label : `${label} · ${step.slot}`;
}
