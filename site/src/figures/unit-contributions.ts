import data from "../data/unit-contributions.json";
import { escape as esc } from "../lib/couriers-chart";

// Minute bucket, metric, target, fight (0 outside), hero amount, unit amount.
type Row = [number, string, string, number, number, number];
const farm = ["Lane", "Other neutrals", "Ancients"];
const metrics = ["Last hits", ...farm, "Denies", "Hero damage", "Kills", "Towers", "Barracks"];
const phases = ["Whole match", "Before 10:00", "10:00 – 25:00", "From 25:00"];
const fmt = (n: number) => n.toLocaleString("en-US");

export function breakdown(index: number, metric: string, phase: number, byFight: boolean) {
  const rows = data[index].rows as Row[];
  const end = rows.at(-1)![0] + 1;
  const [start, stop] = [
    [rows[0][0], end],
    [rows[0][0], 10],
    [10, 25],
    [25, end],
  ][phase];
  const minutes = Array.from({ length: stop - start }, () => [0, 0]);
  const groups = new Map<string, number[]>();
  for (const [minute, kind, target, fight, hero, units] of rows) {
    if (minute < start || minute >= stop) continue;
    if (metric === "Last hits" ? !farm.includes(kind) : metric !== kind) continue;
    const label = byFight ? (fight ? `Fight ${fight}` : "Outside fights") : target;
    const pair = groups.get(label) ?? [0, 0];
    pair[0] += hero;
    pair[1] += units;
    groups.set(label, pair);
    minutes[minute - start][0] += hero;
    minutes[minute - start][1] += units;
  }
  let hero = 0,
    units = 0;
  const totals = [[0, 0], ...minutes.map(([h, u]) => [(hero += h), (units += u)])];
  const details = [...groups].sort(([, a], [, b]) => b[1] - a[1] || b[0] - a[0]);
  return { hero, units, totals, details, start, stop };
}

function chart(index: number, metric: string, phase: number, byFight: boolean) {
  const { hero, units, totals, details, start, stop } = breakdown(index, metric, phase, byFight);
  const sample = data[index];
  if (!hero && !units)
    return `<div class="lab-summary">Match ${sample.match} · No matching events in this interval.</div>`;
  const share = ((100 * units) / (hero + units)).toFixed(1);
  const line = (side: number) =>
    totals
      .map(
        (pair, i) =>
          `${i ? "L" : "M"}${(600 * i) / (stop - start)} ${142 - (136 * pair[side]) / Math.max(hero, units)}`,
      )
      .join(" ");
  return `<div class="lab-summary"><span>Match ${sample.match}</span><b>${sample.group} · ${share}% of ${fmt(hero + units)}</b></div>
    <div class="lab-key"><strong>━ ${sample.hero} ${fmt(hero)}</strong><b>┄ ${sample.group} ${fmt(units)}</b></div>
    <svg class="lab-chart" viewBox="0 0 600 148" role="img" aria-label="Cumulative ${esc(metric)} by minute: ${sample.hero} ${hero}, ${sample.group} ${units}">
      <path class="lab-real" d="${line(0)}"/><path class="lab-extra" stroke-dasharray="7 4" d="${line(1)}"/></svg>
    <div class="lab-key"><span>${start < 0 ? "Pre-game" : `${start}:00`}</span><span>Running totals · minutes</span><span>${stop}:00</span></div>
    <div class="lab-scroll" role="region" aria-label="Contribution breakdown" tabindex="0"><table><thead><tr><th scope="col">${byFight ? "Fight" : "Target"}</th><th scope="col">Hero</th><th scope="col">${sample.group}</th></tr></thead>
    <tbody>${details.map(([label, [h, u]]) => `<tr><th scope="row">${esc(label)}</th><td>${fmt(h)}</td><td>${fmt(u)}</td></tr>`).join("")}</tbody></table></div>`;
}

export function contributionsFigure() {
  const select = (label: string, values: string[]) =>
    `<label>${label}<select>${values.map((v) => `<option>${esc(v)}</option>`).join("")}</select></label>`;
  const open = `<figure class="fig recipe-fig hero-lab" data-recipe-figure="contributions" data-pagefind-ignore>
    <div class="lab-controls">${select(
      "Hero",
      data.map((s) => s.hero),
    )}${select("Metric", metrics)}${select("Phase", phases)}${select("Group by", ["Target", "Fight"])}</div>
    <div data-results aria-live="polite">${chart(0, metrics[0], 0, false)}</div><figcaption>`;
  return { open, close: "</figcaption></figure>" };
}

export function mountContributions(root: HTMLElement) {
  const [hero, metric, phase, group] = root.querySelectorAll("select");
  root.addEventListener("change", () => {
    root.querySelector("[data-results]")!.innerHTML = chart(
      hero.selectedIndex,
      metric.value,
      phase.selectedIndex,
      group.selectedIndex === 1,
    );
  });
}
