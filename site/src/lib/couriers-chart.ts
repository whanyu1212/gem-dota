import { cases, metrics, reading, type Frame, type Item, type Scenario, type View } from "./couriers-data";

export function escape(text: string): string {
  return text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");
}

export function hero(assets: string, name: string, size = 25) {
  const aliases: Record<string, string> = { "Centaur Warrunner": "centaur", Underlord: "abyssal_underlord" };
  const key = aliases[name] ?? name.toLowerCase().replaceAll(" ", "_");
  const folder = ["centaur", "ringmaster", "lycan", "silencer", "earthshaker", "sand_king"].includes(key)
    ? "couriers"
    : "readiness";
  return `<img width="${size}" height="${size}" alt="" src="${assets}${folder}/heroes/${escape(key)}.png">`;
}

export function itemIcon(assets: string, i: Item, scenario: Scenario) {
  return `<img class="itempic" alt="" src="${assets}${escape(scenario.replay.items[i.key].icon)}">`;
}

export function casePicker(assets: string) {
  return `<div class="cases" role="group" aria-label="Courier scenarios">${cases
    .map(
      (c, i) =>
        `<button type="button" data-case="${i}" aria-pressed="${i === 0}">${hero(assets, c.icon, 32)}<span><b>${c.name}</b>${c.title}</span></button>`,
    )
    .join("")}</div><div class="case-status" role="status"></div>`;
}

const fmt = (x: number) => x.toLocaleString("en-US");
const difference = (f: Frame, metric: number) => f.dire[metric] - f.radiant[metric];

export function scores({ frame, metric }: View) {
  const gap = difference(frame, metric);
  const lead = gap === 0 ? "Even" : `${gap > 0 ? "Dire" : "Radiant"} +${fmt(Math.abs(gap))}`;
  return `<div class="split metrics"><div class="switch">${metrics
    .map((name, i) => `<button type="button" data-metric="${i}" aria-pressed="${metric === i}">${name}</button>`)
    .join("")}</div>
    <div class="lead">${lead}</div></div>
    <div class="split scores"><span>${metrics[metric]} · <b>${frame.time}</b></span>
    <span>Dire <b>${fmt(frame.dire[metric])}</b> <em>vs</em> Radiant <b>${fmt(frame.radiant[metric])}</b></span></div>`;
}

// Fix the scale across views so zooming changes only the time axis.
const windowOf = (detail: boolean) => (detail ? [300, 450] : [0, 600]);
function x(s: number, detail: boolean) {
  const [start, end] = windowOf(detail);
  return Math.min(100, Math.max(0, (100 * (s - start)) / (end - start)));
}
function y(value: number, { scenario, metric }: View) {
  const [max, min] = scenario.limits[metric];
  return (100 * (max - value)) / (max - min);
}

export function cursor(view: View) {
  const { frame, metric, detail } = view;
  const left = x(frame.s, detail);
  const top = y(difference(frame, metric), view);
  const offset = left < 6 ? 14 : left > 94 ? -14 : 0;
  const h = frame.states[view.owner];
  const dots = [h.hp / h.maxHp, h.mana / h.maxMana]
    .map(
      (fraction, i) =>
        `<i class="reading-dot ${i ? "mana" : "hp"}" style="left:${left}%;top:calc(var(--h) + 29px + var(--resource-height) * ${i + 1 - fraction})"></i>`,
    )
    .join("");
  return `<div class="point" style="left:${left}%;top:calc(var(--h) * ${top / 100})"></div>
    ${dots}<div class="cursor" style="left:${left}%"><strong style="left:${offset}px">${frame.time}</strong></div>`;
}

