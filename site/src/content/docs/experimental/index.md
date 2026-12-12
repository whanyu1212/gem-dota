# Experimental Features

The records in this section join several replay facts into one record per
route, Roshan, smoke, fight, or point. They hold no tags, scores, or verdicts:
gem reports what the replay shows, and answering questions from it is left to
you (see [Recipes](../cookbook/questions.md)).

## Macro and fight analyses

<div class="guide-grid">
  <a class="guide-card" href="/experimental/farming-patterns">
    <span class="guide-card-title">Farming Patterns</span>
    <span class="guide-card-desc">Camp-local route windows from <code>build_farming_routes()</code>, neutral kills, and transit evidence.</span>
  </a>
  <a class="guide-card" href="/experimental/rosh-conversion">
    <span class="guide-card-title">Roshan Conversion</span>
    <span class="guide-card-desc">Aegis lifecycle, fights, structures, economy, wards, and Tormentors after each Roshan kill.</span>
  </a>
  <a class="guide-card" href="/experimental/smoke-analysis">
    <span class="guide-card-title">Smoke Analysis</span>
    <span class="guide-card-desc">Smoked hero modifier windows, enemy visibility during the smoke, and the fights that followed.</span>
  </a>
  <a class="guide-card" href="/experimental/fight-positioning">
    <span class="guide-card-title">Fight Positioning</span>
    <span class="guide-card-desc">Team geometry at four bounded fight moments with position freshness and opposing visibility.</span>
  </a>
  <a class="guide-card" href="/experimental/fight-timeline">
    <span class="guide-card-title">Fight Timeline</span>
    <span class="guide-card-desc">Per-fight casts, damage attribution, kill-window lead-up, and gold/XP paid for each death.</span>
  </a>
  <a class="guide-card" href="/experimental/map-annotations">
    <span class="guide-card-title">Map Regions and Camps</span>
    <span class="guide-card-desc">Patch 7.42 map regions (<code>gem.region_of()</code>), neutral camp coordinates, and lane geometry.</span>
  </a>
</div>

## Vision and calibration

<div class="guide-grid">
  <a class="guide-card" href="/experimental/estimate-vision">
    <span class="guide-card-title">Point-Vision Evidence</span>
    <span class="guide-card-desc">Bounded hero and observer geometry via <code>assess_point_vision()</code> with explicit incompleteness and provenance.</span>
  </a>
  <a class="guide-card" href="/experimental/vision-modifiers">
    <span class="guide-card-title">Vision Modifiers</span>
    <span class="guide-card-desc">Direct reveal and reveal-aura lifecycles tracked from combat-log modifier events.</span>
  </a>
  <a class="guide-card" href="/experimental/farming-patterns-calibration">
    <span class="guide-card-kicker">Calibration corpus</span>
    <span class="guide-card-title">Farming Route Calibration</span>
    <span class="guide-card-desc">Real-replay facts and boundary invariants guarded by the farming-route regression corpus.</span>
  </a>
  <a class="guide-card" href="/experimental/rosh-conversion-calibration">
    <span class="guide-card-kicker">Calibration corpus</span>
    <span class="guide-card-title">Roshan Conversion Calibration</span>
    <span class="guide-card-desc">Real-replay attribution, Aegis lifecycle, and fight-association facts guarded by the Roshan corpus.</span>
  </a>
</div>

## What makes them experimental

- They join facts that the replay records separately, such as a camp catalog
  and sampled positions, or a Roshan kill and the fights that followed.
- Some of their choices are analytical rather than read directly from the
  replay: window lengths, segment boundaries, and evidence categories such as
  `strong_farm_evidence`.
- Those choices, and the record fields, may still change between releases.

> [!IMPORTANT]
> Experimental does **not** mean guessed.
>
> Each page states its inputs, windows, and boundaries, and every field is
> either a replay fact or a documented derivation of one. Where the replay
> lacks evidence, the record says so instead of filling the gap.

## Background

If you want to see how the underlying replay fields are decoded first, read
the [Bits & Bytes Primer](../cookbook/bits-and-bytes-primer.md) and
[Parser Internals](../deep-dives/index.md), or jump straight to worked
examples in [Recipes](../cookbook/questions.md).