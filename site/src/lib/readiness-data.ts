/** Opening observations are shared by the Markdown figure and the interactive viewer. */
interface Timer {
  seconds: number | null;
  tick: number | null;
}

interface Hero {
  name: string;
  icon: string;
  team: number;
  level: number;
  alive: boolean;
  respawn: Timer;
  hp: number;
  maxHp: number;
  mana: number;
  maxMana: number;
  sample: number;
  inventory: number | null;
  /** Main slots then backpack. null = empty, ? = unknown, absent inventory = no observation. */
  slots: (string | null)[] | null;
  bkb: Timer;
  blink: Timer;
  ultimate: Timer & { name: string | null };
  first: Timer & { name: string | null };
}

export interface Opening {
  match: number;
  number: number;
  time: string;
  tick: number;
  rows: { id: number; hero: Hero | null }[];
}

export interface ReadinessData {
  fights: Opening[];
  items: Record<string, string>;
}

const escape = (s: string) => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");
const fmt = (n: number) => n.toLocaleString("en-US");
const teams = [[2, "Radiant"], [3, "Dire"]] as const;

export function seconds(value: number | null): string {
  if (value === null) return "—";
  if (value === 0) return "0s";
  return value < 0.05 ? "<0.1s" : `${value.toFixed(1)}s`;
}

function timer({ seconds: value }: Timer): string {
  const style = value === null ? "missing" : value > 0 ? "cooling" : "";
  return `<b class="${style}">${escape(seconds(value))}</b>`;
}

function bar(value: number, max: number, kind: string): string {
  const percent = max > 0 ? Math.min(100, (value / max) * 100) : 0;
  return `<span class="rd-bar ${kind}" aria-hidden="true"><i style="width:${percent}%"></i></span>`;
}

function resources(h: Hero): string {
  return ([["HP", h.hp, h.maxHp], ["Mana", h.mana, h.maxMana]] as const).map(([kind, value, max]) =>
    `<span class="rd-resource"><span>${kind}</span>${fmt(value)}<span> / ${fmt(max)}</span>${bar(value, max, kind)}</span>`
  ).join("");
}

function portrait(h: Hero, assets: string): string {
  return `<img class="rd-portrait" src="${assets}heroes/${escape(h.icon)}.png" alt="" width="28" height="28">`;
}

function inventory(h: Hero, items: ReadinessData["items"], assets: string): string {
  if (!h.slots) return '<span class="missing">Inventory unavailable</span>';
  const group = (label: string, slots: (string | null)[]) => {
    const icons = slots.map((key, i) => {
      const title = key === null ? "Empty" : key === "?" ? "Unknown" : items[key] ?? key;
      const icon = key && key !== "?" ? `<img src="${assets}items/${escape(key)}.png" alt="">` : key ?? "";
      return `<button type="button" data-slot title="${escape(title)}" aria-label="${label} ${i + 1} · ${escape(title)}">${icon}</button>`;
    });
    return `<div><small>${label}</small><div class="rd-slots">${icons.join("")}</div></div>`;
  };
  const pack = h.slots.slice(6);
  const names = pack.flatMap(k => k ? [k === "?" ? "Unknown" : items[k] ?? k] : []);
  return `<div class="rd-inventory"><div>${group("Main inventory", h.slots.slice(0, 6))}${group("Backpack", pack)}</div>` +
    `<output>${names.length ? "Backpack · " + escape(names.join(", ")) : "Empty backpack"}</output></div>`;
}

function observed(fight: Opening, team: number) {
  return fight.rows.flatMap(({ id, hero }) => hero?.team === team ? [{ id, hero }] : []);
}

function teamHeading(fight: Opening, team: number, label: string): string {
  const heroes = observed(fight, team);
  const alive = heroes.filter(({ hero }) => hero.alive).length;
  return `<span class="rd-team"><strong>${label}</strong> ${alive} / ${heroes.length} alive</span>`;
}

function life(h: Hero): string {
  return h.alive ? "" : `<small class="rd-dead">${h.respawn.seconds === null ? "Dead · respawn —" : "Respawn " + escape(seconds(h.respawn.seconds))}</small>`;
}

