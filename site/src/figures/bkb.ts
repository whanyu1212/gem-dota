/** Small enough to ship all six readings in the article, including the disclosures. */
import data from "../data/bkb.json";
import { escapeHtml as esc } from "../markdown/preprocess";
import { seconds } from "../lib/readiness-data";

type Example = (typeof data.examples)[number];
type Death = Example["deaths"][number];
type Artwork = { name: string; icon: string };
type EventNote = [label: string, icon: Artwork, title: string, detail: string];

interface Story {
  tab: string;
  portrait: Artwork;
  title: string;
  lead: string;
  events: EventNote[];
  context: string[];
}

const heroes: Record<string, Artwork> = data.heroes;
const items: Record<string, Artwork> = data.items;
const bkb = items.black_king_bar;
const fmt = (n: number) => n.toLocaleString("en-US");

// The annotations are editorial. Match IDs keep them paired with the right replay.
const stories: Record<number, Story> = {
  8974053011: {
    tab: "Ember Spirit", portrait: heroes.ember_spirit, title: "One BKB, two deaths",
    lead: "In 34 seconds, Ember died, bought back for 1,183 gold, used BKB and died again.",
    events: [
      ["Death", heroes.huskar, "Huskar kills Ember", "Dark Willow’s fear overlapped the taunt from Life Break."],
      ["Buyback", heroes.ember_spirit, "Ember buys back", "He returned six seconds after his first death."],
      ["BKB used", bkb, "Ember activates BKB", "The cooldown on the same item jumped from 0 to 95 seconds. The effect lasted nine seconds."],
      ["Expired", bkb, "BKB expires", "Ember survived another 11.5 seconds after the effect ended."],
      ["Death", heroes.dark_willow, "Bramble Maze kills Ember", "Shallow Grave ended just four ticks before the fatal hit."],
    ],
    context: ["Huskar’s attack", "Dark Willow’s Bramble Maze"],
  },
  9101299342: {
    tab: "Double Black Hole", portrait: heroes.enigma, title: "Three BKBs in a team wipe",
    lead: "All five Radiant heroes died. Kunkka, Chaos Knight and Earthshaker spent 8,464 gold on buybacks.",
    events: [
      ["First cast", heroes.enigma, "Enigma casts Black Hole", "Chaos Knight had just activated BKB. Kunkka’s cooldown showed zero."],
      ["Refresh", items.refresher, "Enigma uses Refresher Orb", "The second Black Hole followed 22 ticks later."],
      ["Recast", heroes.enigma, "Enigma casts Black Hole again", "Kunkka died first among these three. Black Hole dealt him 1,089 pure damage in his last five seconds."],
      ["BKB used", bkb, "Earthshaker activates BKB", "He used it four ticks after casting Echo Slam."],
      ["Death", heroes.witch_doctor, "Maledict kills Earthshaker", "The log records the end of his BKB effect on the death tick, 1.33 seconds after activation."],
    ],
    context: ["Kez’s attack", "Witch Doctor’s Maledict", "Witch Doctor’s Maledict"],
  },
  9101190574: {
    tab: "Earth Spirit", portrait: heroes.earth_spirit, title: "Hex into Spear",
    lead: "Earth Spirit’s BKB showed zero throughout the final 4.6 seconds. Mars’s Hex and Spear overlapped.",
    events: [
      ["Zero", bkb, "Cooldown reaches zero", "Earth Spirit’s last recorded BKB activation was at 38:52."],
      ["Hex", heroes.mars, "Mars hexes Earth Spirit", "The Hex lasted 2.8 seconds."],
      ["Spear", heroes.mars, "Spear stuns Earth Spirit", "The stun began 20 ticks before Hex ended and lasted to the death tick."],
      ["Hex ends", heroes.mars, "Hex ends", "Spear’s stun was still present when Hex ended."],
      ["Death", heroes.ancient_apparition, "Ice Blast kills Earth Spirit", "Radiant’s Ancient fell at 41:36."],
    ],
    context: ["Ancient Apparition’s Ice Blast"],
  },
};

function image(base: string, art: Artwork, alt = "") {
  return `<img src="${base}${esc(art.icon)}" alt="${esc(alt)}">`;
}

function choice(name: string, index: number, selected: number, label: string, body: string) {
  const id = `${name}-${index}`;
  return `<input type="radio" id="${id}" name="${name}"${index === selected ? " checked" : ""} aria-controls="${id}-panel">
    <label for="${id}">${label}</label><div class="bkb-panel" id="${id}-panel">${body}</div>`;
}

function damage(row: Death, source: string, base: string) {
  const parts = Object.entries(row.damage).filter(([, n]) => n > 0);
  const total = parts.reduce((sum, [, n]) => sum + n, 0);
  const bar = parts.map(([type, n]) => `<i class="${type}" style="flex:${n}"></i>`).join("");
  const key = parts.map(([type, n]) =>
    `<span><i class="${type}"></i>${type}<b>${fmt(n)}</b></span>`).join("");
  return `<details class="bkb-damage">
    <summary aria-label="Damage to ${esc(heroes[row.hero].name)} at ${row.time}">Damage <b>${fmt(total)}</b></summary>
    <small>Final 5 seconds</small>
    <div class="bkb-bar" aria-hidden="true">${bar}</div>
    <div class="bkb-key">${key}</div>
    <div class="bkb-hit">${image(base, heroes[row.killer])}<span>${source} dealt the final <b>${row.finalHit}</b> damage.</span></div>
  </details>`;
}

