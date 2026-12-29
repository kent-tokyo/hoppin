<script lang="ts">
  import { onMount } from 'svelte';
  import { RefreshCw, Search, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { failure } from './editor/failure';
  import StepIcon from './StepIcon.svelte';
  import type { Family } from './stepIcons';
  import { around, graph, layout, loadMap, NODE, reach, traceColumn, type MapAnswer, type MapMode, type MapNode, type NodeKind, type Trace } from './map';

  let { onopen }: { onopen: (path: string) => void } = $props();

  const t = i18n.t;
  /** More than this is not drawn at once. */
  const MOST = 400;

  let map = $state<MapAnswer | null>(null);
  let error = $state('');
  let loading = $state(false);
  let mode = $state<MapMode>('data');
  let query = $state('');
  let selected = $state<string | null>(null);
  let step = $state('');
  let column = $state('');
  let trace = $state<Trace | null>(null);
  let traceError = $state('');
  /** The width of the drawing area, and whether the drawing is shrunk to it. */
  let room = $state(0);
  let fitted = $state(true);

  const shape = $derived(map ? graph(map, mode) : { nodes: [], edges: [] });
  const byId = $derived(new Map(shape.nodes.map((n) => [n.id, n])));
  const current = $derived(selected ? (byId.get(selected) ?? null) : null);
  const up = $derived(current ? reach(shape.edges, current.id, 'up') : new Set<string>());
  const down = $derived(current ? reach(shape.edges, current.id, 'down') : new Set<string>());
  const wanted = $derived(query.trim() ? around(shape.nodes, shape.edges, query) : null);
  const visible = $derived.by(() => {
    const nodes = wanted ? shape.nodes.filter((n) => wanted.has(n.id)) : shape.nodes;
    // Too many to read at once: what is picked and what it is linked to.
    if (nodes.length <= MOST) return nodes;
    if (current) return nodes.filter((n) => n.id === current.id || up.has(n.id) || down.has(n.id)).slice(0, MOST);
    return [];
  });
  const shown = $derived(new Set(visible.map((n) => n.id)));
  const edges = $derived(shape.edges.filter((e) => shown.has(e.from) && shown.has(e.to)));
  const placed = $derived(layout(visible.map((n) => n.id), edges));
  // Names stay readable: past half size the drawing scrolls instead.
  const scale = $derived(fitted && room ? Math.max(0.5, Math.min(1, (room - 16) / (placed.width + 16))) : 1);
  const tooWide = $derived(room > 0 && placed.width + 16 > room - 16);
  const at = $derived(new Map(placed.nodes.map((p) => [p.id, p])));
  const unknown = $derived(map && current ? map.unknown.filter((u) => u.node === current.id) : []);
  const definitions = (ids: Set<string>) => shape.nodes.filter((n) => ids.has(n.id) && (n.kind === 'pipeline' || n.kind === 'workflow'));

  async function load() {
    loading = true;
    error = '';
    try {
      map = await loadMap();
    } catch (e) {
      error = failure(e);
    } finally {
      loading = false;
    }
  }
  onMount(() => void load());

  function select(n: MapNode | null) {
    selected = n?.id ?? null;
    step = n?.steps[n.steps.length - 1] ?? '';
    column = '';
    trace = null;
    traceError = '';
  }

  async function follow(e: SubmitEvent) {
    e.preventDefault();
    if (!current?.path) return;
    traceError = '';
    trace = null;
    try {
      trace = await traceColumn(current.path, step, column.trim());
    } catch (err) {
      traceError = failure(err);
    }
  }

  const ICONS: Record<NodeKind, Family> = { pipeline: 'merge', workflow: 'run', table: 'database', files: 'text', folder: 'folder', schedule: 'wait' };
  const clip = (s: string, n = 24) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);
  const kindName = (n: MapNode) => t(`map.kind.${n.kind}`);
  const label = (n: MapNode) => `${kindName(n)}: ${n.label}${n.detail ? ` (${n.detail})` : ''}`;
  const path = (e: { from: string; to: string }) => {
    const a = at.get(e.from)!;
    const b = at.get(e.to)!;
    const x1 = a.x + NODE.width;
    const y1 = a.y + NODE.height / 2;
    const x2 = b.x;
    const y2 = b.y + NODE.height / 2;
    const bend = Math.max(30, Math.abs(x2 - x1) / 2);
    return `M ${x1} ${y1} C ${x1 + bend} ${y1}, ${x2 - bend} ${y2}, ${x2} ${y2}`;
  };
  const dimmed = (id: string) => !!current && id !== current.id && !up.has(id) && !down.has(id);
  /** A link lies on the way up to the picked node or down from it. */
  const onPath = (e: { from: string; to: string }) =>
    !!current && ((up.has(e.from) && (up.has(e.to) || e.to === current.id)) || (down.has(e.to) && (down.has(e.from) || e.from === current.id)));
</script>

