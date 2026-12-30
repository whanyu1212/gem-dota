import data from "../data/unit-pushes.json";
import { escape as esc } from "../lib/couriers-chart";
import { advance, clockAt, playFrom } from "../lib/fight-playback";

type Clip = (typeof samples)[number]["clips"][number];
// Seconds into clip, damage, ceiling of distance (integer thresholds) or missing reason.
type Hit = [number, number, number | "dead" | "unknown"];
const samples = data.map((s) => ({ ...s, clips: s.clips.map((c) => ({ ...c, hits: c.hits as Hit[] })) }));
const lead = samples.findIndex((s) => s.hero === "Invoker");
const fmt = (value: number | null) => (value == null ? "—" : value.toLocaleString("en-US"));

export function damage(hits: Hit[], threshold: number) {
  const totals = { remote: 0, near: 0, unknown: 0, dead: 0, all: 0 };
  for (const [, amount, distance] of hits) {
    const key = typeof distance === "number" ? (distance > threshold ? "remote" : "near") : distance;
    totals[key] += amount;
    totals.all += amount;
  }
  return totals;
}

function summary(index: number, threshold: number) {
  const s = samples[index];
  const totals = damage(
    s.clips.flatMap((c) => c.hits),
    threshold,
  );
  const share = totals.all ? `${((100 * totals.remote) / totals.all).toFixed(1)}%` : "—";
  return `<div class="lab-summary"><span>${s.group} · Match ${s.match}</span><b>${fmt(totals.all)} building damage</b></div>
    <div class="lab-key"><strong>Remote ${fmt(totals.remote)} (${share})</strong><span>Near ${fmt(totals.near)}</span><span>Dead ${fmt(totals.dead)}</span><span>Unknown ${fmt(totals.unknown)}</span></div>`;
}

function opening(index: number) {
  const clips = samples[index].clips;
  const remote = clips.map((c) => damage(c.hits, 1600).remote);
  return remote.indexOf(Math.max(...remote));
}

function options(index: number) {
  const clips = samples[index].clips;
  const best = opening(index);
  return clips.map((c, i) => `<option ${i === best ? "selected" : ""}>${c.clock} · ${esc(c.target)}</option>`).join("");
}

function map(clip: Clip, at: number) {
  const frame = clip.frames[at];
  const trails: string[] = [];
  const dots = frame.points.map(([handle, life, x, y]) => {
    let path = `M${x} ${y}`;
    let last = [x, y];
    for (let i = at - 1; i >= 0 && frame.t - clip.frames[i].t <= 5; i--) {
      const point = clip.frames[i].points.find(([id, born]) => id === handle && born === life);
      if (!point || Math.hypot(point[2] - last[0], point[3] - last[1]) > 80) break;
      last = point.slice(2);
      path += ` L${last.join(" ")}`;
    }
    trails.push(`<path class="${handle ? "unit" : "owner"}" d="${path}"/>`);
    return handle
      ? `<circle class="unit" cx="${x}" cy="${y}" r="12"/>`
      : `<path class="owner" d="M${x} ${y - 23}l23 23 -23 23 -23 -23Z"/>`;
  });
  const b = clip.building;
  return `<g class="trails">${trails.join("")}</g><g class="dots">${dots.reverse().join("")}</g>
    ${b ? `<rect x="${b[0] - 22}" y="${b[1] - 22}" width="44" height="44"/>` : ""}`;
}

function readings(clip: Clip, at: number, threshold: number) {
  const f = clip.frames[at];
  const hits = clip.hits.filter(([t]) => t <= f.t);
  const tally = damage(hits, threshold);
  const distance = hits.at(-1)?.[2];
  const flag = (v: boolean | null) => (v == null ? "—" : v ? "on" : "off");
  return `<b>${clockAt(clip.start, f.t)} · ${fmt(f.hp)} HP</b><br>Glyph ${flag(f.glyph)} · Backdoor ${flag(f.backdoor)}<br>
    Unit damage ${fmt(tally.all)} · Remote ${fmt(tally.remote)}<br>
    Last hit distance: ${typeof distance === "number" ? fmt(distance) : (distance ?? "—")}`;
}