function plot(view: View) {
  const { metric, detail, scenario } = view;
  const [start, end] = windowOf(detail);
  const [max, min] = scenario.limits[metric];
  const baseline = y(0, view);
  const frames = scenario.replay.frames.filter((f) => f.s >= start && f.s <= end);
  const points = frames
    .map((f) => `${(10 * x(f.s, detail)).toFixed(2)},${y(difference(f, metric), view).toFixed(2)}`)
    .join(" ");
  const grid = Array.from({ length: 6 }, (_, i) => start + ((end - start) * i) / 5).map(
    (s) =>
      `<div class="lineat" style="left:${x(s, detail)}%"><span>${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}</span></div>`,
  );
  const labels = [max, 0, min];
  // Keep the zero line readable when one team led for almost the entire game.
  if (baseline < 17) labels.splice(0, 1);
  if (baseline > 83) labels.pop();
  const guides = labels.map(
    (v) =>
      `<div class="guide" style="top:${y(v, view)}%"><span>${v ? (v > 0 ? "+" : "") + fmt(v) : "Even"}</span></div>`,
  );
  // Only the single-item cases have a direct courier-to-hero delivery.
  const delivery = scenario.events.find((e) => e.tick > scenario.death && e.kind === "delivery");
  const waiting =
    scenario.shipment.length === 1 && delivery
      ? bar(scenario.opening.s, scenario.frameAt(delivery.tick).s, "waiting", detail)
      : "";
  return `<div class="axis">${waiting}${grid.join("")}</div><div class="graph">${guides.join("")}
    <svg viewBox="0 0 1000 100" preserveAspectRatio="none" aria-label="${metrics[metric]} difference, Dire minus Radiant" role="img">
    <defs><linearGradient id="couriers-fill" x1="0" x2="0" y1="0" y2="1">
    <stop stop-color="var(--accent)" stop-opacity=".34"/><stop offset="1" stop-color="var(--accent)" stop-opacity=".04"/></linearGradient></defs>
    <polygon points="0,${baseline} ${points} 1000,${baseline}" fill="url(#couriers-fill)"/>
    <polyline points="${points}" fill="none" stroke="var(--accent)" stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="round"/></svg></div>${resources(view, frames)}`;
}

export function vitals({ frame, owner }: View) {
  const h = frame.states[owner];
  return `<div class="hp">HP <b>${h.hp} / ${h.maxHp}</b></div><div class="mana">Mana <b>${h.mana} / ${h.maxMana}</b></div>`;
}

export function resources(view: View, frames: Frame[] = view.scenario.replay.frames) {
  const { owner, detail, scenario } = view;
  const lines = ["hp", "mana"].map((stat, i) => {
    const points = frames
      .map((f) => {
        const h = f.states[owner];
        const fraction = i ? h.mana / h.maxMana : h.hp / h.maxHp;
        return `${(10 * x(f.s, detail)).toFixed(2)},${(100 * (1 - fraction)).toFixed(2)}`;
      })
      .join(" ");
    return `<svg class="${stat}" viewBox="0 0 1000 100" preserveAspectRatio="none" aria-hidden="true"><polyline points="${points}" fill="none" stroke="currentColor" stroke-width="1.6" vector-effect="non-scaling-stroke" stroke-linejoin="round"/></svg>`;
  });
  return `<div class="resources" role="group" aria-label="${scenario.owners[owner]} sampled health and mana">
 <div data-vitals>${vitals(view)}</div>${lines.join("")}</div>`;
}

function moments({ scenario, detail }: View) {
  if (detail) return "";
  return `<div class="moments" role="group" aria-label="Key moments">${scenario.moments
    .map(
      ({ frame, label }) =>
        `<button type="button" data-moment="${frame.tick}"><time>${frame.time}</time>${label}</button>`,
    )
    .join("")}</div>`;
}

function bar(start: number, end: number, kind: string, detail: boolean) {
  const left = x(start, detail);
  const width = x(end, detail) - left;
  return width <= 0 ? "" : `<i class="bar ${escape(kind)}" style="left:${left}%;width:${width}%"></i>`;
}

function seconds({ replay, frameAt }: Scenario, tick: number) {
  return tick < replay.frames[0].tick ? 0 : frameAt(tick).s;
}

function courierRows(assets: string, scenario: Scenario) {
  const { replay, events, owners, frameAt } = scenario;
  return replay.couriers
    .map((c, i) => {
      const changes = Object.keys(c.inventories)
        .map(Number)
        .sort((a, b) => a - b);
      const bands = changes.map((t, j) =>
        reading(c.inventories, t).length
          ? bar(
              seconds(scenario, t),
              j + 1 < changes.length ? seconds(scenario, changes[j + 1]) : 600,
              "courier",
              false,
            )
          : "",
      );
      // Additional loads while already carrying items share the same bar.
      // The select includes every event, even on narrow screens.
      const marks = events
        .filter((e) => e.owner === i)
        .map((e) => {
          const j = changes.indexOf(e.tick);
          if (e.kind === "load" && j > 0 && reading(c.inventories, changes[j - 1]).length) return "";
          const frame = frameAt(e.tick);
          const label = `${frame.time} · ${owners[i]} · ${e.label}`;
          return `<button type="button" class="mark ${escape(e.kind)}" data-tick="${e.tick}" data-owner="${i}"
        style="left:${x(frame.s, false)}%" title="${label}" aria-label="${label}">${e.kind === "death" ? "×" : ""}</button>`;
        });
      return `<div class="track"><button type="button" class="trackname" data-owner="${i}" aria-label="Inspect ${owners[i]}'s courier">
      ${hero(assets, owners[i], 21)}${owners.length === 1 ? "Courier" : i ? "Wyvern" : "Razor"}</button>${bands.join("")}${marks.join("")}</div>`;
    })
    .join("");
}