<section class="map" aria-labelledby="map-title">
  <header>
    <h1 id="map-title">{t('map.title')}</h1>
    {#if map}<span class="muted mono folder" title={map.folder}>{map.folder}</span>{/if}
  </header>

  <div class="tools">
    <div class="modes" role="group" aria-label={t('map.mode')}>
      {#each ['data', 'jobs'] as const as m (m)}
        <button class="btn sm" aria-pressed={mode === m} onclick={() => { mode = m; select(null); }}>{t(`map.mode.${m}`)}</button>
      {/each}
    </div>
    <label class="search">
      <Search size={16} strokeWidth={1.5} />
      <input class="input" type="search" bind:value={query} placeholder={t('map.search')} aria-label={t('map.search')} />
    </label>
    <button class="btn sm" onclick={load} disabled={loading}><RefreshCw size={14} strokeWidth={1.5} />{t('map.reload')}</button>
    {#if tooWide}
      <button class="btn sm" aria-pressed={fitted} onclick={() => (fitted = !fitted)}>{t('pe.zoom.fit')}</button>
    {/if}
    <span class="muted count" role="status">{loading ? t('map.loading') : map ? t('map.count', { n: i18n.number(visible.length) }) : ''}</span>
  </div>

  {#if error}<p class="bad" role="alert">{error}</p>{/if}
  {#if map?.more}<p class="muted">{t('map.more')}</p>{/if}

  <div class="columns">
    <div class="canvas" bind:clientWidth={room}>
      {#if map && !visible.length}
        <p class="empty muted">{t(shape.nodes.length > MOST ? 'map.tooMany' : 'map.empty')}</p>
      {:else if map}
        <svg width={(placed.width + 16) * scale} height={(placed.height + 16) * scale} viewBox="-8 -8 {placed.width + 16} {placed.height + 16}" role="group" aria-label={t('map.title')}>
          <defs>
            <marker id="map-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto">
              <path d="M0 0L8 4L0 8z" />
            </marker>
          </defs>
          {#each edges as e (`${e.from} ${e.to} ${e.kind}`)}
            <path class="edge {e.kind}" class:faded={current && !onPath(e)} class:lit={onPath(e)} d={path(e)} marker-end="url(#map-arrow)">
              <title>{t(`map.edge.${e.kind}`)}</title>
            </path>
          {/each}
          {#each visible as n (n.id)}
            {@const p = at.get(n.id)!}
            <g
              class="node {n.kind}"
              class:faded={dimmed(n.id)}
              class:picked={selected === n.id}
              class:broken={!!n.problem}
              transform="translate({p.x} {p.y})"
              role="button"
              tabindex="0"
              aria-label={label(n)}
              aria-pressed={selected === n.id}
              onclick={() => select(n)}
              onkeydown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  select(n);
                }
              }}
            >
              <title>{label(n)}</title>
              <rect width={NODE.width} height={NODE.height} rx={n.kind === 'table' || n.kind === 'files' || n.kind === 'folder' ? 22 : 8} />
              <StepIcon family={ICONS[n.kind]} size={22} x={12} y={(NODE.height - 22) / 2} />
              <text x="42" y="19">{clip(n.label)}</text>
              <text class="sub" x="42" y="35">{clip(n.detail ? `${kindName(n)} · ${n.detail}` : kindName(n), 28)}</text>
            </g>
          {/each}
        </svg>
      {/if}
    </div>

    <aside aria-label={t('map.details')}>
      {#if current}
        <div class="head">
          <h2>{current.label}</h2>
          <button class="btn ghost sm" aria-label={t('lib.cancel')} onclick={() => select(null)}><X size={16} strokeWidth={1.5} /></button>
        </div>
        <p class="muted">{kindName(current)}{current.detail ? ` · ${current.detail}` : ''}</p>
        {#if current.path}
          <p class="mono path">{current.path}</p>
          <button class="btn sm" onclick={() => onopen(current.path!)}>{t('pe.history.open')}</button>
        {/if}
        {#if current.problem}<p class="bad">{current.problem}</p>{/if}

        {#each [['map.affects', definitions(down)], ['map.depends', definitions(up)]] as const as [title, list] (title)}
          <h3>{t(title)} ({i18n.number(list.length)})</h3>
          <ul>
            {#each list as n (n.id)}
              <li><button class="link" onclick={() => select(n)}>{n.label}</button></li>
            {:else}
              <li class="muted">{t('map.none')}</li>
            {/each}
          </ul>
        {/each}

        {#if unknown.length}
          <h3>{t('map.unknown')}</h3>
          <ul>
            {#each unknown as u (u.name)}<li class="mono">{u.name}</li>{/each}
          </ul>
        {/if}

        {#if current.kind === 'pipeline' && current.path && current.steps.length}
          <h3>{t('map.column')}</h3>
          <form onsubmit={follow}>
            <label>{t('map.column.step')}
              <select class="select" bind:value={step}>
                {#each current.steps as s (s)}<option>{s}</option>{/each}
              </select>
            </label>
            <label>{t('map.column.name')}<input class="input" bind:value={column} required /></label>
            <button class="btn primary sm" disabled={!column.trim()}>{t('map.column.follow')}</button>
          </form>
          {#if traceError}<p class="bad" role="alert">{traceError}</p>{/if}
          {#if trace}
            <ol class="trace">
              {#each trace.segments as s, i (i)}
                <li>
                  <strong class="mono">{s.path}</strong>
                  {#if s.error}<span class="bad">{s.error}</span>{/if}
                  <ul>
                    {#each s.nodes as n (`${n.step} ${n.column}`)}
                      <li class="mono">{n.step}.{n.column} <span class="muted">{t(`map.status.${n.status}`)}</span></li>
                    {/each}
                  </ul>
                  {#each s.sources as src (`${src.step} ${src.place}`)}
                    <p class="muted">{src.step} ← {src.place}{src.writers.length ? '' : ` (${t('map.noWriter')})`}</p>
                  {/each}
                </li>
              {/each}
            </ol>
            <p class="muted">{t('map.column.byName')}</p>
            {#if trace.truncated}<p class="bad">{t('map.column.cut')}</p>{/if}
          {/if}
        {/if}
      {:else}
        <p class="muted">{t('map.pick')}</p>
      {/if}
    </aside>
  </div>
</section>

<style>
  .map { display: flex; flex-direction: column; gap: 16px; }
  header { display: flex; align-items: baseline; gap: 12px; min-width: 0; }
  h1 { font-size: 20px; font-weight: 600; white-space: nowrap; }
  h2 { font-size: 16px; font-weight: 600; overflow-wrap: anywhere; }
  h3 { margin-top: 12px; font-size: 12px; font-weight: 500; color: var(--muted); }
  .muted { color: var(--muted); }
  .bad { color: var(--negative); overflow-wrap: anywhere; }
  .folder { font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tools { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .modes { display: inline-flex; gap: 4px; }
  .modes [aria-pressed='true'] { background: var(--raised); border-color: var(--text); font-weight: 500; }
  .search { position: relative; flex: 0 1 320px; min-width: 200px; }
  .search :global(svg) { position: absolute; left: 12px; top: 10px; color: var(--muted); pointer-events: none; }
  .search .input { width: 100%; padding-left: 36px; }
  .count { margin-left: auto; font-size: 13px; }
  .columns { display: grid; grid-template-columns: minmax(0, 1fr) 300px; gap: 16px; align-items: start; }
  .canvas, aside { border: 1px solid var(--line); border-radius: var(--r-card); background: var(--card); }
  .canvas { overflow: auto; max-height: 72vh; min-height: 320px; padding: 8px; }
  .empty { padding: 24px; }
  aside { display: flex; flex-direction: column; gap: 4px; max-height: 72vh; overflow: auto; padding: 16px; font-size: 14px; }
  aside ul, aside ol { margin: 0; padding-left: 18px; }
  .head { display: flex; justify-content: space-between; gap: 8px; }
  .path { font-size: 12px; overflow-wrap: anywhere; }
  .link { padding: 0; border: 0; background: none; color: var(--text); text-align: start; text-decoration: underline; text-underline-offset: 3px; cursor: pointer; }
  form { display: grid; gap: 8px; justify-items: start; }
  form label { display: grid; gap: 4px; width: 100%; font-size: 13px; }
  .trace li { margin-bottom: 8px; overflow-wrap: anywhere; }

  svg { display: block; }
  marker path { fill: var(--muted); }
  .edge { fill: none; stroke: var(--muted); stroke-width: 1.25; opacity: 0.6; }
  .edge.match, .edge.data, .edge.starts { stroke-dasharray: 5 4; }
  .edge.wipe, .edge.delete, .edge.remove { stroke: var(--caution); }
  .edge.lit { stroke: var(--accent); opacity: 1; stroke-width: 2; }
  .node { cursor: pointer; }
  .node rect { fill: var(--card); stroke: var(--line); stroke-width: 1.5; }
  .node.table rect, .node.files rect, .node.folder rect { fill: var(--raised); }
  .node.workflow rect { stroke: var(--text); }
  .node.schedule rect { stroke-dasharray: 5 4; stroke: var(--muted); }
  .node.broken rect { stroke: var(--negative); }
  .node text { fill: var(--text); font-size: 13px; pointer-events: none; }
  .node :global(.step-icon) { color: var(--text-2); }
  .node .sub { fill: var(--muted); font-size: 11px; }
  .node:hover rect { stroke: var(--accent); }
  .node.picked rect, .node:focus-visible rect { stroke: var(--accent); stroke-width: 2.5; }
  .node:focus { outline: none; }
  .faded { opacity: 0.25; }

  @media (max-width: 800px) {
    .columns { grid-template-columns: minmax(0, 1fr); }
    aside { max-height: none; }
  }
</style>
