import { chart } from "../lib/couriers-chart";
import { example } from "../lib/couriers-data";
import { inspector } from "../lib/couriers-inspector";

/** Render the recipe's death, inventory and Magic Stick journey without JavaScript. */
export function couriersFigure(base: string) {
  const assets = `${base.replace(/\/$/, "")}/figures/`;
  const open = `<figure class="fig recipe-fig couriers" data-recipe-figure="couriers" data-assets="${assets}" data-pagefind-ignore>
    <button type="button" class="zoomlink back" data-toggle>← Back to the ten-minute overview</button>
    <div data-chart>${chart(example, assets)}</div>
    <div data-inspector>${inspector(example, assets)}</div>
    <details><summary>How to read the timeline</summary>
    <p>The chart subtracts Radiant’s total from Dire’s for the four heroes assigned to top.
    It includes their play elsewhere. Each tick uses the latest player samples available,
    which can differ from the lanes recipe’s whole-minute readings.</p>
    <p>Blue bars show occupied cargo. Green dots mark transfers to a hero’s inventory or backpack.
    Open circles mark other cargo changes. Crossed swords mark Razor’s kills on top.
    The mid row shows Winter Wyvern’s visits of at least 20 seconds.</p>
    <p>The item view follows the handles aboard at 05:44. A blank stretch means the handle
    hasn’t been observed. Following a journey keeps the original cargo visible.
    The observation ages below it follow the selected tick.</p></details>
    <figcaption>`;
  return { open, close: "</figcaption></figure>" };
}
