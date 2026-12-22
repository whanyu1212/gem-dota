/** The two views share one tick, metric and selected full item handle. */
import snapshot from "../data/couriers.json";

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
  states: { location: string; alive: boolean; sample: number; inventory: number }[];
}

interface Replay {
  match: number;
  frames: Frame[];
  couriers: Courier[];
  items: Record<string, { name: string; icon: string }>;
  kills: { tick: number; victim: string }[];
  visits: number[][];
}

// The two couriers have disjoint observation ticks and item handles.
// Missing keys are data errors, never evidence of an empty inventory.
export function reading<T>(rows: Partial<Record<number, T[]>>, key: number): T[] {
  const row = rows[key];
  if (!row) throw new Error("Missing courier observation for " + key);
  return row;
}

export const replay: Replay = snapshot;
export const owners = ["Razor", "Winter Wyvern"];
export const metrics = ["Net worth", "XP", "Last hits", "Denies"];
export const death = 33916;
const later = 35716;
const byTick = new Map(replay.frames.map((f) => [f.tick, f]));

export function frameAt(tick: number): Frame {
  const frame = byTick.get(tick);
  if (!frame) throw new Error(`Missing courier frame at tick ${tick}`);
  return frame;
}

export function nearest(second: number): Frame {
  return replay.frames.reduce((a, b) => (Math.abs(b.s - second) < Math.abs(a.s - second) ? b : a));
}

export interface View {
  frame: Frame;
  metric: number;
  owner: number;
  handle: number;
  detail: boolean;
  // A journey step can be outside the period during which the item was aboard.
  pinned?: Frame;
}

export const example: View = { frame: frameAt(death), owner: 1, metric: 0, handle: 2361303, detail: false };
export const shipment = reading(replay.couriers[1].inventories, example.frame.states[1].inventory);
const belongs = (handle: number) => shipment.some((i) => i.handle === handle);

const names: Record<string, string> = {
  load: "Cargo loaded",
  delivery: "Delivered",
  clear: "Cargo cleared",
  stash: "Back to stash",
  death: "Courier killed",
  alive: "Observed alive",
  pickup: "Hero inventory",
};

export const events = replay.couriers
  .flatMap((c, owner) => c.events.map((e) => ({ ...e, label: names[e.kind], owner })))
  .sort((a, b) => a.tick - b.tick);

export function inWindow(tick: number): boolean {
  const s = byTick.get(tick)?.s;
  return s !== undefined && s >= 300 && s <= 450;
}

export function options(view: View) {
  if (!view.detail) return events;
  // The five items moved to the hero on two different ticks within 07:00.
  const pickup = reading(replay.couriers[1].traces, view.handle).find(
    (step) => step.tick > later && (step.location === "main" || step.location === "backpack"),
  );
  const choices = events.filter((e) => e.owner === 1 && inWindow(e.tick));
  choices.push({ tick: later, kind: "alive", label: names.alive, owner: 1 });
  if (pickup) choices.push({ tick: pickup.tick, kind: "pickup", label: names.pickup, owner: 1 });
  return choices.sort((a, b) => a.tick - b.tick);
}

export function cargo(view: View) {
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

export function toggleDetail(view: View): View {
  const detail = !view.detail;
  const frame = inWindow(view.frame.tick) ? view.frame : example.frame;
  const handle = belongs(view.handle) ? view.handle : example.handle;
  return { ...view, detail, frame, owner: 1, handle, pinned: detail ? undefined : example.frame };
}

export function journey(view: View, item: Item): Step[] {
  const trace = reading(replay.couriers[view.owner].traces, item.handle);
  if (!belongs(item.handle)) return trace;
  const steps = trace.filter((s) => inWindow(s.tick));
  for (const [tick, location] of [
    [death, "death"],
    [later, "alive"],
  ] as const) {
    steps.push({ tick, location, slot: null, time: frameAt(tick).time });
  }
  return steps.sort((a, b) => a.tick - b.tick);
}

export function observedAt(view: View, item: Item) {
  return reading(replay.couriers[view.owner].traces, item.handle)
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
