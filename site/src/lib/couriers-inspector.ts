import { hero, itemIcon } from "./couriers-chart";
import { escape } from "./escape";
import {
  cargo,
  belongs,
  journey,
  locationLabel,
  observedAt,
  options,
  type Scenario,
  type Item,
  type View,
} from "./couriers-data";

function eventPicker(view: View, choices: ReturnType<typeof options>) {
  const { frame, owner, scenario } = view;
  const event = choices.find((e) => e.tick === frame.tick && e.owner === owner);
  const { frameAt, owners, replay } = scenario;
  const kill = owner === 0 && replay.kills.find((k) => k.tick === frame.tick);
  const moment = scenario.moments.find((m) => m.tick === frame.tick && owner === scenario.owner);
  const title = kill ? `Razor killed ${escape(kill.victim)}` : (event?.label ?? moment?.label ?? "Courier snapshot");
  const list = choices.map((e, i) => {
    const time = frameAt(e.tick).time;
    return `<option value="${i}" ${e === event ? "selected" : ""}>${time} · ${owners[e.owner]} · ${e.label}</option>`;
  });
  return `    <div class="controls">
    <button type="button" class="step" data-step="-1" aria-label="Previous event" ${frame.tick <= choices[0].tick ? "disabled" : ""}>‹</button>
    <label class="picker"><b>${frame.time}</b> ${title} ⌄<select aria-label="Choose a courier event">
    <option value="" disabled ${event ? "" : "selected"}>Choose an event</option>${list.join("")}</select></label>
    <button type="button" class="step" data-step="1" aria-label="Next event" ${frame.tick >= choices[choices.length - 1].tick ? "disabled" : ""}>›</button>
    </div>`;
}

function eventPanel(view: View, assets: string) {
  const { frame, owner, scenario } = view;
  const state = frame.states[owner];
  const choices = options(view);
  const event = choices.find((e) => e.tick === frame.tick && e.owner === owner);
  const killer = event?.killer;
  const status = state.alive ? "Alive" : event?.kind === "death" ? "Dying" : "Not alive";
  return `<div class="reading">${eventPicker(view, choices)}<span class="tick">Tick ${frame.tick} · Courier ${status.toLowerCase()}</span>
    <div class="identity"><em>Owner</em>${hero(assets, scenario.owners[owner])}<b>${scenario.owners[owner]}</b>
    <span>${state.location ? "in " + escape(state.location) : "Lane unknown"}</span>${killer ? `<em>Killed by</em>${scenario.dire.concat(scenario.radiant).includes(killer) ? hero(assets, killer) : ""}<b>${escape(killer)}</b>` : ""}</div></div>`;
}

const charges = (value: number | null) => value ?? "—";
const nameOf = (scenario: Scenario, item: Item) => escape(scenario.replay.items[item.key].name);

function cargoTable(scenario: Scenario, items: Item[], selected: Item, label: string, assets: string) {
  const rows = items.map(
    (i) => `<button type="button" class="slotrow" data-item="${i.handle}" aria-pressed="${selected === i}">
    <span>${i.slot}</span><span>${itemIcon(assets, i, scenario)}${nameOf(scenario, i)}</span><span>${charges(i.charges)}</span><span>${charges(i.secondary)}</span></button>`,
  );
  return `<div class="cargo"><div class="split"><b class="heading">${label}</b><small>${items.length} loaded</small></div>
    <div class="slotrow colhead"><span>Slot</span><span>Item</span><span>Primary</span><span>Secondary</span></div>
    ${rows.join("")}</div>`;
}

function rack(scenario: Scenario, item: Item, assets: string) {
  const slots = scenario.shipment.map(
    (i) => `<button type="button" data-item="${i.handle}" aria-pressed="${i === item}"
    title="${nameOf(scenario, i)}" aria-label="Slot ${i.slot} · ${nameOf(scenario, i)}"><span>${i.slot}</span>${itemIcon(assets, i, scenario)}
    <b>${["Smoke", "Stick", "Clarity", "Mango", "Wards"][i.slot]}</b></button>`,
  );
  return `<div class="rack"><div class="split"><b class="heading">Cargo at 05:44</b>
    <span>${charges(item.charges)} primary · ${charges(item.secondary)} secondary</span>
    </div><div class="slots">${slots.join("")}</div></div>`;
}

function milestones(view: View, item: Item, assets: string) {
  const active = observedAt(view, item);
  const steps = journey(view, item);
  const selected = steps.find((s) => s.tick === view.frame.tick) ?? active;
  const jumps = steps.map((s) => {
    const disabled = s.tick < view.scenario.replay.frames[0].tick;
    return `<button type="button" class="jump at-${escape(s.location)}" data-jump="${s.tick}" aria-current="${s === selected}" ${disabled ? "disabled" : ""}>
      <time>${s.time}</time><i></i><span>${locationLabel(s)}</span></button>`;
  });
  const now = view.detail
    ? `<div class="now"><small>At ${view.frame.time}</small><b>${locationLabel(active)}</b></div>`
    : "";
  return `<div class="journey"><div class="focus">${itemIcon(assets, item, view.scenario)}
    <div><small>Item journey · ${item.handle}</small><b class="heading">${nameOf(view.scenario, item)}</b></div>${now}</div>
    <div class="jumps">${jumps.join("")}</div></div>`;
}

function content(view: View, assets: string) {
  const { scenario } = view;
  const { items, selected, label } = cargo(view);
  if (!selected) {
    return `<div class="none"><b>Empty at ${view.frame.time}</b> All 25 slots were observed empty.
      <button type="button" data-tick="${scenario.death}" data-owner="${scenario.owner}">Go to the loaded death →</button></div>`;
  }
  const path = milestones(view, selected, assets);
  if (view.detail) return path + rack(scenario, selected, assets);
  const more =
    scenario.index === 2 && belongs(scenario, selected.handle)
      ? '<button type="button" class="zoomlink" data-toggle>See all five item journeys at 05:44 →</button>'
      : "";
  return `<div class="inspect">${cargoTable(scenario, items, selected, label, assets)}${path}</div>${more}`;
}

export function inspector(view: View, assets: string) {
  const { frame, owner, scenario } = view;
  const state = frame.states[owner];
  const courier = scenario.replay.couriers[owner];
  return (
    eventPanel(view, assets) +
    content(view, assets) +
    `<div class="takeaway">${scenario.takeaway}</div>` +
    `<div class="stats">
    <span>Courier <b>${courier.handle}</b> · slot ${courier.owner}</span>
    <span>Position ${state.sample} · ${frame.tick - state.sample} ticks old</span>
    <span>Inventory ${state.inventory} · ${frame.tick - state.inventory} ticks old</span></div>`
  );
}