function snapshot(row: Death, source: string, base: string) {
  const hero = heroes[row.hero];
  const age = row.query - row.observed;
  const slots = row.slots.map((key, i) => {
    const title = `Slot ${i} · ${key ? items[key].name : "Empty"}`;
    return `<span class="${i === row.slot ? "selected" : ""}" title="${esc(title)}">${key ? image(base, items[key], title) : ""}</span>`;
  }).join("");
  const cooldown = row.seconds === 0 ? "0.0s" : seconds(row.seconds);
  return `<div class="bkb-snapshot">
    <div class="bkb-hero">${image(base, hero)}<b>${esc(hero.name)}</b><span>${row.time}</span></div>
    <div class="bkb-timer"><small>BKB cooldown</small><strong class="${row.seconds ? "cooling" : "zero"}">${esc(cooldown.slice(0, -1))}<span>s</span></strong></div>
    <div class="bkb-slots">${slots}</div>
    <div class="bkb-stats">
      <span>Last use <b>${row.lastUse ?? "None logged"}</b></span>
      <span>Cooldown age <b>${fmt(age)} ${age === 1 ? "tick" : "ticks"}</b></span>
      <span>Killed by <b>${esc(heroes[row.killer].name)}</b></span>
    </div>
    ${damage(row, source, base)}
  </div>`;
}

function disables({ moments }: Example) {
  const [, hex, spear, end, death] = moments;
  const duration = death.seconds - hex.seconds;
  function lane(name: string, length: number) {
    return `<div><b>${name}</b><span><i style="width:${100 * length / duration}%">${Number(length.toFixed(2))} s</i></span></div>`;
  }
  return `<div class="bkb-overlap"><small>Final ${duration.toFixed(1)} seconds</small>
    ${lane("Hex", end.seconds - hex.seconds)}${lane("Spear", death.seconds - spear.seconds)}
    <span>The disables overlapped for <b>${(end.seconds - spear.seconds).toFixed(2)} s</b>.</span></div>`;
}

function timeline(example: Example, story: Story, base: string) {
  const steps = example.moments.map(({ tick, time }, i) => {
    const [tag, icon, title, text] = story.events[i];
    const death = example.deaths.some(row => row.death === tick);
    const mark = tag === "BKB used" ? image(base, bkb) : `<i class="${death ? "death" : ""}"></i>`;
    return choice(`bkb-event-${example.match}`, i, 2, `${mark}<b>${time}</b>${tag}`,
      `${image(base, icon)}<div><b>${time} &nbsp; ${title}</b><div>${text}</div></div>`);
  });
  const first = example.deaths[0];
  const handle = example.deaths.every(row => row.handle === first.handle) ? ` · Handle ${first.handle}` : " on all three heroes";
  return `<div class="bkb-meta"><small>Key events</small><small>Slot ${first.slot}${handle}</small></div>
    <div class="bkb-options bkb-events" role="group" aria-label="Key events">${steps.join("")}</div>`;
}

function observations(rows: Death[]) {
  return `<details class="bkb-observations"><summary>Replay ticks <span>Query · ${rows.map(r => r.query).join(" · ")}</span></summary>
    ${rows.map(r => `<div><b>${esc(heroes[r.hero].name)} · ${r.time}</b>
      <span>Handle ${r.handle}</span><span>Inventory ${r.inventory}</span><span>Cooldown ${r.observed}</span>
      <span>Last use ${r.lastUseTick ?? "—"}</span><span>Query ${r.query}</span><span>Death ${r.death}</span></div>`).join("")}
  </details>`;
}

export function bkbFigure(base: string) {
  const assets = esc(base.replace(/\/$/, "")) + "/figures/";
  const panels = data.examples.map((example, i) => {
    const story = stories[example.match];
    const rows = example.deaths.map((row, j) => snapshot(row, story.context[j], assets));
    return choice("bkb-case", i, 0, image(assets, story.portrait) + story.tab,
      `<div class="bkb-intro"><small>Match ${example.match}</small><div>${story.title}</div>${story.lead}</div>
      <div class="bkb-readings${rows.length === 3 ? " triple" : ""}">${rows.join("")}${rows.length === 1 ? disables(example) : ""}</div>
      ${timeline(example, story, assets)}${observations(example.deaths)}`);
  });
  const open = `<figure class="fig recipe-fig bkb" data-recipe-figure="bkb" data-pagefind-ignore>
    <div class="bkb-options bkb-cases" role="group" aria-label="Replay examples">${panels.join("")}</div><figcaption>`;
  return { open, close: "</figcaption></figure>" };
}
