/** One unpaused replay window. A change is [replay tick, last observed seconds]. */
import data from "../data/cooldowns.json";
import { seconds } from "./readiness-data";

export const { windows, match, ticksPerSecond } = data;
export type WindowData = (typeof windows)[number];
export type Lane = WindowData["lanes"][number];

export function clock(fight: WindowData, tick: number): string {
  return fight.clock.findLast((c) => c.tick <= tick)!.time;
}

export function reading(lane: Lane, tick: number): string {
  const value = lane.changes.findLast(([at]) => at <= tick)?.[1];
  return value === 0 ? "0.0s" : seconds(value ?? null);
}

export function percent(fight: WindowData, tick: number) {
  return `${((100 * (tick - fight.start)) / (fight.end - fight.start)).toFixed(3)}%`;
}

/** Keep zero crossings separate from casts, even within one displayed second. */
export function bands(lane: Lane, end: number) {
  const starts = lane.changes.filter(([, value], i, rows) => i === 0 || (value === 0) !== (rows[i - 1][1] === 0));
  return starts.map(([tick, value], i) => ({
    zero: value === 0,
    length: (starts[i + 1]?.[0] ?? end) - tick,
  }));
}

export interface Moment {
  tick: number;
  label: string;
  detail: string;
}

// The annotations describe these three windows only. Jump ticks come from the
// combat log and slot observations, never from the displayed clock or a countdown.
function highlights(fight: WindowData): Moment[] {
  const [eye, wall, willow, curse] = fight.lanes;
  const death = fight.deaths[0].tick;
  const opening = { tick: fight.start, label: "Opening" };
  const first = { tick: death, label: "First death" };
  switch (fight.number) {
    case 20:
      return [
        { ...opening, detail: "All four timers are positive. Razor cast Eye of the Storm at 19:36." },
        {
          tick: wall.casts[0],
          label: "Wall cast",
          detail: "Wall of Replica hits Bounty Hunter and Lifestealer. Terrorize and Winter’s Curse both show zero.",
        },
        { ...first, detail: "Dazzle dies. Eye of the Storm deals 45 damage to Bounty Hunter on the same tick." },
        {
          tick: curse.casts[0],
          label: "Curse cast",
          detail: "Winter Wyvern casts Winter’s Curse on Underlord. Terrorize still shows zero.",
        },
      ];
    case 26:
      return [
        {
          ...opening,
          detail: "Only Wall of Replica has a positive timer. The other three zeros come from earlier observations.",
        },
        { ...first, detail: "Dazzle dies before the first of the three tracked casts." },
        {
          tick: curse.casts[0],
          label: "Curse cast",
          detail: "Winter Wyvern curses Underlord. Razor casts Eye of the Storm six ticks later.",
        },
        {
          tick: willow.casts[0],
          label: "Terrorize",
          detail: "Dark Willow casts Terrorize. All four timers now show positive values.",
        },
      ];
    case 30:
      return [
        { ...opening, detail: "All four timers are positive. Razor has 10.5 seconds left on Eye of the Storm." },
        {
          tick: eye.changes.find(([, v]) => v === 0)![0],
          label: "Eye at zero",
          detail: "Eye of the Storm reaches zero. The next cast comes four ticks later.",
        },
        {
          tick: eye.casts[0],
          label: "Eye cast",
          detail: "Razor casts Eye of the Storm. Its timer jumps to 60 seconds.",
        },
        { ...first, detail: "Dark Willow dies with Terrorize still on cooldown." },
      ];
    default:
      throw new Error(`No cooldown annotations for fight ${fight.number}`);
  }
}

export function score(fight: WindowData) {
  const { radiant, dire } = fight;
  if (radiant > dire) return `Radiant ${radiant}–${dire}`;
  return `${dire === radiant ? "Draw" : "Dire"} ${dire}–${radiant}`;
}

export function scenario(fight: WindowData) {
  const jumps = highlights(fight);
  const events: Moment[] = [...jumps, { tick: fight.end, label: "Window closed", detail: `Kills · ${score(fight)}` }];
  for (const lane of fight.lanes) {
    for (const [tick, value] of lane.changes) {
      if (tick > fight.start && value === 0) {
        events.push({ tick, label: "Cooldown", detail: `${lane.spell} reaches zero.` });
      }
    }
    for (const tick of lane.casts) {
      events.push({ tick, label: "Cast", detail: `${lane.hero} casts ${lane.spell}.` });
    }
  }
  for (const death of fight.deaths.slice(1)) {
    events.push({ tick: death.tick, label: "Death", detail: `${death.hero} dies.` });
  }
  // The selected highlight takes precedence over the generic event at that tick.
  events.sort((a, b) => b.tick - a.tick);
  return { fight, jumps, eventAt: (tick: number) => events.find((e) => e.tick <= tick)! };
}

export type Scenario = ReturnType<typeof scenario>;
export const lead = scenario(windows[0]);
export const initialTick = lead.jumps[1].tick;

/** Keep the inspection anchored at the opening, independently of playback. */
export function inspection(fight: WindowData, lane: Lane) {
  const age = (fight.start - lane.observed).toLocaleString("en-US");
  const zero = lane.changes.find(([, value]) => value === 0);
  const evidence = [
    `Opening reading from tick ${lane.observed} (${age} ticks old).`,
    zero && zero[0] > fight.start ? `First zero at ${clock(fight, zero[0])}.` : "",
    lane.casts.length ? `Cast at ${lane.casts.map((t) => clock(fight, t)).join(", ")}.` : "No cast in this window.",
    lane.icon === "razor" ? `Eye of the Storm dealt ${fight.stormDamage} damage to heroes in this window.` : "",
  ];
  return {
    label: lane.hero,
    context: `Before open ${lane.previous ?? "—"} · After open ${lane.next ?? "none logged"}`,
    detail: evidence.filter(Boolean).join(" "),
  };
}
