<script lang="ts">
  import { GLYPHS, familyOf, type Family, type Glyph } from './stepIcons';

  /** `family` picks the picture directly; `x` and `y` place it inside another drawing. */
  let {
    type = '',
    kind = 'pipeline',
    family: given,
    size = 18,
    x,
    y,
  }: { type?: string; kind?: string; family?: Family; size?: number; x?: number; y?: number } = $props();

  const family = $derived(given ?? familyOf(type, kind) ?? 'columns');
  const glyph: Glyph = $derived(GLYPHS[family]);
</script>

<!-- The step's name is always beside it, so the picture is not read aloud. -->
<svg class="step-icon" data-family={family} {x} {y} width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
  {#if glyph.body}<path class="body" d={glyph.body} />{/if}
  {#if glyph.line}<path d={glyph.line} />{/if}
  {#if glyph.mark}<path class="mark" d={glyph.mark} />{/if}
</svg>

<style>
  .step-icon {
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .body {
    fill: var(--icon-tint, color-mix(in srgb, currentColor 10%, transparent));
  }
  /* Vermilion on inputs and outputs only; the parent sets it. */
  .mark {
    stroke: var(--icon-mark, currentColor);
  }
</style>
