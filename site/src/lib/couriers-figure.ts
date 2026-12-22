import { chart, cursor, resources, scores, vitals } from "./couriers-chart";
import { start, centaur, loadScenario, momentAt, options, seek, toggleDetail, type View } from "./couriers-data";
import { inspector } from "./couriers-inspector";

function highlight(root: HTMLElement, view: View) {
  for (const tab of root.querySelectorAll<HTMLElement>("[data-case]")) {
    tab.setAttribute("aria-pressed", String(Number(tab.dataset.case) === view.scenario.index));
  }
  for (const button of root.querySelectorAll<HTMLElement>("[data-moment]")) {
    button.setAttribute(
      "aria-current",
      String(Number(button.dataset.moment) === view.frame.tick && view.owner === view.scenario.owner),
    );
  }
  for (const row of root.querySelectorAll<HTMLElement>(".trackname[data-owner]")) {
    row.setAttribute("aria-pressed", String(Number(row.dataset.owner) === view.owner));
  }
  for (const mark of root.querySelectorAll<HTMLElement>(".canvas [data-tick]")) {
    const active = Number(mark.dataset.tick) === view.frame.tick && Number(mark.dataset.owner) === view.owner;
    mark.setAttribute("aria-current", String(active));
  }
  for (const row of root.querySelectorAll<HTMLElement>(".gantt")) {
    row.setAttribute("aria-pressed", String(Number(row.dataset.item) === view.handle));
  }
}

function render(root: HTMLElement, view: View, previous: View) {
  const assets = root.dataset.assets!;
  const find = (selector: string) => root.querySelector<HTMLElement>(selector)!;
  root.classList.toggle("detail", view.detail);
  if (view.scenario !== previous.scenario || view.metric !== previous.metric || view.detail !== previous.detail) {
    find("[data-chart]").innerHTML = chart(view, assets);
  } else {
    // Keep the native range mounted throughout a pointer drag or key repeat.
    find("[data-scores]").innerHTML = scores(view);
    if (view.owner !== previous.owner) find(".resources").outerHTML = resources(view);
    else find("[data-vitals]").innerHTML = vitals(view);
    find("[data-cursor]").innerHTML = cursor(view);
    const range = root.querySelector<HTMLInputElement>("input")!;
    range.value = String(Math.round(view.frame.s));
    range.setAttribute("aria-valuetext", view.frame.time);
  }
  find("[data-inspector]").innerHTML = inspector(view, assets);
  highlight(root, view);
}

export function mountCouriersFigure(root: HTMLElement) {
  let view = start(centaur);
  let request = 0;

  function update(next: View, focus?: string) {
    render(root, next, view);
    view = next;
    if (focus) {
      const control = root.querySelector<HTMLElement>(focus);
      (control && !control.matches(":disabled") ? control : root.querySelector("select")!).focus({
        preventScroll: true,
      });
    }
  }

  async function switchCase(index: number) {
    const token = ++request;
    const status = root.querySelector<HTMLElement>(".case-status")!;
    status.textContent = "Loading replay…";
    try {
      const scenario = await loadScenario(index);
      if (token !== request) return;
      status.textContent = "";
      update(start(scenario, view.metric));
    } catch {
      if (token === request) status.textContent = "Couldn’t load this replay. Select it again to retry.";
    }
  }

  function pick(index: number, focus: string) {
    const e = options(view)[index];
    if (e) update(seek(view, view.scenario.frameAt(e.tick), e.owner), focus);
  }

  root.addEventListener("input", (e) => {
    if (e.target instanceof HTMLInputElement) update(seek(view, view.scenario.nearest(e.target.valueAsNumber)));
  });
  root.addEventListener("change", (e) => {
    if (e.target instanceof HTMLSelectElement) pick(Number(e.target.value), "select");
  });
  root.addEventListener("click", (e) => {
    const button = e.target instanceof Element && e.target.closest("button");
    if (!button) return;
    if (button.dataset.case !== undefined) {
      void switchCase(Number(button.dataset.case));
      return;
    }
    handle(button);
  });

  function handle(button: HTMLButtonElement) {
    const { metric, item, jump, tick, owner, step, toggle, moment } = button.dataset;
    if (moment) {
      update(momentAt(view, Number(moment)));
      return;
    }
    if (toggle !== undefined) {
      update(toggleDetail(view), view.detail ? '[data-metric][aria-pressed="true"]' : ".back");
      root.scrollIntoView({ block: "start" });
    } else if (metric) {
      update({ ...view, metric: Number(metric) }, `[data-metric="${metric}"]`);
    } else if (item) {
      const source = button.matches(".gantt") ? ".gantt" : "[data-inspector] button";
      update({ ...view, handle: Number(item) }, `${source}[data-item="${item}"]`);
    } else if (jump) {
      update(seek(view, view.scenario.frameAt(Number(jump)), view.owner, true), `[data-jump="${jump}"]`);
    } else if (step) {
      const choices = options(view);
      const index =
        step === "1"
          ? choices.findIndex((o) => o.tick > view.frame.tick)
          : choices.filter((o) => o.tick < view.frame.tick).length - 1;
      pick(index, `[data-step="${step}"]`);
    } else if (owner) {
      const focus = button.matches(".none button") ? "select" : undefined;
      update(seek(view, tick ? view.scenario.frameAt(Number(tick)) : view.frame, Number(owner)), focus);
    }
  }
  highlight(root, view);
}
