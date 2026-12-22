import data from "../data/readiness/index.json";
import { fightPanel } from "./fight-markup";
import type { FightData } from "./fight-playback";
import type { createPlayer, View } from "./fight-player";
import { inspector, lineups, type Opening } from "./readiness-data";

interface Playback extends Pick<Opening, "match" | "number" | "tick"> {
  box: View["box"];
  data: FightData;
}

const files = import.meta.glob<Playback>("../data/readiness/[0-9]*.json", { import: "default" });

export function mountReadinessFigure(root: HTMLElement): void {
  const $ = <T extends HTMLElement = HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
  const assets = root.dataset.assets!;
  const select = $<HTMLSelectElement>("select");
  const table = $("[data-lineups]");
  const dialog = $<HTMLDialogElement>("dialog");
  const content = $("[data-content]");
  const { fights, items } = data;
  let fight: Opening = fights.find(f => f.number === 25)!;
  let player: ReturnType<typeof createPlayer> | undefined;

  const marks = fights.map(f => {
    const label = `Fight ${f.number} · ${f.time}`;
    select.add(new Option(label, String(f.number)));
    const mark = document.createElement("button");
    mark.type = "button";
    mark.title = label;
    mark.setAttribute("aria-label", label);
    mark.tabIndex = -1; // The select offers the same choices on the keyboard.
    mark.addEventListener("click", () => pick(f));
    $(".rd-strip").append(mark);
    return mark;
  });

  function pick(next: Opening) {
    const expanded = table.querySelector<HTMLDetailsElement>("details[open]")?.dataset.player;
    fight = next;
    const index = fights.findIndex(f => f.number === fight.number);
    select.selectedIndex = index;
    $("[data-number]").textContent = `Fight ${fight.number}`;
    $("[data-clock-start]").textContent = fight.time;
    $("[data-tick]").textContent = `Opening tick ${fight.tick}`;
    $<HTMLButtonElement>('[data-step="-1"]').disabled = index === 0;
    $<HTMLButtonElement>('[data-step="1"]').disabled = index === fights.length - 1;
    marks.forEach((mark, i) => {
      mark.classList.toggle("rd-past", i < index);
      mark.setAttribute("aria-current", String(i === index));
    });
    table.innerHTML = lineups(fight, items, assets, Number(expanded));
  }

  select.addEventListener("change", () => pick(fights[select.selectedIndex]));
  for (const button of root.querySelectorAll<HTMLButtonElement>("[data-step]")) {
    button.addEventListener("click", () => pick(fights[select.selectedIndex + Number(button.dataset.step)]));
  }

  function show(title: string) {
    $("#rd-title").textContent = `${title} · Fight ${fight.number} · ${fight.time} · Tick ${fight.tick}`;
    dialog.showModal();
    dialog.scrollTop = 0;
  }

  $("[data-close]").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    player?.destroy();
    player = undefined;
    content.replaceChildren();
  });

  async function watch(opening: Opening) {
    const panel = document.createElement("div");
    panel.className = "fights-fig";
    panel.textContent = "Loading playback…";
    content.replaceChildren(panel);
    show(String(opening.match));
    try {
      const [clip, { createPlayer }] = await Promise.all([
        files[`../data/readiness/${opening.number}.json`](),
        import("./fight-player"),
      ]);
      if (!panel.isConnected || !dialog.open) return;
      if (clip.match !== opening.match || clip.number !== opening.number || clip.tick !== opening.tick) {
        throw new Error("Playback does not match the opening");
      }
      const heroes = Object.fromEntries(clip.data.heroes.map(h => [h.icon, `${assets}heroes/${h.icon}.png`]));
      const icons = Object.fromEntries(Object.keys(items).map(k => [k, `${assets}items/${k}.png`]));
      const view = { box: clip.box, px: clip.box[2] / 480, icons: { heroes, items: icons } };
      panel.innerHTML = fightPanel(clip.box, view.px, clip.data.start, { url: `${assets}../map.webp`, cropped: false });
      player = createPlayer(panel, view, clip.data);
      player.setVisible(true);
    } catch (error) {
      panel.textContent = "Playback unavailable for this fight. Close and try again.";
      console.error("Could not open fight playback", error);
    }
  }

  $("[data-watch]").addEventListener("click", () => void watch(fight));

  function describeSlot(event: Event) {
    const slot = event.target instanceof Element && event.target.closest<HTMLButtonElement>("[data-slot]");
    if (slot) slot.closest(".rd-inventory")!.querySelector("output")!.value = slot.getAttribute("aria-label")!;
  }
  for (const event of ["focusin", "pointerover", "click"]) root.addEventListener(event, describeSlot);
  root.addEventListener("click", event => {
    const button = event.target instanceof Element && event.target.closest("button");
    if (!button) return;
    const { inspect, pick } = button.dataset;
    if (inspect === undefined && pick === undefined) return;
    const id = Number(inspect ?? pick);
    content.innerHTML = inspector(fight, items, assets, id);
    if (inspect !== undefined) show("All readings");
    else $(`[data-pick="${id}"]`).focus({ preventScroll: true });
  });

  pick(fight);
  root.classList.add("rd-live");
}