function description(h: Hero): string {
  return escape([
    h.name, h.alive ? "Alive" : "Dead, respawn " + seconds(h.respawn.seconds),
    `HP ${h.hp} of ${h.maxHp}`, `Mana ${h.mana} of ${h.maxMana}`,
    `BKB ${seconds(h.bkb.seconds)}`, `Blink ${seconds(h.blink.seconds)}`,
    `${h.ultimate.name ?? "Ultimate"} ${seconds(h.ultimate.seconds)}`,
  ].join(", ").replaceAll("—", "unavailable"));
}

/** A native disclosure keeps the initial fight and its inventory usable without JavaScript. */
export function lineups(fight: Opening, items: ReadinessData["items"], assets: string, expanded?: number): string {
  const groups = teams.map(([team, label]) => {
    const rows = observed(fight, team).map(({ id, hero: h }) =>
      `<details name="readiness-hero" data-player="${id}"${id === expanded ? " open" : ""}>` +
      `<summary class="rd-row" aria-label="${description(h)}"><span class="rd-name">${portrait(h, assets)}<span>${escape(h.name)}${life(h)}</span></span>` +
      resources(h) + timer(h.bkb) + timer(h.blink) + timer(h.ultimate) + "</summary>" +
      `<div class="rd-expanded">${inventory(h, items, assets)}<div>` +
      `<span>${escape(h.ultimate.name ?? "Ultimate")} &nbsp;${timer(h.ultimate)}</span>` +
      `<span class="rd-age">HP &amp; mana · ${fmt(fight.tick - h.sample)} ticks old</span>` +
      `<button type="button" data-inspect="${id}" aria-haspopup="dialog">All readings ›</button></div></div></details>`
    );
    return `<div class="rd-side-${team}"><div class="rd-row rd-head">${teamHeading(fight, team, label)}` +
      `<span>HP</span><span>Mana</span><span>BKB</span><span>Blink</span><span>Ult.</span></div>${rows.join("")}</div>`;
  });
  const missing = fight.rows.filter(({ hero }) => !teams.some(([team]) => hero?.team === team));
  return groups.join("") + missing.map(({ id }) => `<div class="rd-missing">Player slot ${id} · No team sample</div>`).join("");
}

export function inspector(fight: Opening, items: ReadinessData["items"], assets: string, selected: number): string {
  const hero = fight.rows.find(row => row.id === selected)?.hero;
  if (!hero) return "";
  const picks = teams.map(([team, label]) => {
    const buttons = observed(fight, team).map(({ id, hero: h }) =>
      `<button type="button" data-pick="${id}" aria-pressed="${id === selected}" title="${escape(h.name)}" aria-label="${escape(h.name)}${h.alive ? "" : ", dead"}">` +
      portrait(h, assets) + bar(h.hp, h.maxHp, "HP") + bar(h.mana, h.maxMana, "Mana") + "</button>"
    );
    return `<div class="rd-side-${team}">${teamHeading(fight, team, label)}<div class="rd-picks">${buttons.join("")}</div></div>`;
  });
  const row = (name: string, tick: number | null, reading?: Timer) =>
    `<div><span>${escape(name)} ${reading ? timer(reading) : ""}</span><span>${tick ?? "—"}</span>` +
    `<span>${tick === null ? "—" : fmt(fight.tick - tick)}</span></div>`;
  return `<div class="rd-pair rd-roster">${picks.join("")}</div><div class="rd-pair"><div class="rd-bio">` +
    `<div class="rd-name">${portrait(hero, assets)}<span><small>Level ${hero.level} · ${hero.alive ? "Alive" : "Dead"}</small>${escape(hero.name)}</span></div>` +
    resources(hero) + inventory(hero, items, assets) + '</div><div class="rd-times">' +
    '<div><small>Observation</small><small>Tick</small><small>Age (ticks)</small></div>' +
    row("HP & mana", hero.sample) + row("Inventory", hero.inventory) +
    (hero.alive ? "" : row("Respawn", hero.respawn.tick, hero.respawn)) +
    row("BKB", hero.bkb.tick, hero.bkb) + row("Blink", hero.blink.tick, hero.blink) +
    row(hero.ultimate.name ?? "Ultimate", hero.ultimate.tick, hero.ultimate) +
    row(hero.first.name ?? "First spell", hero.first.tick, hero.first) + "</div></div>";
}
