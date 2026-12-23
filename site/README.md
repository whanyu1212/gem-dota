# gem docs site (Astro)

The docs site, deployed to <https://whanyu1212.github.io/gem-dota/> by
`.github/workflows/docs.yml` (pull requests build and check it without
deploying). The pages are Markdown in `src/content/docs/`; public assets (logo,
favicon, README banner, map figure) are in `public/`.

Needs Node 22.12 or newer (Astro 7; see `engines` in `package.json` and `.nvmrc`).

```bash
cd site
npm install
npm run dev          # http://localhost:4321/gem-dota/ (regenerates the API reference first)
npm run build        # API reference, then site/dist, then the Pagefind index in dist/pagefind
npm run gen          # regenerate the API reference pages only
npm run gen-all      # also the proto-field pages (needs scripts/download_protos.sh first)
npm run check-urls   # every URL in url-manifest.txt must be built
npm run check-links  # every internal link and #anchor in dist/ must resolve
npm run check        # type-check the Astro code
npm test             # navigation, Markdown plugin and colour-contrast tests (vitest)
```

`url-manifest.txt` lists the URLs the old VitePress site published (written from
its build with `node scripts/check-urls.mjs --write <dir>`). The
Astro build must keep all of them, so links to the docs keep working after the
move.

## Markdown

Pages are rendered with Astro's unified (remark/rehype) processor, configured
in `src/markdown/`, so the Markdown (first written for VitePress) renders the same way:

- `preprocess.ts` rewrites `::: info|tip|warning|danger|important|details`
  callouts, GitHub `> [!NOTE]`-style alerts, `::: code-group` tabs and
  `<<< @/path{lang}` file imports before parsing (`@` is the repository root);
- `rehype-heading-ids.ts` gives headings VitePress's IDs, so `#anchor` links keep
  working;
- `rehype-code-blocks.ts` wraps each code block in `.code-block` with a label:
  the language, or the file's path for a `<<<` import (plain text gets none).
  `src/lib/code-blocks.ts` adds the copy button and the fade shown while a
  block's code runs past its right edge;
- `rehype-heading-anchors.ts` adds a `#` link to each top-level h2–h4, shown on
  hover and focus. The link is empty (CSS draws the `#`), so the outline and
  search read the heading's text unchanged;
- `rehype-links.ts` turns `.md` links into page URLs, adds the `/gem-dota` base
  to absolute paths, and points links to unpublished repository files at GitHub.

SmartyPants is off: VitePress doesn't curl quotes or turn `--` into dashes.

## Layout and theme

- `src/nav.ts` defines the five sections (Guide, Recipes, Reference, Internals,
  Changelog), their sidebars, and which pages belong to each. The Reference
  sidebar is built from the reference pages (`src/lib/docs.ts`).
- `src/styles/tokens.css` holds every colour: the light theme and Night paper
  (dark). Dark follows the system setting until the reader picks one with the
  toggle; the choice is kept in `localStorage` (`gem-theme`).
- Fonts are self-hosted from Fontsource packages: Source Serif 4 (headings),
  Inter (text), JetBrains Mono (code).
- `src/markdown/shiki-theme.ts` is the code theme. Code blocks are dark in both
  themes.
- Generated pages (`reference/`, `cookbook/proto-fields/`) use a wider column and
  sans-serif headings.

## Home page

`src/pages/index.astro` is the home page. Its figures come from a committed
snapshot, so the build never parses a replay:

```bash
uv run python scripts/export_site_home_data.py [replay.dem]
```

writes `src/data/home.json` and two map images in `src/assets/`. The default
replay is the TI2026 fixture 8856501050, the match the committed snapshot comes
from. The snapshot holds:

- the match and its players (Table 1);
- gem's map overlay: half line, river, lotus pools and camps (Figure 1);
- the wards up at the first death of the match's biggest fight, with observer
  vision, and whole-match ward counts by region (Figure 2);
- that fight's hero paths, death spots and events: smoke, kills, buybacks and
  team totals (Figure 3 and its narration), with `home-fight.jpg`, a sharp crop
  of the map around it. Every sample, death and event carries its seconds since
  the fight window started, for the playback.

Figure 3 plays the fight back (`src/lib/playback.ts`): each hero's minimap icon,
ringed in its team's colour, moves along its sampled path at 4×, on a loop,
while the figure is on screen, and the narration follows the clock. Positions
between samples are interpolated for display. Paused, with reduced motion
(until play is pressed) or without JavaScript, it shows where everyone was at
the last death.

