# Proto Cookbook

Concept-first walkthroughs for readers who want to understand how Source 2
replay bytes and protobuf messages fit together, without starting from
bit-level implementation code.

<div class="guide-grid">
  <a class="guide-card" href="/cookbook/bits-and-bytes-primer">
    <span class="guide-card-title">Bits &amp; Bytes Primer</span>
    <span class="guide-card-desc">Crash course in LSB-first bitstreams, varints, zigzag encoding, and quantized floats using real replay bytes.</span>
  </a>
  <a class="guide-card" href="/cookbook/proto-parsing-pipeline">
    <span class="guide-card-title">How Proto Parsing Works</span>
    <span class="guide-card-desc">What protobuf is, how a replay is layered into outer envelopes and inner messages, and where protobuf stops.</span>
  </a>
  <a class="guide-card" href="/cookbook/proto-files">
    <span class="guide-card-title">The Proto Files gem Uses</span>
    <span class="guide-card-desc">Where Valve's 84 <code>.proto</code> files come from and what each of the 9 files gem reads carries.</span>
  </a>
  <a class="guide-card" href="/cookbook/proto-fields/">
    <span class="guide-card-title">Proto Field Atlas</span>
    <span class="guide-card-desc">Every message and enum across all 84 proto files, field by field, grouped by whether gem uses the file.</span>
  </a>
</div>