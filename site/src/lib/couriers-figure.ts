import { chart, cursor, scores } from "./couriers-chart";
import { example, frameAt, nearest, options, seek, toggleDetail, type View } from "./couriers-data";
import { inspector } from "./couriers-inspector";

function highlight(root: HTMLElement, view: View) {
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

function render(root: HTMLElement, view: View, redraw: boolean) {
  const assets = root.dataset.assets!;
  const find = (selector: string) => root.querySelector<HTMLElement>(selector)!;
  root.classList.toggle("detail", view.detail);
  if (redraw) {
    find("[data-chart]").innerHTML = chart(view, assets);
  } else {
    // Keep the native range mounted throughout a pointer drag or key repeat.
    find("[data-scores]").innerHTML = scores(view);
    find("[data-cursor]").innerHTML = cursor(view);
    const range = root.querySelector<HTMLInputElement>("input")!;
    range.value = String(Math.round(view.frame.s));
    range.setAttribute("aria-valuetext", view.frame.time);
  }
  find("[data-inspector]").innerHTML = inspector(view, assets);
  highlight(root, view);
}

export function mountCouriersFigure(root: HTMLElement) {
  let view = example;

  function update(next: View, focus?: string) {
    render(root, next, next.metric !== view.metric || next.detail !== view.detail);
    view = next;
    if (focus) {
      const control = root.querySelector<HTMLElement>(focus);
      (control && !control.matches(":disabled") ? control : root.querySelector("select")!).focus({
        preventScroll: true,
      });
    }
  }

  function pick(index: number, focus: string) {
    const e = options(view)[index];
    if (e) update(seek(view, frameAt(e.tick), e.owner), focus);
  }

  root.addEventListener("input", (e) => {
    if (e.target instanceof HTMLInputElement) update(seek(view, nearest(e.target.valueAsNumber)));
  });
  root.addEventListener("change", (e) => {
    if (e.target instanceof HTMLSelectElement) pick(Number(e.target.value), "select");
  });
  root.addEventListener("click", (e) => {
    const button = e.target instanceof Element && e.target.closest("button");
    if (!button) return;
    const { metric, item, jump, tick, owner, step, toggle } = button.dataset;
    if (toggle !== undefined) {
      update(toggleDetail(view), view.detail ? '[data-metric][aria-pressed="true"]' : ".back");
      root.scrollIntoView({ block: "start" });
    } else if (metric) {
      update({ ...view, metric: Number(metric) }, `[data-metric="${metric}"]`);
    } else if (item) {
      const source = button.matches(".gantt") ? ".gantt" : "[data-inspector] button";
      update({ ...view, handle: Number(item) }, `${source}[data-item="${item}"]`);
    } else if (jump) {
      update(seek(view, frameAt(Number(jump)), view.owner, true), `[data-jump="${jump}"]`);
    } else if (step) {
      const choices = options(view);
      const index =
        step === "1"
          ? choices.findIndex((o) => o.tick > view.frame.tick)
          : choices.filter((o) => o.tick < view.frame.tick).length - 1;
      pick(index, `[data-step="${step}"]`);
    } else if (owner) {
      const focus = button.matches(".none button") ? "select" : undefined;
      update(seek(view, tick ? frameAt(Number(tick)) : view.frame, Number(owner)), focus);
    }
  });
  highlight(root, view);
}
