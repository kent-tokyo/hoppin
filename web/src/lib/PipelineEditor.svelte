<script lang="ts">
  import { onMount } from 'svelte';
  import { FilePlus, FolderOpen, Download, Code, Trash2, Plus, X, TriangleAlert, CircleCheck } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { listenForDrops } from './drop';
  import { ApiError } from './api';
  import {
    EXAMPLES,
    NODE_H,
    NODE_W,
    ROUTES,
    compose,
    emptyPipeline,
    fieldKind,
    fileName,
    freeName,
    importHop,
    parseToml,
    placeMissing,
    plainString,
    removeStep,
    renameStep,
    stepTypes,
    tomlString,
    type Answer,
    type Pipeline,
    type Role,
    type StepType,
    type When,
  } from './pipeline';

  const t = i18n.t;
  const STORAGE_KEY = 'hoppin.pipeline';

  function load(): Pipeline {
    try {
      const saved = localStorage.getItem(STORAGE_KEY);
      if (saved) return { ...emptyPipeline(), ...JSON.parse(saved) };
    } catch {
      // A damaged or missing copy: start empty.
    }
    return emptyPipeline();
  }

  let p = $state<Pipeline>(load());
  let types = $state<StepType[]>([]);
  let sel = $state<{ kind: 'step'; name: string } | { kind: 'hop'; index: number } | null>(null);
  let answer = $state<Answer | null>(null);
  let checking = $state(false);
  let notes = $state<string[]>([]);
  let showToml = $state(false);
  let loadError = $state('');
  let nameError = $state('');
  let fileInput: HTMLInputElement;
  let canvas: HTMLDivElement;

  const layout = $derived(placeMissing(p));
  const typeOf = $derived(new Map(types.map((x) => [x.type, x])));
  const roleOf = (ty: string): Role => typeOf.get(ty)?.role ?? 'transform';
  const selectedStep = $derived.by(() => {
    const s = sel;
    return s?.kind === 'step' ? (p.steps.find((x) => x.name === s.name) ?? null) : null;
  });
  const selectedHop = $derived(sel?.kind === 'hop' ? p.hops[sel.index] ?? null : null);
  const problem = $derived(answer?.problem ?? null);
  const size = $derived(
    Object.values(layout).reduce(
      ([w, h], [x, y]) => [Math.max(w, x + NODE_W + 160), Math.max(h, y + NODE_H + 160)],
      [960, 560],
    ),
  );

  onMount(() => {
    stepTypes()
      .then((x) => (types = x))
      .catch(() => (loadError = t('error.server')));
    const stop = listenForDrops(open, () => {});
    const key = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (target.closest('input, textarea, select')) return;
      if ((e.key === 'Delete' || e.key === 'Backspace') && sel) {
        e.preventDefault();
        deleteSelection();
      } else if (e.key === 'Escape') {
        sel = null;
      }
    };
    window.addEventListener('keydown', key);
    return () => {
      stop();
      window.removeEventListener('keydown', key);
    };
  });

  // Keep a copy, and check the pipeline with Hoppin's own parser after each change.
  let request = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const snapshot = JSON.stringify(p);
    try {
      localStorage.setItem(STORAGE_KEY, snapshot);
    } catch {
      // Storage full or off: the pipeline still lives in the page.
    }
    clearTimeout(timer);
    if (!p.steps.length) {
      answer = null;
      return;
    }
    checking = true;
    const id = ++request;
    timer = setTimeout(async () => {
      try {
        const a = await compose(JSON.parse(snapshot));
        if (id === request) answer = a;
      } catch (e) {
        if (id === request) loadError = e instanceof ApiError && e.offline ? t('error.server') : String(e);
      } finally {
        if (id === request) checking = false;
      }
    }, 300);
  });

  function update(next: Pipeline) {
    p = next;
  }

  function label(ty: string): string {
    return i18n.has(`st.${ty}`) ? t(`st.${ty}`) : ty;
  }

  // --- Steps and hops -----------------------------------------------------

  function addStep(ty: string) {
    const name = freeName(p, label(ty));
    const after = selectedStep;
    const next: Pipeline = { ...p, steps: [...p.steps, { name, type: ty, fields: [] }], layout: { ...layout } };
    if (after && roleOf(after.type) !== 'output' && roleOf(ty) !== 'input') {
      next.hops = [...p.hops, { from: after.name, to: name, when: 'rows' }];
      const [x, y] = layout[after.name];
      next.layout[name] = free(next.layout, x + NODE_W + 72, y);
    } else {
      const xs = Object.values(layout);
      const x = roleOf(ty) === 'input' ? 48 : xs.reduce((m, [x]) => Math.max(m, x + NODE_W + 72), 48);
      next.layout[name] = free(next.layout, x, 48);
    }
    update(next);
    sel = { kind: 'step', name };
  }

  /** The first spot at or below (x, y) that no step covers. */
  function free(l: Record<string, [number, number]>, x: number, y: number): [number, number] {
    let yy = y;
    while (Object.values(l).some(([a, b]) => Math.abs(a - x) < NODE_W && Math.abs(b - yy) < NODE_H + 16)) {
      yy += NODE_H + 40;
    }
    return [x, yy];
  }

  function deleteSelection() {
    if (sel?.kind === 'step') update(removeStep(p, sel.name));
    else if (sel?.kind === 'hop') update({ ...p, hops: p.hops.filter((_, i) => i !== (sel as { index: number }).index) });
    sel = null;
  }

  function rename(from: string, to: string) {
    const name = to.trim();
    nameError = '';
    if (!name || name === from) return;
    if (p.steps.some((s) => s.name === name)) {
      nameError = t('pe.duplicate', { name });
      return;
    }
    update(renameStep(p, from, name));
    sel = { kind: 'step', name };
  }

  function setField(step: string, key: string, value: string) {
    update({
      ...p,
      steps: p.steps.map((s) => {
        if (s.name !== step) return s;
        const others = s.fields.filter((f) => f.key !== key);
        if (!value.trim()) return { ...s, fields: others };
        const at = s.fields.findIndex((f) => f.key === key);
        const fields = [...s.fields];
        if (at >= 0) fields[at] = { key, value };
        else fields.push({ key, value });
        return { ...s, fields };
      }),
    });
  }

  function fieldValue(step: string, key: string): string {
    return p.steps.find((s) => s.name === step)?.fields.find((f) => f.key === key)?.value ?? '';
  }

  function setRoute(index: number, when: When) {
    update({ ...p, hops: p.hops.map((h, i) => (i === index ? { ...h, when } : h)) });
  }

  // --- Dragging -----------------------------------------------------------

  let moving: { name: string; dx: number; dy: number; moved: boolean } | null = null;
  let linking = $state<{ from: string; x: number; y: number } | null>(null);

  function point(e: PointerEvent): [number, number] {
    const r = canvas.getBoundingClientRect();
    return [e.clientX - r.left + canvas.scrollLeft, e.clientY - r.top + canvas.scrollTop];
  }

  function nodeDown(e: PointerEvent, name: string) {
    if (e.button !== 0) return;
    const [x, y] = point(e);
    const [nx, ny] = layout[name];
    moving = { name, dx: x - nx, dy: y - ny, moved: false };
    sel = { kind: 'step', name };
    nameError = '';
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up, { once: true });
  }

  function portDown(e: PointerEvent, from: string) {
    e.stopPropagation();
    if (e.button !== 0) return;
    const [x, y] = point(e);
    linking = { from, x, y };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up, { once: true });
  }

  function move(e: PointerEvent) {
    const [x, y] = point(e);
    if (linking) {
      linking = { ...linking, x, y };
    } else if (moving) {
      const snap = (v: number) => Math.max(0, Math.round(v / 8) * 8);
      const at: [number, number] = [snap(x - moving.dx), snap(y - moving.dy)];
      const [ox, oy] = layout[moving.name];
      if (at[0] !== ox || at[1] !== oy) {
        moving.moved = true;
        p.layout = { ...layout, [moving.name]: at };
      }
    }
  }

  function up(e: PointerEvent) {
    window.removeEventListener('pointermove', move);
    if (linking) {
      const target = (document.elementFromPoint(e.clientX, e.clientY) as HTMLElement | null)?.closest<HTMLElement>(
        '.node',
      );
      const to = target?.dataset.name;
      const from = linking.from;
      linking = null;
      if (to && to !== from && !p.hops.some((h) => h.from === from && h.to === to)) {
        update({ ...p, hops: [...p.hops, { from, to, when: 'rows' }] });
        sel = { kind: 'hop', index: p.hops.length - 1 };
      }
    }
    moving = null;
  }

  function edge(from: string, to: string): string {
    const a = layout[from];
    const b = layout[to];
    if (!a || !b) return '';
    const [x1, y1] = [a[0] + NODE_W, a[1] + NODE_H / 2];
    const [x2, y2] = [b[0], b[1] + NODE_H / 2];
    const dx = Math.max(48, Math.abs(x2 - x1) / 2);
    return `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
  }

  function middle(from: string, to: string): [number, number] {
    const a = layout[from];
    const b = layout[to];
    return [(a[0] + NODE_W + b[0]) / 2, (a[1] + b[1]) / 2 + NODE_H / 2];
  }

  // --- Files ----------------------------------------------------------------

  async function open(f: File) {
    loadError = '';
    try {
      const a = /\.hpl$/i.test(f.name) ? await importHop(f) : await parseToml(await f.text());
      if (!a.pipeline) {
        loadError = a.problem?.message ?? 'error';
        return;
      }
      p = a.pipeline;
      notes = a.notes ?? [];
      answer = a;
      sel = null;
    } catch (e) {
      loadError = e instanceof ApiError && e.offline ? t('error.server') : String(e);
    }
  }

  function startNew() {
    if (p.steps.length && !confirm(t('pe.newConfirm'))) return;
    p = emptyPipeline();
    notes = [];
    answer = null;
    sel = null;
  }

  function download() {
    if (!answer) return;
    const blob = new Blob([answer.toml], { type: 'application/toml' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = fileName(p);
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }

  const ROLES: Role[] = ['input', 'transform', 'output'];
</script>

<section class="editor" aria-label={t('nav.pipeline')}>
  <header class="toolbar">
    <div class="title">
      <h1>{p.name || t('pe.untitled')}</h1>
      {#if p.steps.length}
        <span class="status" data-state={checking ? 'checking' : problem ? 'bad' : 'ok'} role="status">
          {#if checking}
            {t('pe.checking')}
          {:else if problem}
            <TriangleAlert size={14} strokeWidth={1.5} />{t('pe.invalid')}
          {:else}
            <CircleCheck size={14} strokeWidth={1.5} />{t('pe.valid')}
          {/if}
        </span>
      {/if}
    </div>
    <div class="actions">
      <button class="btn" onclick={startNew}><FilePlus size={16} strokeWidth={1.5} />{t('pe.new')}</button>
      <button class="btn" onclick={() => fileInput.click()}>
        <FolderOpen size={16} strokeWidth={1.5} />{t('pe.open')}
      </button>
      <button class="btn" aria-pressed={showToml} onclick={() => (showToml = !showToml)} disabled={!answer}>
        <Code size={16} strokeWidth={1.5} />{t('pe.toml')}
      </button>
      <button class="btn primary" onclick={download} disabled={!answer}>
        <Download size={16} strokeWidth={1.5} />{t('pe.save')}
      </button>
      <input
        bind:this={fileInput}
        class="visually-hidden"
        type="file"
        accept=".toml,.hpl"
        onchange={(e) => {
          const f = (e.currentTarget as HTMLInputElement).files?.[0];
          if (f) open(f);
          (e.currentTarget as HTMLInputElement).value = '';
        }}
      />
    </div>
  </header>

  {#if loadError}
    <div class="banner bad" role="alert"><TriangleAlert size={16} strokeWidth={1.5} /><p class="mono">{loadError}</p></div>
  {/if}
  {#if problem && p.steps.length}
    <button
      type="button"
      class="banner bad"
      onclick={() => {
        if (problem.step) sel = { kind: 'step', name: problem.step };
        else if (problem.hop !== null) sel = { kind: 'hop', index: problem.hop };
      }}
    >
      <TriangleAlert size={16} strokeWidth={1.5} /><span class="mono">{problem.message}</span>
    </button>
  {/if}

  <div class="body">
    <nav class="palette" aria-label={t('pe.palette')}>
      <p class="hint">{t('pe.paletteHint')}</p>
      {#each ROLES as role (role)}
        <h2>{t(`pe.role.${role}`)}</h2>
        <ul>
          {#each types.filter((x) => x.role === role) as ty (ty.type)}
            <li>
              <button type="button" onclick={() => addStep(ty.type)} data-role={role}>
                <Plus size={14} strokeWidth={1.5} />
                <span>{label(ty.type)}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/each}
    </nav>

    <div class="stage">
      <div
        class="canvas"
        bind:this={canvas}
        role="application"
        aria-label={t('pe.canvas')}
        onpointerdown={(e) => {
          if (e.target === e.currentTarget || (e.target as Element).classList.contains('sheet-bg')) sel = null;
        }}
      >
        <div class="plane sheet-bg" style:width="{size[0]}px" style:height="{size[1]}px">
          <svg class="edges" width={size[0]} height={size[1]} aria-hidden="true">
            <defs>
              <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto">
                <path d="M 0 1 L 9 5 L 0 9 z" />
              </marker>
            </defs>
            {#each p.hops as h, i (i)}
              {@const d = edge(h.from, h.to)}
              {#if d}
                <g
                  class="edge"
                  data-when={h.when}
                  class:selected={sel?.kind === 'hop' && sel.index === i}
                  class:bad={problem?.hop === i}
                >
                  <path class="hit" {d} role="button" tabindex="-1" aria-label={t('pe.hop')} onpointerdown={(e) => { e.stopPropagation(); sel = { kind: 'hop', index: i }; }} />
                  <path class="line" {d} marker-end="url(#arrow)" />
                </g>
              {/if}
            {/each}
            {#if linking}
              {@const a = layout[linking.from]}
              <path
                class="line pending"
                d="M {a[0] + NODE_W} {a[1] + NODE_H / 2} L {linking.x} {linking.y}"
                marker-end="url(#arrow)"
              />
            {/if}
          </svg>
          {#each p.hops as h, i (i)}
            {#if h.when !== 'rows' && layout[h.from] && layout[h.to]}
              {@const [mx, my] = middle(h.from, h.to)}
              <button
                type="button"
                class="route"
                data-when={h.when}
                style:left="{mx}px"
                style:top="{my}px"
                onclick={() => (sel = { kind: 'hop', index: i })}
              >
                {t(`pe.route.${h.when}`)}
              </button>
            {/if}
          {/each}
          {#each p.steps as s (s.name)}
            {@const role = roleOf(s.type)}
            {@const at = layout[s.name]}
            <div
              class="node"
              data-name={s.name}
              data-role={role}
              class:selected={sel?.kind === 'step' && sel.name === s.name}
              class:bad={problem?.step === s.name}
              style:left="{at[0]}px"
              style:top="{at[1]}px"
              role="button"
              tabindex="0"
              onpointerdown={(e) => nodeDown(e, s.name)}
              onkeydown={(e) => {
                if (e.key === 'Enter') sel = { kind: 'step', name: s.name };
              }}
            >
              <span class="node-type">{label(s.type)}</span>
              <span class="node-name">{s.name}</span>
              {#if role !== 'input'}<span class="port in" aria-hidden="true"></span>{/if}
              {#if role !== 'output'}
                <span class="port out" aria-hidden="true" onpointerdown={(e) => portDown(e, s.name)}></span>
              {/if}
            </div>
          {/each}
        </div>
        {#if !p.steps.length}
          <div class="empty">
            <h2>{t('pe.empty.title')}</h2>
            <p>{t('pe.empty.body')}</p>
          </div>
        {/if}
      </div>
      {#if p.steps.length}<p class="canvas-hint">{t('pe.connectHint')}</p>{/if}
      {#if showToml && answer}
        <pre class="toml mono">{answer.toml}</pre>
      {/if}
    </div>

    <aside class="inspector">
      {#if selectedStep}
        {@const s = selectedStep}
        {@const ty = typeOf.get(s.type)}
        <div class="insp-head">
          <span class="kind">{label(s.type)}</span>
          <button class="icon" title={t('pe.delete')} aria-label={t('pe.delete')} onclick={deleteSelection}>
            <Trash2 size={16} strokeWidth={1.5} />
          </button>
        </div>
        <label class="field">
          <span>{t('pe.stepName')}</span>
          <input
            class="input"
            value={s.name}
            onchange={(e) => rename(s.name, (e.currentTarget as HTMLInputElement).value)}
          />
          {#if nameError}<span class="err">{nameError}</span>{/if}
        </label>
        <h2>{t('pe.settings')} <span class="mono muted small">{s.type}</span></h2>
        {#each [...(ty?.keys ?? []), ...s.fields.map((f) => f.key).filter((k) => !ty?.keys.includes(k))] as k (k)}
          {@const v = fieldValue(s.name, k)}
          {@const kind = fieldKind(s.type, k)}
          {@const plain = plainString(v)}
          {@const bad = problem?.step === s.name && (problem.key === k || problem.message.includes(`\`${k}\``))}
          <label class="field" class:bad>
            <span class="mono">{k}</span>
            {#if k === 'send'}
              <select
                class="select mono"
                value={plain ?? ''}
                onchange={(e) => {
                  const x = (e.currentTarget as HTMLSelectElement).value;
                  setField(s.name, k, x ? tomlString(x) : '');
                }}
              >
                <option value="">{t('pe.unset')}</option>
                <option value="copy">copy</option>
                <option value="distribute">distribute</option>
              </select>
            {:else if kind === 'bool'}
              <select
                class="select"
                value={v.trim()}
                onchange={(e) => setField(s.name, k, (e.currentTarget as HTMLSelectElement).value)}
              >
                <option value="">{t('pe.unset')}</option>
                <option value="true">{t('pe.yes')}</option>
                <option value="false">{t('pe.no')}</option>
              </select>
            {:else if kind === 'int'}
              <input
                class="input mono"
                type="number"
                min="0"
                value={v.trim()}
                onchange={(e) => setField(s.name, k, (e.currentTarget as HTMLInputElement).value)}
              />
            {:else if kind === 'text' && (plain !== null || !v.trim())}
              <input
                class="input"
                value={plain ?? ''}
                onchange={(e) => {
                  const x = (e.currentTarget as HTMLInputElement).value;
                  setField(s.name, k, x ? tomlString(x) : '');
                }}
              />
            {:else}
              <textarea
                class="input mono raw"
                rows="3"
                spellcheck="false"
                placeholder={EXAMPLES[k] ?? ''}
                value={v}
                onchange={(e) => setField(s.name, k, (e.currentTarget as HTMLTextAreaElement).value)}
              ></textarea>
            {/if}
          </label>
        {/each}
      {:else if selectedHop && sel?.kind === 'hop'}
        {@const i = sel.index}
        <div class="insp-head">
          <span class="kind">{t('pe.hop')}</span>
          <button class="icon" title={t('pe.delete')} aria-label={t('pe.delete')} onclick={deleteSelection}>
            <Trash2 size={16} strokeWidth={1.5} />
          </button>
        </div>
        <p class="hop-ends">{selectedHop.from} → {selectedHop.to}</p>
        <label class="field">
          <span>{t('pe.route')}</span>
          <select
            class="select"
            value={selectedHop.when}
            onchange={(e) => setRoute(i, (e.currentTarget as HTMLSelectElement).value as When)}
          >
            {#each ROUTES as r (r)}
              <option value={r}>{t(`pe.route.${r}`)}</option>
            {/each}
          </select>
        </label>
      {:else}
        <div class="insp-head"><span class="kind">{t('pe.pipeline')}</span></div>
        <label class="field">
          <span>{t('pe.name')}</span>
          <input class="input" bind:value={p.name} placeholder={t('pe.untitled')} />
        </label>
        <label class="field">
          <span>{t('pe.description')}</span>
          <textarea
            class="input"
            rows="2"
            value={p.description ?? ''}
            onchange={(e) => (p.description = (e.currentTarget as HTMLTextAreaElement).value || null)}
          ></textarea>
        </label>
        <h2>{t('pe.params')}</h2>
        {#each p.parameters as param, i (i)}
          <div class="param">
            <input
              class="input mono"
              aria-label={t('pe.param.name')}
              placeholder={t('pe.param.name')}
              value={param[0]}
              onchange={(e) => (p.parameters[i] = [(e.currentTarget as HTMLInputElement).value, param[1]])}
            />
            <input
              class="input"
              aria-label={t('pe.param.value')}
              placeholder={t('pe.param.value')}
              value={param[1]}
              onchange={(e) => (p.parameters[i] = [param[0], (e.currentTarget as HTMLInputElement).value])}
            />
            <button
              class="icon"
              aria-label={t('pe.param.remove', { name: param[0] })}
              onclick={() => (p.parameters = p.parameters.filter((_, j) => j !== i))}
            >
              <X size={16} strokeWidth={1.5} />
            </button>
          </div>
        {/each}
        <button class="link" onclick={() => (p.parameters = [...p.parameters, ['', '']])}>
          <Plus size={14} strokeWidth={1.5} />{t('pe.param.add')}
        </button>
        {#if answer && !problem}
          <p class="muted small run">{t('pe.run', { file: fileName(p) })}</p>
        {/if}
      {/if}

      {#if notes.length}
        <section class="notes">
          <h2>{t('pe.notes')}</h2>
          <ul>
            {#each notes as n, i (i)}<li>{n}</li>{/each}
          </ul>
        </section>
      {/if}
    </aside>
  </div>
</section>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    gap: 16px;
    height: calc(100vh - 56px - 64px);
    min-height: 560px;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }

  .title {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 12px;
  }

  h1 {
    font-size: 24px;
    font-weight: 600;
    line-height: 1.3;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .status {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 10px;
    border-radius: 999px;
    font-size: 12px;
    color: var(--text-2);
    background: var(--raised);
  }
  .status[data-state='ok'] {
    color: var(--positive);
  }
  .status[data-state='bad'] {
    color: var(--negative);
    background: var(--negative-soft);
  }

  .actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .btn[disabled] {
    opacity: 0.5;
    cursor: default;
  }
  .btn[aria-pressed='true'] {
    background: var(--raised);
    border-color: var(--accent);
  }

  .banner {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 10px 16px;
    border: 0;
    border-radius: var(--r-card);
    background: var(--negative-soft);
    color: var(--negative);
    text-align: left;
    font-size: 13px;
    cursor: pointer;
  }
  .banner span,
  .banner p {
    color: var(--text);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .banner :global(svg) {
    flex: none;
    margin-top: 3px;
  }

  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 208px minmax(0, 1fr) 320px;
    gap: 16px;
  }

  .palette,
  .inspector {
    overflow: auto;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
    padding: 16px;
  }

  .palette h2,
  .inspector h2 {
    font-size: 13px;
    font-weight: 600;
    margin: 16px 0 8px;
  }

  .palette .hint {
    font-size: 12px;
    color: var(--muted);
  }

  .palette ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
  }

  .palette button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-control);
    background: none;
    color: var(--text);
    text-align: left;
    cursor: pointer;
    font-size: 13px;
    transition: background-color var(--fast) var(--ease);
  }
  .palette button:hover {
    background: var(--raised);
  }
  .palette button :global(svg) {
    flex: none;
    color: var(--muted);
  }
  .palette button[data-role='input'] :global(svg),
  .palette button[data-role='output'] :global(svg) {
    color: var(--accent);
  }

  .stage {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  /* The canvas: a ruled sheet, steps as cards on it. */
  .canvas {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background-color: var(--bg);
    background-image: radial-gradient(var(--line-strong) 1px, transparent 1px);
    background-size: 16px 16px;
    touch-action: none;
  }

  .plane {
    position: relative;
  }

  .edges {
    position: absolute;
    inset: 0;
    overflow: visible;
  }

  .edges marker path {
    fill: var(--text-2);
  }

  .edge .line,
  .line.pending {
    fill: none;
    stroke: var(--text-2);
    stroke-width: 1.5;
    pointer-events: none;
  }
  .line.pending {
    stroke-dasharray: 4 4;
    stroke: var(--accent);
  }
  .edge .hit {
    fill: none;
    stroke: transparent;
    stroke-width: 14;
    cursor: pointer;
  }
  .edge[data-when='false'] .line {
    stroke-dasharray: 6 4;
  }
  .edge[data-when='error'] .line {
    stroke: var(--negative);
    stroke-dasharray: 2 4;
  }
  .edge.selected .line {
    stroke: var(--accent);
    stroke-width: 2.5;
  }
  .edge.bad .line {
    stroke: var(--negative);
  }

  .route {
    position: absolute;
    transform: translate(-50%, -50%);
    height: 20px;
    padding: 0 8px;
    border-radius: 999px;
    border: 1px solid var(--line-strong);
    background: var(--card);
    color: var(--text-2);
    font-size: 11px;
    white-space: nowrap;
    cursor: pointer;
  }
  .route[data-when='error'] {
    color: var(--negative);
    border-color: var(--negative);
  }

  .node {
    position: absolute;
    width: 184px;
    height: 64px;
    padding: 10px 14px;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
    border-radius: var(--r-card);
    border: 1px solid var(--line-strong);
    background: var(--card);
    box-shadow: var(--shadow-sm);
    cursor: grab;
    user-select: none;
    transition: border-color var(--fast) var(--ease);
  }
  .node:active {
    cursor: grabbing;
  }
  /* Inputs and outputs carry the vermilion edge, like a stamp on the form. */
  .node[data-role='input'] {
    box-shadow: inset 3px 0 0 var(--accent);
  }
  .node[data-role='output'] {
    box-shadow: inset -3px 0 0 var(--accent);
  }
  .node.selected {
    border-color: var(--accent);
    outline: 2px solid var(--accent-soft);
  }
  .node.bad {
    border-color: var(--negative);
    background: color-mix(in srgb, var(--negative) 6%, var(--card));
  }

  .node-type {
    font-size: 11px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .node-name {
    font-size: 14px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .port {
    position: absolute;
    top: 50%;
    width: 12px;
    height: 12px;
    margin-top: -6px;
    border-radius: 50%;
    border: 2px solid var(--card);
    background: var(--text-2);
  }
  .port.in {
    left: -7px;
  }
  .port.out {
    right: -7px;
    cursor: crosshair;
    background: var(--accent);
  }
  .port.out:hover {
    transform: scale(1.3);
  }

  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    gap: 8px;
    padding: 32px;
    text-align: center;
    pointer-events: none;
  }
  .empty h2 {
    font-size: 20px;
    font-weight: 600;
  }
  .empty p {
    color: var(--text-2);
    max-width: 32rem;
  }

  .canvas-hint {
    font-size: 12px;
    color: var(--muted);
  }

  .toml {
    max-height: 40%;
    overflow: auto;
    margin: 0;
    padding: 16px;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
    font-size: 12px;
    line-height: 1.6;
  }

  .inspector {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .inspector h2 {
    margin: 8px 0 0;
    display: flex;
    gap: 8px;
    align-items: baseline;
  }

  .insp-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .kind {
    font-size: 15px;
    font-weight: 600;
  }

  .icon {
    display: inline-grid;
    place-items: center;
    width: 32px;
    height: 32px;
    flex: none;
    border: 0;
    border-radius: var(--r-control);
    background: none;
    color: var(--text-2);
    cursor: pointer;
  }
  .icon:hover {
    background: var(--raised);
    color: var(--negative);
  }

  .field {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--text-2);
  }
  .field.bad .input,
  .field.bad .select {
    border-color: var(--negative);
  }

  .input {
    width: 100%;
    min-width: 0;
    height: 36px;
    padding: 0 12px;
    border-radius: var(--r-control);
    border: 1px solid var(--line-strong);
    background: var(--card);
    color: var(--text);
  }
  textarea.input {
    height: auto;
    padding: 8px 12px;
    resize: vertical;
  }
  .raw {
    font-size: 12px;
  }
  .field .select {
    width: 100%;
    color: var(--text);
  }

  .err {
    color: var(--negative);
    font-size: 12px;
  }

  .param {
    display: grid;
    grid-template-columns: 1fr 1fr auto;
    gap: 4px;
  }

  .link {
    justify-self: start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    border: 0;
    padding: 0;
    background: none;
    color: var(--accent);
    font-size: 13px;
    cursor: pointer;
  }

  .hop-ends {
    font-size: 14px;
    overflow-wrap: anywhere;
  }

  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 12px;
    font-weight: 400;
  }
  .run {
    margin-top: 8px;
  }

  .notes ul {
    margin: 0;
    padding-left: 16px;
    font-size: 12px;
    color: var(--text-2);
  }
  .notes li + li {
    margin-top: 4px;
  }

  @media (max-width: 1100px) {
    .editor {
      height: auto;
    }
    .body {
      grid-template-columns: 1fr;
    }
    .canvas {
      height: 520px;
    }
  }
</style>
