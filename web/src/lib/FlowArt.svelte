<!-- From a file and a database, through a pipeline, to a table: the empty canvas. -->
<script lang="ts"></script>

<svg class="flow-art" viewBox="0 0 400 156" width="400" height="156" aria-hidden="true">
  <!-- a sheet -->
  <path class="tint" d="M22 6h34l14 14v44H22z" />
  <path d="M56 6v14h14" />
  <path class="soft" d="M31 30h30M31 40h30M31 50h18" />
  <!-- a database -->
  <path class="tint" d="M18 100v36c0 6 12.5 11 28 11s28-5 28-11v-36" />
  <ellipse class="paper" cx="46" cy="100" rx="28" ry="11" />
  <path class="soft" d="M18 118c0 6 12.5 11 28 11s28-5 28-11" />
  <!-- into the pipeline -->
  <path class="flow" d="M84 36h22c10 0 12 4 12 12v16c0 8 4 12 12 12h8M84 118h22c10 0 12-4 12-12V88c0-8 4-12 12-12" />
  <path class="head" d="M137 70l10 6l-10 6z" />
  <!-- a computer -->
  <path class="tint" d="M164 26h84a5 5 0 0 1 5 5v67h-94V31a5 5 0 0 1 5-5z" />
  <path class="screen" d="M168 35h76v54h-76z" />
  <path class="prompt" d="M178 52l9 8l-9 8M193 70h14" />
  <path class="paper" d="M159 98h94l15 21v3a4 4 0 0 1-4 4H148a4 4 0 0 1-4-4v-3z" />
  <path d="M144 119h124" />
  <path class="soft" d="M169 105h74M165 112h82" stroke-dasharray="5 3" />
  <!-- out of it -->
  <path class="flow" d="M266 76h28" />
  <path class="head" d="M293 70l10 6l-10 6z" />
  <!-- a table -->
  <path class="paper" d="M314 38h72v76h-72z" />
  <path class="tint" d="M314 38h72v19h-72z" />
  <path d="M314 76h72M314 95h72M338 57v57" />
  <path class="figure" d="M356 66.5h20M364 85.5h12M352 104.5h24" />
</svg>

<style>
  .flow-art {
    max-width: 100%;
    height: auto;
    fill: none;
    stroke: var(--text-2);
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  /* A low window keeps its room for the text and the buttons. */
  @media (max-height: 760px) {
    .flow-art {
      display: none;
    }
  }
  .tint {
    fill: color-mix(in srgb, var(--text) 9%, var(--card));
  }
  .paper {
    fill: var(--card);
  }
  .soft {
    stroke: var(--muted);
  }
  .screen {
    fill: #262626;
    stroke: none;
  }
  .prompt {
    stroke: #fafafa;
    stroke-width: 2.5;
  }
  .flow,
  .figure {
    stroke: var(--accent);
    stroke-width: 2.5;
  }
  .head {
    fill: var(--accent);
    stroke: none;
  }
</style>