function itemRows(assets: string, scenario: Scenario) {
  const { replay, shipment } = scenario;
  return shipment
    .map((i) => {
      const steps = reading(replay.couriers[1].traces, i.handle);
      const spans = steps.map((step, j) => {
        if (step.location === "unknown") return "";
        const next = steps[j + 1];
        return bar(
          seconds(scenario, step.tick),
          next ? seconds(scenario, next.tick) : 450,
          "at-" + step.location,
          true,
        );
      });
      return `<button type="button" class="track gantt" data-item="${i.handle}" aria-label="Trace ${escape(replay.items[i.key].name)}">
      <span class="trackname">${itemIcon(assets, i, scenario)}${["Smoke", "Stick", "Clarity", "Mango", "Wards"][i.slot]}</span>${spans.join("")}</button>`;
    })
    .join("");
}

function rows({ scenario, detail }: View, assets: string) {
  const { replay, frameAt } = scenario;
  if (!replay.visits.length) return courierRows(assets, scenario);
  const visits = replay.visits.map(([s, e]) => bar(s, e, detail ? "midzoom" : "visit", detail));
  const mid = `<div class="track"><span class="trackname">Wyvern mid</span>${visits.join("")}</div>`;
  if (detail) return mid + itemRows(assets, scenario);
  const kills = replay.kills.map(({ tick, victim }) => {
    const f = frameAt(tick);
    const label = `${f.time} · Razor killed ${escape(victim)}`;
    return `<button type="button" class="kill" style="left:${x(f.s, false)}%" data-tick="${tick}" data-owner="0"
      aria-label="${label}" title="${label}">⚔</button>`;
  });
  return (
    courierRows(assets, scenario) +
    mid +
    `<div class="track kills"><span class="trackname">Razor kills</span>${kills.join("")}</div>`
  );
}

function legend({ detail, scenario }: View) {
  const keys = detail
    ? [
        ["at-stash", "Stash"],
        ["at-courier", "Courier"],
        ["at-main", "Main"],
        ["at-backpack", "Backpack"],
      ]
    : [
        ["courier", "Carrying"],
        ["delivery", "Delivery"],
        ["death", "Death"],
        ...(scenario.replay.visits.length ? [["visit", "Mid visit"]] : [["waiting", "Until delivery"]]),
      ];
  return keys
    .map(([kind, label]) => `<span><i class="${kind}">${kind === "death" ? "×" : ""}</i>${label}</span>`)
    .join("");
}

export function chart(view: View, assets: string) {
  const [start, end] = windowOf(view.detail);
  const { scenario } = view;
  const lineup = [scenario.dire, scenario.radiant].map(
    (side, i) =>
      `<div class="side"><div class="avatars">${side.map((name) => hero(assets, name, 30)).join("")}</div><div><b>${i ? "Radiant" : "Dire"}</b><span>${side.join(" + ")}</span></div></div>`,
  );
  return `<div class="top"><div class="split"><small>${scenario.lane} lane · ${view.detail ? "05:00 – 07:30" : "00:00 – 10:00"}</small>
    <small>Match ${scenario.replay.match}</small></div><div class="vs">${lineup.join("<em>vs</em>")}</div>
    <div data-scores>${scores(view)}</div></div>
    <div class="board"><div class="canvas">${plot(view)}${rows(view, assets)}
    <div data-cursor>${cursor(view)}</div>
    <input type="range" class="drag" min="${start}" max="${end}" value="${Math.round(view.frame.s)}"
      aria-valuetext="${view.frame.time}" aria-label="Lane time"></div></div>
    <div class="key">${legend(view)}</div>${moments(view)}`;
}
