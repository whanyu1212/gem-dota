import {
  clock,
  initialTick,
  inspection,
  percent,
  reading,
  scenario,
  ticksPerSecond,
  windows,
  type Scenario,
} from "./cooldowns-data";
import { advance, playFrom } from "./fight-playback";

function playback(panel: HTMLElement, fight: Scenario["fight"], show: (tick: number) => void) {
  const range = panel.querySelector("input")!;
  const play = panel.querySelector<HTMLButtonElement>("[data-play]")!;
  const speed = panel.querySelector<HTMLSelectElement>("select")!;
  let request = 0;

  function pause() {
    cancelAnimationFrame(request);
    request = 0;
    panel.classList.remove("is-playing");
    play.setAttribute("aria-label", "Play the fight");
  }

  function start(tick: number) {
    const duration = fight.end - fight.start;
    let position = playFrom(tick - fight.start, null, duration);
    let last = performance.now();
    tick = fight.start + position;
    show(tick);
    function frame(now: number) {
      const step = (Math.max(0, now - last) * ticksPerSecond * Number(speed.value)) / 1000;
      last = now;
      const next = advance(position, step, null, duration);
      position = next.t;
      const at = fight.start + Math.floor(position);
      if (at !== tick) {
        tick = at;
        show(at);
      }
      if (next.atEnd) pause();
      else request = requestAnimationFrame(frame);
    }
    request = requestAnimationFrame(frame);
    panel.classList.add("is-playing");
    play.setAttribute("aria-label", "Pause the fight");
  }

  play.addEventListener("click", () => (request ? pause() : start(range.valueAsNumber)));
  return pause;
}

function connect(panel: HTMLElement, { fight, jumps, eventAt }: Scenario) {
  const get = <T extends HTMLElement = HTMLElement>(selector: string) => panel.querySelector<T>(selector)!;
  const range = get<HTMLInputElement>("input");
  const clocks = panel.querySelectorAll("[data-clock]");
  const buttons = panel.querySelectorAll("[data-jump]");
  const rows = Array.from(panel.querySelectorAll<HTMLButtonElement>("[data-lane]"), (button, i) => {
    const lane = fight.lanes[i];
    return {
      button,
      lane,
      value: button.querySelector<HTMLElement>("[data-value]")!,
      hero: button.querySelector("small")!,
      death: fight.deaths.find((d) => d.hero === lane.hero),
    };
  });
  let tick = range.valueAsNumber;
  let selected: number | null = null;
  let lastEvent: number | undefined;

  function describe(label: string, context: string, detail: string) {
    get(".facts b").textContent = label;
    get(".facts span").textContent = context;
    get(".detail").textContent = detail;
  }

  function showEvent() {
    const event = eventAt(tick);
    if (event.tick === lastEvent) return;
    lastEvent = event.tick;
    buttons.forEach((button, i) => button.setAttribute("aria-pressed", String(jumps[i] === event)));
    describe(event.label, clock(fight, event.tick), event.detail);
  }

  function show(at: number) {
    if (selected !== null) {
      rows[selected].button.setAttribute("aria-pressed", "false");
      selected = null;
    }
    tick = at;
    const time = clock(fight, tick);
    panel.style.setProperty("--playhead", percent(fight, tick));
    range.valueAsNumber = tick;
    range.setAttribute("aria-valuetext", time);
    clocks.forEach((el) => {
      if (el.textContent !== time) el.textContent = time;
    });
    for (const { value, lane, hero, death } of rows) {
      const seconds = reading(lane, tick);
      if (seconds !== value.textContent) {
        value.textContent = seconds;
        value.classList.toggle("zero", seconds === "0.0s");
      }
      if (!death) continue;
      const died = death.tick <= tick;
      if (hero.classList.contains("died") !== died) {
        hero.classList.toggle("died", died);
        hero.textContent = died ? `Died at ${clock(fight, death.tick)}` : lane.hero;
      }
    }
    showEvent();
  }

  const pause = playback(panel, fight, show);

  function seek(at: number) {
    pause();
    show(at);
  }

  range.addEventListener("input", () => seek(range.valueAsNumber));
  buttons.forEach((button, i) => button.addEventListener("click", () => seek(jumps[i].tick)));
  rows.forEach(({ button }, i) =>
    button.addEventListener("click", () => {
      pause();
      if (selected === i) return show(tick);
      selected = i;
      lastEvent = undefined;
      rows.forEach((row, j) => row.button.setAttribute("aria-pressed", String(i === j)));
      buttons.forEach((b) => b.setAttribute("aria-pressed", "false"));
      const { label, context, detail } = inspection(fight, rows[i].lane);
      describe(label, context, detail);
    }),
  );
  return { panel, pause, seek };
}

export function mountCooldownsFigure(root: HTMLElement) {
  const tabs = root.querySelectorAll<HTMLButtonElement>("[data-fight]");
  const players = windows.map((f) =>
    connect(root.querySelector<HTMLElement>(`[data-window="${f.number}"]`)!, scenario(f)),
  );
  let active = players[0];
  active.seek(initialTick);
  tabs.forEach((tab, i) =>
    tab.addEventListener("click", () => {
      active.pause();
      active.panel.hidden = true;
      active = players[i];
      active.panel.hidden = false;
      active.seek(windows[i].start);
      tabs.forEach((button, j) => button.setAttribute("aria-pressed", String(i === j)));
    }),
  );
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) active.pause();
  });
  root.classList.add("interactive");
}
