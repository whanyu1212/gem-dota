/** The recipe's example fight renders at build time, including all ten disclosures. */
import data from "../data/readiness/index.json";
import { lineups } from "../lib/readiness-data";

export function readinessFigure(base: string): { open: string; close: string } {
  const assets = `${base.replace(/\/$/, "")}/figures/readiness/`;
  const fight = data.fights.find(f => f.number === 25)!;
  const huskar = fight.rows.find(r => r.hero?.icon === "huskar");
  const open = [
    `<figure class="fig recipe-fig readiness" data-recipe-figure="readiness" data-assets="${assets}" data-pagefind-ignore>`,
    `<div class="rd-header"><div class="rd-meta"><small>Match ${fight.match}</small><small data-tick>Opening tick ${fight.tick}</small></div>`,
    '<div class="rd-controls"><button type="button" data-step="-1" aria-label="Previous fight">‹</button>',
    `<label><span data-number>Fight ${fight.number}</span><select aria-label="Select fight"></select></label>`,
    '<button type="button" data-step="1" aria-label="Next fight">›</button>',
    `<span data-clock-start>${fight.time}</span><button type="button" data-watch aria-haspopup="dialog">▶ Watch fight</button></div>`,
    '<div class="rd-strip"></div></div>',
    `<div data-lineups>${lineups(fight, data.items, assets, huskar?.id)}</div>`,
    '<dialog aria-labelledby="rd-title"><div class="rd-meta"><strong id="rd-title"></strong>',
    '<button type="button" data-close aria-label="Close">×</button></div><div data-content></div></dialog>',
    "<figcaption>",
  ].join("");
  return { open, close: "</figcaption></figure>" };
}