function panel(clip: Clip, threshold: number, base: string) {
  const max = Math.max(1, ...clip.frames.map((f) => f.hp ?? 0));
  const end = clip.frames.at(-1)!.t;
  const hp = clip.frames
    .map((f, i) => {
      if (f.hp === null) return "";
      const x = (600 * f.t) / end,
        y = 105 - (100 * f.hp) / max;
      return i && clip.frames[i - 1].hp !== null ? `H${x} V${y}` : `M${x} ${y}`;
    })
    .join(" ");
  const totals = damage(clip.hits, threshold);
  const owner = Object.entries(clip.owner)
    .map(([kind, value]) => `${esc(kind)} ${fmt(value)}`)
    .join(" · ");
  return `<div class="lab-stage"><svg class="lab-map" role="img" viewBox="0 0 1000 1000" aria-label="Owner, matching units and ${esc(clip.target)}">
    <image href="${esc(base)}" width="1000" height="1000"/><g data-markers>${map(clip, 0)}</g></svg>
    <div><div class="lab-key">◆ Hero · ● Units · □ Building</div>
      <div data-reading>${readings(clip, 0, threshold)}</div>
      <div class="lab-summary">${clip.building ? `HP ${fmt(clip.before)} → ${fmt(clip.after)}` : "Shared T4 · location unknown"}</div>
      <svg class="lab-chart" viewBox="0 0 600 120" role="img" aria-label="Observed building HP and unit hit times">
        <path class="lab-real" d="${hp}"/>${clip.hits.map(([t]) => `<path class="lab-extra" d="M${(600 * Number(t)) / end} 110v10"/>`).join("")}
        <path data-needle d="M0 0V120"/></svg>
      <div><b>This push:</b> ${fmt(totals.all)} unit damage · ${fmt(totals.remote)} remote</div>
      <div>Hero during push: ${owner || "no selected events"}</div></div></div>`;
}

export function pushesFigure(base: string) {
  const url = base.replace(/\/$/, "") + "/figures/map.webp";
  const open = `<figure class="fig recipe-fig hero-lab" data-recipe-figure="pushes" data-map="${esc(url)}" data-pagefind-ignore>
    <div class="lab-controls"><label>Hero<select>${samples.map((s, i) => `<option ${i === lead ? "selected" : ""}>${esc(s.hero)}</option>`).join("")}</select></label>
    <label>Remote beyond<select><option>1200</option><option selected>1600</option><option>2000</option></select></label></div>
    <div data-summary aria-live="polite">${summary(lead, 1600)}</div>
    <label>Push<select>${options(lead)}</select></label>
    <div data-panel>${panel(samples[lead].clips[opening(lead)], 1600, url)}</div>
    <div class="lab-controls"><button type="button">Play</button><input type="range" min="0" value="0" step="0.001" aria-label="Seconds into push"><label>Speed<select><option value="0.5">0.5×</option><option value="1" selected>1×</option><option value="2">2×</option></select></label></div><figcaption>`;
  return { open, close: "</figcaption></figure>" };
}

export function mountPushes(root: HTMLElement) {
  const [hero, threshold, push, speed] = root.querySelectorAll("select");
  const range = root.querySelector("input")!;
  const button = root.querySelector("button")!;
  const clip = () => samples[hero.selectedIndex].clips[push.selectedIndex];
  let request = 0,
    current = -1;
  function pause() {
    cancelAnimationFrame(request);
    request = 0;
    button.textContent = "Play";
  }
  function show(t: number) {
    const c = clip();
    range.valueAsNumber = t;
    const at = Math.max(
      0,
      c.frames.findLastIndex((f) => f.t <= t + 1e-6),
    );
    if (at !== current) {
      current = at;
      root.querySelector("[data-markers]")!.innerHTML = map(c, at);
      root.querySelector("[data-reading]")!.innerHTML = readings(c, at, Number(threshold.value));
    }
    root.querySelector("[data-needle]")!.setAttribute("transform", `translate(${(600 * t) / Number(range.max)} 0)`);
  }
  function reset(position = 0) {
    pause();
    root.querySelector("[data-summary]")!.innerHTML = summary(hero.selectedIndex, Number(threshold.value));
    root.querySelector("[data-panel]")!.innerHTML = panel(clip(), Number(threshold.value), root.dataset.map!);
    current = -1;
    range.max = String(clip().frames.at(-1)!.t);
    show(position);
  }
  hero.onchange = () => {
    push.innerHTML = options(hero.selectedIndex);
    reset();
  };
  push.onchange = () => reset();
  threshold.onchange = () => reset(range.valueAsNumber);
  range.oninput = () => {
    pause();
    show(range.valueAsNumber);
  };
  button.onclick = () => {
    if (request) return pause();
    button.textContent = "Pause";
    const duration = Number(range.max);
    let t = playFrom(range.valueAsNumber, null, duration);
    let last = performance.now();
    function frame(now: number) {
      const next = advance(t, ((now - last) * Number(speed.value)) / 1000, null, duration);
      last = now;
      t = next.t;
      show(t);
      if (next.atEnd) pause();
      else request = requestAnimationFrame(frame);
    }
    request = requestAnimationFrame(frame);
  };
  reset();
}
