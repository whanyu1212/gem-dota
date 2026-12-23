import {
  bands,
  clock,
  initialTick,
  lead,
  match,
  percent,
  reading,
  scenario,
  score,
  windows,
  type Lane,
  type Scenario,
  type WindowData,
} from "../lib/cooldowns-data";
import { playButton } from "../lib/fight-markup";
import { escapeHtml as esc } from "../markdown/preprocess";

function timeline(fight: WindowData, lane: Lane, index: number, tick: number, assets: string) {
  const bars = bands(lane, fight.end)
    .map((b) => `<i class="${b.zero ? "zero" : "cool"}" style="flex:${b.length}"></i>`)
    .join("");
  const death = fight.deaths[0].tick;
  const casts = lane.casts
    .map((at) => {
      const side = at < death ? "before" : "after";
      return `<span class="cast ${side}" style="left:${percent(fight, at)}"><span>${clock(fight, at)}</span></span>`;
    })
    .join("");
  const value = reading(lane, tick);
  const label = lane.casts.map((at) => clock(fight, at)).join(", ") || "none";
  return `<button type="button" class="lane" data-lane="${index}" aria-pressed="false">
    <span class="hero"><img src="${assets}${esc(lane.icon)}.png" alt="" width="31" height="31">
      <span><b>${esc(lane.spell)}</b><small>${esc(lane.hero)}</small></span></span>
    <span class="opening"><span class="visually-hidden">At open </span>${esc(reading(lane, fight.start))}</span>
    <span class="visually-hidden">Casts in window ${label}</span>
    <span class="track" aria-hidden="true"><span class="run">${bars}</span><i class="fall"></i>${casts}<i class="needle"></i></span>
    <span class="now"><span class="visually-hidden">At playhead </span><span data-value class="${value === "0.0s" ? "zero" : ""}">${esc(value)}</span></span>
  </button>`;
}

function panel({ fight, jumps, eventAt }: Scenario, assets: string, selected: boolean) {
  const tick = selected ? initialTick : fight.start;
  const time = clock(fight, tick);
  const event = eventAt(tick);
  const death = fight.deaths[0].tick;
  const titles: Record<number, string> = {
    20: "Four timers running, two spells cast",
    26: "Three zero timers, three casts",
    30: "Four timers running, one cast",
  };
  const buttons = jumps.map(
    ({ tick: at, label }) =>
      `<button type="button" data-jump="${at}" aria-pressed="${tick === at}"><span>${clock(fight, at)}</span>${esc(label)}</button>`,
  );
  return `<div data-window="${fight.number}" ${selected ? "" : "hidden"} style="--death:${percent(fight, death)};--playhead:${percent(fight, tick)}">
    <div class="intro">
      <div class="meta"><span>Dire · Match ${match}</span><b>Kills · ${score(fight)}</b></div>
      <div class="headline">${titles[fight.number]}</div>
      <div class="key"><span><i class="cool"></i>Cooldown</span><span><i class="zero"></i>Zero</span>
        <span><i class="diamond"></i>Cast</span><span><i class="fall"></i>First death</span><span><i class="needle"></i>Playhead</span></div>
    </div>
    <div class="lane axis"><span>Spell</span><span>At open</span>
      <span class="ticks">${clock(fight, fight.start)}<span>${clock(fight, death)}</span>${clock(fight, fight.end)}</span>
      <span data-clock>${time}</span></div>
    ${fight.lanes.map((lane, i) => timeline(fight, lane, i, tick, assets)).join("")}
    <div class="playback">${playButton()}<span data-clock>${time}</span>
      <input type="range" aria-label="Fight clock" min="${fight.start}" max="${fight.end}" value="${tick}" aria-valuetext="${time}">
      <span class="end">${clock(fight, fight.end)}</span>
      <select aria-label="Replay speed">${[0.5, 1, 2, 4]
        .map((speed) => `<option value="${speed}"${speed === 2 ? " selected" : ""}>${speed}×</option>`)
        .join("")}</select>
    </div>
    <div class="jumps" role="group" aria-label="Jump to event">${buttons.join("")}</div>
    <div class="foot" aria-live="polite" aria-atomic="true">
      <div class="facts"><b>${esc(event.label)}</b><span>${time}</span></div>
      <div class="detail">${esc(event.detail)}</div>
    </div>
  </div>`;
}

export function cooldownsFigure(base: string) {
  const assets = esc(base.replace(/\/$/, "") + "/figures/readiness/heroes/");
  const tabs = windows.map(
    (f) =>
      `<button type="button" data-fight="${f.number}" aria-pressed="${f === lead.fight}">Fight ${f.number}<span>${clock(f, f.start)}</span></button>`,
  );
  const open = `<figure class="fig recipe-fig cooldowns" data-recipe-figure="cooldowns" data-pagefind-ignore>
    <div class="cases" role="group" aria-label="Fight window">${tabs.join("")}</div>
    ${windows.map((f) => panel(scenario(f), assets, f === lead.fight)).join("")}
    <figcaption>`;
  return { open, close: "</figcaption></figure>" };
}
