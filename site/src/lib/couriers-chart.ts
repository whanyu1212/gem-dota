import {
  events,
  frameAt,
  metrics,
  owners,
  reading,
  replay,
  shipment,
  type Frame,
  type Item,
  type View,
} from "./couriers-data";

export function escape(text: string): string {
  return text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");
}

export function hero(assets: string, key: string, size = 25) {
  return `<img width="${size}" height="${size}" alt="" src="${assets}readiness/heroes/${key}.png">`;
}

export function itemIcon(assets: string, i: Item) {
  return `<img class="itempic" alt="" src="${assets}${escape(replay.items[i.key].icon)}">`;
}

const sides = [
  ["Dire", "razor", "winter_wyvern", "Razor + Winter Wyvern"],
  ["Radiant", "abyssal_underlord", "bounty_hunter", "Underlord + Bounty Hunter"],
];
export const portraits = ["razor", "winter_wyvern"];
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
const limits = [
  [1600, -400],
  [1500, -300],
  [16, -4],
  [12, -2],
];
const windowOf = (detail: boolean) => (detail ? [300, 450] : [0, 600]);
function x(s: number, detail: boolean) {
  const [start, end] = windowOf(detail);
  return Math.min(100, Math.max(0, (100 * (s - start)) / (end - start)));
}
function y(value: number, metric: number) {
  const [max, min] = limits[metric];
  return (100 * (max - value)) / (max - min);
}

export function cursor(view: View) {
  const { frame, metric, detail } = view;
  const left = x(frame.s, detail);
  const top = y(difference(frame, metric), metric);
  const offset = left < 9 ? 17 : left > 91 ? -17 : 0;
  return `<div class="point" style="left:${left}%;top:calc(var(--h) * ${top / 100})"></div>
    <div class="cursor" style="left:${left}%"><strong style="left:${offset}px">${frame.time}</strong></div>`;
}

function plot({ metric, detail }: View) {
  const [start, end] = windowOf(detail);
  const [max] = limits[metric];
  const baseline = y(0, metric);
  const points = replay.frames
    .filter((f) => f.s >= start && f.s <= end)
    .map((f) => `${(10 * x(f.s, detail)).toFixed(2)},${y(difference(f, metric), metric).toFixed(2)}`)
    .join(" ");
  const grid = Array.from({ length: 6 }, (_, i) => start + ((end - start) * i) / 5).map(
    (s) =>
      `<div class="lineat" style="left:${x(s, detail)}%"><span>${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}</span></div>`,
  );
  const guides = [max, max / 2, 0].map(
    (v) => `<div class="guide" style="top:${y(v, metric)}%"><span>${v ? "+" + fmt(v) : "Even"}</span></div>`,
  );
  return `<div class="axis">${grid.join("")}</div><div class="graph">${guides.join("")}
    <svg viewBox="0 0 1000 100" preserveAspectRatio="none" aria-label="${metrics[metric]} difference, Dire minus Radiant" role="img">
    <defs><linearGradient id="couriers-fill" x1="0" x2="0" y1="0" y2="1">
    <stop stop-color="var(--accent)" stop-opacity=".34"/><stop offset="1" stop-color="var(--accent)" stop-opacity=".04"/></linearGradient></defs>
    <polygon points="0,${baseline} ${points} 1000,${baseline}" fill="url(#couriers-fill)"/>
    <polyline points="${points}" fill="none" stroke="var(--accent)" stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="round"/></svg></div>`;
}

function bar(start: number, end: number, kind: string, detail: boolean) {
  const left = x(start, detail);
  const width = x(end, detail) - left;
  return width <= 0 ? "" : `<i class="bar ${escape(kind)}" style="left:${left}%;width:${width}%"></i>`;
}

const seconds = (tick: number) => (tick < replay.frames[0].tick ? 0 : frameAt(tick).s);

function courierRows(assets: string) {
  return replay.couriers
    .map((c, i) => {
      const changes = Object.keys(c.inventories)
        .map(Number)
        .sort((a, b) => a - b);
      const bands = changes.map((t, j) =>
        reading(c.inventories, t).length
          ? bar(seconds(t), j + 1 < changes.length ? seconds(changes[j + 1]) : 600, "courier", false)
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
      ${hero(assets, portraits[i], 21)}${i ? "Wyvern" : "Razor"}</button>${bands.join("")}${marks.join("")}</div>`;
    })
    .join("");
}

function itemRows(assets: string) {
  return shipment
    .map((i) => {
      const steps = reading(replay.couriers[1].traces, i.handle);
      const spans = steps.map((step, j) => {
        if (step.location === "unknown") return "";
        const next = steps[j + 1];
        return bar(seconds(step.tick), next ? seconds(next.tick) : 450, "at-" + step.location, true);
      });
      return `<button type="button" class="track gantt" data-item="${i.handle}" aria-label="Trace ${escape(replay.items[i.key].name)}">
      <span class="trackname">${itemIcon(assets, i)}${["Smoke", "Stick", "Clarity", "Mango", "Wards"][i.slot]}</span>${spans.join("")}</button>`;
    })
    .join("");
}

function rows(detail: boolean, assets: string) {
  const visits = replay.visits.map(([s, e]) => bar(s, e, detail ? "midzoom" : "visit", detail));
  const mid = `<div class="track"><span class="trackname">Wyvern mid</span>${visits.join("")}</div>`;
  if (detail) return mid + itemRows(assets);
  const kills = replay.kills.map(({ tick, victim }) => {
    const f = frameAt(tick);
    const label = `${f.time} · Razor killed ${escape(victim)}`;
    return `<button type="button" class="kill" style="left:${x(f.s, false)}%" data-tick="${tick}" data-owner="0"
      aria-label="${label}" title="${label}">⚔</button>`;
  });
  return (
    courierRows(assets) +
    mid +
    `<div class="track kills"><span class="trackname">Razor kills</span>${kills.join("")}</div>`
  );
}

function legend(detail: boolean) {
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
        ["visit", "Mid visit"],
      ];
  return keys
    .map(([kind, label]) => `<span><i class="${kind}">${kind === "death" ? "×" : ""}</i>${label}</span>`)
    .join("");
}

export function chart(view: View, assets: string) {
  const [start, end] = windowOf(view.detail);
  const lineup = sides.map(
    ([team, a, b, names]) =>
      `<div class="side"><div class="avatars">${hero(assets, a, 30)}${hero(assets, b, 30)}</div><div><b>${team}</b><span>${names}</span></div></div>`,
  );
  return `<div class="top"><div class="split"><small>Top lane · ${view.detail ? "05:00 – 07:30" : "00:00 – 10:00"}</small>
    <small>Match ${replay.match}</small></div><div class="vs">${lineup.join("<em>vs</em>")}</div>
    <div data-scores>${scores(view)}</div></div>
    <div class="board"><div class="canvas">${plot(view)}${rows(view.detail, assets)}
    <div data-cursor>${cursor(view)}</div>
    <input type="range" class="drag" min="${start}" max="${end}" value="${Math.round(view.frame.s)}"
      aria-valuetext="${view.frame.time}" aria-label="Lane time"></div></div>
    <div class="key">${legend(view.detail)}</div>`;
}