The export also copies the observer, sentry and fight heroes' icons into
`src/assets/icons/` from the icons that `scripts/fetch_item_icons.py` and
`scripts/fetch_hero_icons.py` download (run those first).

Ward positions are exact; hero paths and death spots are sampled positions.
Every paired diagram sits on one
two-column grid (`.pair`, `.figures`, `.fight` in `src/styles/home.css`), so
their edges line up. The recipe cards quote their recipe pages
(`src/data/recipes.ts`), and `tests/home.test.ts` fails if a quoted sentence is
no longer on its page.

## Fight readiness

The [lineup comparison](screenshots/fight-readiness.png) opens on fight 25
of match 8974053011. Expand a hero and choose **All readings** to open the
[hero inspector](screenshots/fight-readiness-inspector.png).

With the full replay and the downloaded hero and item icons in place,
regenerate the figure from
the repository root with `uv run python scripts/export_site_readiness.py`.
The script writes the opening rows to `site/src/data/readiness/index.json`
and a separate playback file per fight. Icons live in
`site/public/figures/readiness/` so re-exporting the home page for match
8856501050 leaves this figure intact. The docs build needs only the committed
files. The browser loads a playback when the reader selects **Watch fight**.

## Fight cooldowns

The [spell timelines](screenshots/fight-cooldowns.png) open on Dark Seer’s
Wall cast in fight 20 of match 8974053011. Choose **Opening** to rewind,
select a row to inspect the cast history or compare fights 26 and 30.

Run `uv run python scripts/export_site_cooldowns.py` from the repository
root with `tests/fixtures/opendota/8974053011.dem` available. The exporter
writes `site/src/data/cooldowns.json` and the figure reuses the readiness
hero icons. These three windows contain no pauses. The slider moves by
replay tick and displays the game clock recorded at that tick.

## BKB at death

The [paired snapshots](screenshots/bkb-ember.png) compare Ember Spirit’s
deaths in match 8974053011. Open **Damage** on either side to see the
final five seconds by damage type. Switch to [Double Black Hole](screenshots/bkb-black-hole.png)
for three heroes in match 9101299342, or [Earth Spirit](screenshots/bkb-earth-spirit.png)
for overlapping disables in match 9101190574.

Run `uv run python scripts/export_site_bkb.py` from the repository root with
these three replays in `tests/fixtures/opendota/` and the downloaded hero and
item icons available. The exporter writes `site/src/data/bkb.json`, reuses
readiness and courier icons, and copies additional artwork to
`site/public/figures/bkb/`. The figure renders at build time. Native radio
groups and disclosures work with JavaScript disabled.

## Courier cargo

The [top lane overview](screenshots/courier-timeline.png) opens on Centaur’s
courier at 00:50 in match 9097870389. Select
[Earthshaker](screenshots/courier-mid.png) to see his mana before delivery
in match 9101299342. For Winter Wyvern in 8974053011, choose **See all five
item journeys** to [compare transfers](screenshots/courier-journeys.png).
The charts use the selected courier owner’s sampled HP and mana.

Run `uv run python scripts/export_site_couriers.py` from the repository root
with all three full replays in `tests/fixtures/opendota/` and the hero and
item icons available. Pass a replay path to export a single match. The
script writes `site/src/data/couriers-centaur.json`,
`site/src/data/couriers-earthshaker.json` and `site/src/data/couriers.json`
and copies extra artwork to `site/public/figures/couriers/`. The site builds
from those files. The browser loads the other two snapshots on selection.

## Search

`npm run build` runs [Pagefind](https://pagefind.app) after Astro (`pagefind.yml`).
It indexes each page's `<article data-pagefind-body>` only, tagged with its
section; pages with `search: false` in their frontmatter are left out, and the
generated proto-field pages are weighted down. `src/components/Search.astro` is
the dialog (⌘K, Ctrl+K or `/`): results are grouped by section, best match
first. Search needs the built index, so it works in `npm run preview`, not
`npm run dev`, and the button stays hidden without JavaScript.

## Generated pages

Two scripts write Markdown into the content folder; both take the folder as an
argument (the defaults are below):

- `scripts/generate_api_reference.py [--reference-dir src/content/docs/reference]` keeps
  each reference page's text above `## Generated API` and regenerates the rest
  from the docstrings. `npm run build` and `npm run dev` run it.
- `scripts/generate_proto_field_docs.py [--out-dir src/content/docs/cookbook/proto-fields]`
  rewrites the proto-field pages from `proto_definitions/` (gitignored; fetch it
  with `scripts/download_protos.sh`). Run it by hand after a proto refresh.
