<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import {
    FilePlus,
    FolderOpen,
    Download,
    Code,
    Trash2,
    Plus,
    X,
    TriangleAlert,
    CircleCheck,
    Play,
    TableProperties,
    RefreshCw,
    Database,
    History,
    RotateCcw,
    Square,
    FileDown,
    Undo2,
    Redo2,
    Network,
    CalendarClock,
    StepForward,
    Search,
    FlaskConical,
    ListFilter,
  } from '@lucide/svelte';
  import { i18n, stepSearchLabels } from './i18n.svelte';
  import { listenForDrops } from './drop';
  import { History as Changes } from './history';
  import { definitionDiff, type DiffLine } from './definitionDiff';
  import ColumnMap from './ColumnMap.svelte';
  import { hopNoteStyle } from './canvasNotes';
  import { lineage } from './lineage';
  import ExpressionMap from './ExpressionMap.svelte';
  import JoinLookupMap from './JoinLookupMap.svelte';
  import SortButton from './SortButton.svelte';
  import { emptyProfiles, runtimeParameters, type Profile, type NamedProfile } from './runtimeProfiles';
  import FilterRow from './FilterRow.svelte';
  import { ariaSort, filterRows, nextSort, sortRows, type SortState } from './table';
  import { TEMPLATE_IDS, template, type TemplateId } from './templates';
  import { ApiError } from './api';
  import {
    DB_KINDS,
    DB_LABEL,
    DB_PORT,
    DB_STEPS,
    EXAMPLES,
    NODE_H,
    NODE_W,
    ROUTES,
    compose,
    columnLineage,
    type ColumnLineageAnswer,
    connectionRef,
    connectionUrl,
    connections,
    emptyPipeline,
    kindOf,
    fieldKind,
    fileName,
    freeName,
    importHop,
    parseConnection,
    passwordParam,
    parseToml,
    placeMissing,
    plainString,
    previewStep,
    cacheInputs,
    previewCached,
    clearCachedInputs,
    startDebug,
    getDebug,
    resumeDebug,
    cancelDebug,
    removeStep,
    renameStep,
    arrange,
    COLUMN_STEPS,
    inputOf,
    pipelineOfRun,
    runAgain,
    resumeRun,
    runHistory,
    cancelRun,
    deleteSchedule,
    findFiles,
    listTests,
    runTest,
    matchesAll,
    shownUrl,
    openFile,
    forgetConnection,
    keepConnection,
    savedConnections,
    pipelineOfSchedule,
    saveSchedule,
    schedules as listSchedules,
    rejectedUrl,
    runsExportUrl,
    runStatus,
    startRun,
    stepTypes,
    testDb,
    tomlString,
    urlParam,
    type Answer,
    type Connection,
    type DbAnswer,
    type Kind,
    type Secrets,
    type Count,
    type PreviewAnswer,
    type CachedInputs,
    type DebugStatus,
    type RunAnswer,
    type RunEntry,
    type ConnectionLibrary,
    type FoundFile,
    type TestFile,
    type TestResult,
    type Schedule,
    type Timetable,
    type CatchUp,
    type RunList,
    type Pipeline,
    type CanvasNote,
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
  let sel = $state<{ kind: 'step'; name: string } | { kind: 'hop'; index: number } | { kind: 'conn' } | null>(null);
  let answer = $state<Answer | null>(null);
  let checking = $state(false);
  let notes = $state<string[]>([]);
  let noteQuery = $state('');
  let showToml = $state(false);
  let showDiff = $state(false);
  let diffBaseline = $state<string | null>(null);
  let diffResult = $state<DiffLine[] | null>(null);
  let diffSnapshot = $state('');
  let diffBusy = $state(false);
  let diffError = $state('');
  const diffStale = $derived(diffResult !== null && JSON.stringify(p) !== diffSnapshot);

  async function captureDefinition() {
    if (diffBusy) return;
    diffBusy = true;
    diffError = '';
    try {
      const result = await compose($state.snapshot(p));
      if (!result.toml) throw new Error(t('pe.diff.error'));
      diffBaseline = result.toml;
      diffResult = null;
      diffSnapshot = '';
    } catch (e) { diffError = failure(e); }
    finally { diffBusy = false; }
  }

  async function compareDefinition() {
    if (diffBusy || diffBaseline === null) return;
    diffBusy = true;
    diffError = '';
    const snapshot = $state.snapshot(p);
    try {
      const result = await compose(snapshot);
      if (!result.toml) throw new Error(t('pe.diff.error'));
      const lines = definitionDiff(diffBaseline, result.toml);
      if (lines === null) { diffResult = null; diffError = t('pe.diff.large'); return; }
      diffResult = lines;
      diffSnapshot = JSON.stringify(snapshot);
    } catch (e) { diffError = failure(e); }
    finally { diffBusy = false; }
  }
  let loadError = $state('');
  let nameError = $state('');
  // Rows through each step, from the last preview or run.
  let counts = $state<Record<string, Count>>({});
  let preview = $state<PreviewAnswer | null>(null);
  let previewFromCache = $state(false);
  let previewTab = $state(0);
  // Sorting and filtering of the preview rows; another step or tab starts over
  // (refreshing the same step keeps them).
  let pvSort: SortState = $state(null);
  let pvFiltering = $state(false);
  let pvFilters: string[] = $state([]);
  const pvKey = $derived(`${preview?.step ?? ''}\u0000${previewTab}`);
  $effect(() => {
    void pvKey;
    pvSort = null;
    pvFilters = [];
  });
  const pvFiltered = $derived(pvFilters.some((f) => f?.trim()));
  /** The preview rows with their position in the answer, sorted and filtered. */
  function viewRows(rows: string[][]): { n: number; row: string[] }[] {
    const cell = (r: { n: number; row: string[] }, c: number) => r.row[c] ?? '';
    const all = rows.map((row, i) => ({ n: i + 1, row }));
    return sortRows(filterRows(all, pvFilters, cell), pvSort, cell, i18n.locale);
  }
  let previewStale = $state(false);
  let previewing = $state<string | null>(null);
  let running = $state(false);
  let profileSteps = $state(false);
  let runMillis = $state(0);
  let showHistory = $state(false);
  let showSchedules = $state(false);
  let scheduleList = $state<Schedule[]>([]);
  /** The schedule form: a new one (id null) or a change to one. */
  let schForm = $state<{
    id: number | null;
    name: string;
    enabled: boolean;
    when: Timetable;
    catch_up: CatchUp;
    replace: boolean;
  } | null>(null);
  let schError = $state('');
  let runs = $state<RunEntry[]>([]);
  /** The run shown in the banner (or going). */
  let runId = $state<number | null>(null);
  let cancelling = $state(false);
  let runStore = $state<RunList['store']>(null);
  let runResult = $state<RunAnswer | null>(null);
  // Passwords typed for connections: kept in this page only, sent with previews and runs.
  let secrets = $state<Record<string, string>>({});
  let profile = $state<Profile>('default');
  let profileValues = $state(emptyProfiles());
  const profileNames: Profile[] = ['default', 'development', 'test', 'production'];
  function resetProfiles() { profile = 'default'; profileValues = emptyProfiles(); }
  function setProfileValue(name: string, value: string) {
    if (profile === 'default') return;
    const selected = profile as NamedProfile;
    profileValues = { ...profileValues, [selected]: { ...profileValues[selected], [name]: value } };
  }
  let draft = $state<Connection | null>(null);
  let draftFrom = $state<string | null>(null);
  let draftPassword = $state('');
  /** Connections saved for other pipelines; null: not available. */
  let library = $state<ConnectionLibrary | null>(null);
  /** Save the connection being edited for other pipelines. */
  let draftShare = $state(false);
  /** Keep its password in the computer's credential store. */
  let draftKeep = $state(false);
  let draftUsesPassword = $state(false);
  let connError = $state('');
  let dbTest = $state<DbAnswer | null>(null);
  let testing = $state(false);
  // Tables of each connection URL used by a step (`${DWH_URL}` → names).
  let tables = $state<Record<string, string[]>>({});
  let fileInput: HTMLInputElement;
  let canvas: HTMLDivElement;

  const layout = $derived(placeMissing(p));
  const typeOf = $derived(new Map(types.map((x) => [x.type, x])));
  const roleOf = (ty: string): Role => typeOf.get(ty)?.role ?? 'transform';
  const kind = $derived(kindOf(p));
  const isWf = $derived(kind === 'workflow');
  /** The route a new hop gets. */
  const firstRoute = $derived<When>(isWf ? 'success' : 'rows');
  // Workflows: how each action went in the last run.
  const actionResults = $derived(new Map((runResult?.actions ?? []).filter((a) => a.depth === 0).map((a) => [a.name, a])));
  const selectedStep = $derived.by(() => {
    const s = sel;
    return s?.kind === 'step' ? (p.steps.find((x) => x.name === s.name) ?? null) : null;
  });
  const selectedHop = $derived(sel?.kind === 'hop' ? p.hops[sel.index] ?? null : null);
  const problem = $derived(answer?.problem ?? null);
  /** The step a run or a preview stopped at. */
  const stoppedAt = $derived(runResult?.problem?.step ?? preview?.problem?.step ?? null);
  const size = $derived.by(() => {
    const base = Object.values(layout).reduce(
      ([w, h], [x, y]) => [Math.max(w, x + NODE_W + 160), Math.max(h, y + NODE_H + 160)],
      [960, 560],
    );
    return (p.canvas_notes ?? []).reduce<[number, number]>(
      ([w, h], note) => [Math.max(w, (note.x ?? 0) + (note.width ?? 220) + 160), Math.max(h, (note.y ?? 0) + (note.height ?? 120) + 160)],
      base,
    );
  });

  onMount(() => {
    loadLibrary();
    stepTypes()
      .then((x) => (types = x))
      .catch(() => (loadError = t('error.server')));
    const stop = listenForDrops(open, () => {});
    const key = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (target.closest('input, textarea, select')) return;
      const mod = e.ctrlKey || e.metaKey;
      if (mod && !e.altKey && (e.key === 'z' || e.key === 'Z' || e.key === 'y')) {
        e.preventDefault();
        if (e.key === 'y' || e.shiftKey) redo();
        else undo();
      } else if ((e.key === 'Delete' || e.key === 'Backspace') && sel) {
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
  let shape = '';
  $effect(() => {
    const snapshot = JSON.stringify(p);
    changes.record(snapshot, moving || movingNote ? `move ${drags}` : undefined);
    canUndo = changes.canUndo;
    canRedo = changes.canRedo;
    // Counts and rows no longer match once a step or hop changes (moving a step does not count).
    const next = JSON.stringify({ ...p, layout: {}, canvas_notes: [], setting_notes: [], source_comments: [] });
    if (next !== shape) {
      if (shape) {
        counts = {};
        runResult = null;
        if (preview) previewStale = true;
      }
      shape = next;
    }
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

  // --- Undo -----------------------------------------------------------------

  const changes = new Changes();
  /** Counts drags, so the moves of one drag are undone together. */
  let drags = 0;
  let canUndo = $state(false);
  let canRedo = $state(false);

  function restore(s: string | null) {
    if (s === null) return;
    p = JSON.parse(s);
    if (sel?.kind === 'step' && !p.steps.some((x) => x.name === (sel as { name: string }).name)) sel = null;
    if (sel?.kind === 'hop' && sel.index >= p.hops.length) sel = null;
    nameError = '';
    canUndo = changes.canUndo;
    canRedo = changes.canRedo;
  }
  const undo = () => restore(changes.undo());
  const redo = () => restore(changes.redo());

  function label(ty: string): string {
    // Workflow actions that share a name with a step (join) have their own.
    if (isWf && i18n.has(`act.${ty}`)) return t(`act.${ty}`);
    return i18n.has(`st.${ty}`) ? t(`st.${ty}`) : ty;
  }

  // --- Steps and hops -----------------------------------------------------

  function addStep(ty: string) {
    const name = freeName(p, label(ty));
    const after = selectedStep;
    const next: Pipeline = { ...p, steps: [...p.steps, { name, type: ty, fields: [] }], layout: { ...layout } };
    if (after && roleOf(after.type) !== 'output' && roleOf(ty) !== 'input') {
      next.hops = [...p.hops, { from: after.name, to: name, when: firstRoute }];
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
    if (sel?.kind === 'conn') return;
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

  function setFields(step: string, values: Record<string, string>) {
    update({ ...p, steps: p.steps.map((s) => {
      if (s.name !== step) return s;
      const fields = s.fields.filter((f) => !(f.key in values));
      for (const [key, value] of Object.entries(values)) if (value.trim()) fields.push({ key, value });
      return { ...s, fields };
    }) });
  }

  function fieldValue(step: string, key: string): string {
    return p.steps.find((s) => s.name === step)?.fields.find((f) => f.key === key)?.value ?? '';
  }

  function setRoute(index: number, when: When) {
    update({ ...p, hops: p.hops.map((h, i) => (i === index ? { ...h, when } : h)) });
  }

  function setSettingNote(step: string, key: string, text: string) {
    const remaining = (p.setting_notes ?? []).filter((note) => note.step !== step || note.key !== key);
    update({ ...p, setting_notes: text ? [...remaining, { step, key, text }] : remaining });
  }

  function settingNote(step: string, key: string): string {
    return (p.setting_notes ?? []).find((note) => note.step === step && note.key === key)?.text ?? '';
  }

  function focusSettingNote(step: string, key: string) {
    sel = { kind: 'step', name: step };
    requestAnimationFrame(() => {
      const panel = document.querySelector<HTMLElement>('.inspector');
      const detail = [...(panel?.querySelectorAll<HTMLDetailsElement>('.setting-note') ?? [])].find((d) => d.dataset.settingKey === key);
      if (!detail) return;
      detail.open = true;
      const target = detail.querySelector<HTMLTextAreaElement>('textarea');
      target?.scrollIntoView({ block: 'nearest' });
      target?.focus();
    });
  }

  function focusStepDescription(step: string) {
    sel = { kind: 'step', name: step };
    requestAnimationFrame(() => {
      const target = document.querySelector<HTMLTextAreaElement>('.inspector .step-description textarea');
      target?.scrollIntoView({ block: 'nearest' });
      target?.focus();
    });
  }

  function setNote(index: number, values: Partial<CanvasNote>) {
    update({ ...p, canvas_notes: (p.canvas_notes ?? []).map((note, i) => i === index ? { ...note, ...values } : note) });
  }

  function addNote() {
    const note: CanvasNote = { text: '', x: canvas.scrollLeft + 40, y: canvas.scrollTop + 40, width: 240, height: 140 };
    const index = (p.canvas_notes ?? []).length;
    update({ ...p, canvas_notes: [...(p.canvas_notes ?? []), note] });
    requestAnimationFrame(() => focusNote(index));
  }

  function focusNote(index: number) {
    const target = canvas.querySelector<HTMLTextAreaElement>(`[data-note-index="${index}"] textarea`);
    target?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    target?.focus();
  }

  function deleteNote(index: number) {
    update({ ...p, canvas_notes: (p.canvas_notes ?? []).filter((_, i) => i !== index) });
  }

  let movingNote: { index: number; x: number; y: number; width: number; height: number; startX: number; startY: number; resize: boolean } | null = null;

  function noteDown(e: PointerEvent, index: number, resize: boolean) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const note = p.canvas_notes?.[index];
    if (!note) return;
    movingNote = { index, x: note.x ?? 40, y: note.y ?? 40, width: note.width ?? 220, height: note.height ?? 120, startX: e.clientX, startY: e.clientY, resize };
    drags++;
    window.addEventListener('pointermove', moveNote);
    window.addEventListener('pointerup', stopNote);
    window.addEventListener('pointercancel', stopNote);
  }

  function moveNote(e: PointerEvent) {
    if (!movingNote) return;
    const { index, x, y, width, height, startX, startY, resize } = movingNote;
    const dx = Math.round(e.clientX - startX), dy = Math.round(e.clientY - startY);
    setNote(index, resize ? { width: Math.max(120, width + dx), height: Math.max(80, height + dy) } : { x: Math.max(0, x + dx), y: Math.max(0, y + dy) });
  }

  function stopNote() {
    window.removeEventListener('pointermove', moveNote);
    window.removeEventListener('pointerup', stopNote);
    window.removeEventListener('pointercancel', stopNote);
    movingNote = null;
  }

  function noteKey(e: KeyboardEvent, index: number, resize: boolean) {
    const note = p.canvas_notes?.[index];
    if (!note || !['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return;
    e.preventDefault();
    e.stopPropagation();
    const amount = e.shiftKey ? 1 : 8;
    const dx = e.key === 'ArrowLeft' ? -amount : e.key === 'ArrowRight' ? amount : 0;
    const dy = e.key === 'ArrowUp' ? -amount : e.key === 'ArrowDown' ? amount : 0;
    setNote(index, resize ? { width: Math.max(120, (note.width ?? 220) + dx), height: Math.max(80, (note.height ?? 120) + dy) } : { x: Math.max(0, (note.x ?? 40) + dx), y: Math.max(0, (note.y ?? 40) + dy) });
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
    drags++;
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
        update({ ...p, hops: [...p.hops, { from, to, when: firstRoute }] });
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
      const a = /\.(hpl|hwf)$/i.test(f.name) ? await importHop(f) : await parseToml(await f.text());
      if (!a.pipeline) {
        loadError = a.problem?.message ?? 'error';
        return;
      }
      p = a.pipeline;
      resetProfiles();
      notes = a.notes ?? [];
      answer = a;
      sel = null;
    } catch (e) {
      loadError = e instanceof ApiError && e.offline ? t('error.server') : String(e);
    }
  }

  let newMenu = $state(false);
  /** Filters the step palette. */
  let paletteQuery = $state('');

  /** Starts from a template, after asking when the editor has steps. */
  function startFrom(id: TemplateId) {
    newMenu = false;
    if (p.steps.length && !confirm(t('pe.newConfirm'))) return;
    p = template(id, t);
      resetProfiles();
    preview = null;
    runResult = null;
    counts = {};
    notes = [];
    answer = null;
    sel = null;
  }

  // --- Finding pipelines in the folder -----------------------------------

  let showFind = $state(false);
  let findQuery = $state('');
  let found = $state<{ folder: string; files: FoundFile[]; more: boolean } | null>(null);
  let findError = $state('');
  let findTimer: ReturnType<typeof setTimeout> | undefined;

  function search(now = false) {
    clearTimeout(findTimer);
    const q = findQuery;
    findTimer = setTimeout(
      async () => {
        try {
          const a = await findFiles(q);
          if (q === findQuery) {
            found = a;
            findError = '';
          }
        } catch (e) {
          findError = failure(e);
        }
      },
      now ? 0 : 200,
    );
  }

  async function openFound(f: FoundFile) {
    if (p.steps.length && !confirm(t('pe.newConfirm'))) return;
    try {
      const a = await openFile(f.path);
      if (!a.pipeline) {
        loadError = a.problem?.message ?? 'error';
        return;
      }
      p = a.pipeline;
      resetProfiles();
      notes = a.notes ?? [];
      answer = a;
      sel = null;
      preview = null;
      runResult = null;
      counts = {};
    } catch (e) {
      findError = failure(e);
    }
  }

  // --- Pipeline unit tests ------------------------------------------------

  let showTests = $state(false);
  let tests = $state<{ folder: string; tests: TestFile[] } | null>(null);
  let testResults = $state<Record<string, TestResult | 'running'>>({});
  let testsError = $state('');

  async function loadTests() {
    try {
      tests = await listTests();
      testsError = '';
    } catch (e) {
      testsError = failure(e);
    }
  }

  async function runOneTest(path: string) {
    testResults = { ...testResults, [path]: 'running' };
    try {
      const r = await runTest(path, secretList());
      testResults = { ...testResults, [path]: r };
      testsError = '';
    } catch (e) {
      testResults = Object.fromEntries(Object.entries(testResults).filter(([k]) => k !== path));
      testsError = failure(e);
    }
  }

  async function runAllTests() {
    for (const tf of tests?.tests ?? []) if (!tf.problem) await runOneTest(tf.path);
  }

  const testsDone = $derived(Object.values(testResults).filter((r): r is TestResult => r !== 'running'));
  const testsRunning = $derived(Object.values(testResults).includes('running'));

  function openTested(tf: TestFile) {
    if (tf.pipeline_path) openFound({ path: tf.pipeline_path } as FoundFile);
  }

  function startNew(kind: Kind) {
    newMenu = false;
    if (p.steps.length && !confirm(t('pe.newConfirm'))) return;
    p = emptyPipeline(kind);
      resetProfiles();
    preview = null;
    runResult = null;
    counts = {};
    notes = [];
    answer = null;
    sel = null;
  }

  function download() {
    if (!answer) return;
    if ((p.source_comments ?? []).some(comment => !comment.generated_header) && !confirm(t('pe.xmlCommentSave'))) return;
    const blob = new Blob([answer.toml], { type: 'application/toml' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = fileName(p);
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }

  // --- Preview and run ----------------------------------------------------

  function failure(e: unknown): string {
    return e instanceof ApiError && e.offline ? t('error.server') : String(e);
  }

  let previewRequest = 0;
  async function showPreview(step: string) {
    if (caching || cachedPreviewing || debugActive || debugBusy) return;
    const request = ++previewRequest;
    const snapshot = $state.snapshot(p);
    const original = JSON.stringify(snapshot);
    previewing = step;
    loadError = '';
    try {
      const a = await previewStep(snapshot, step, runtimeSecrets());
      // A slow request must never replace a newer preview, or present rows
      // from an older pipeline as current.
      if (request !== previewRequest || original !== JSON.stringify($state.snapshot(p))) return;
      if (preview?.step !== step) previewTab = 0;
      preview = a;
      previewFromCache = false;
      previewStale = false;
      previewTab = Math.min(previewTab, Math.max(0, a.routes.length - 1));
      if (!a.problem) counts = { ...counts, ...Object.fromEntries(a.counts.map((c) => [c.step, c])) };
    } catch (e) {
      if (request === previewRequest && original === JSON.stringify($state.snapshot(p))) loadError = failure(e);
    } finally {
      if (request === previewRequest) previewing = null;
    }
  }

  let cachedInputs = $state<(CachedInputs & { step: string }) | null>(null);
  let cachedTarget = $state('');
  let caching = $state(false);
  let cachedPreviewing = $state(false);
  let debugCondition = $state('');
  let debugStep = $state('');
  let debugOriginal = $state('');
  let debugId = $state<number | null>(null);
  let debugInfo = $state<DebugStatus | null>(null);
  let debugActive = $state(false);
  let debugBusy = $state(false);
  let debugControlVersion = 0;
  let disposed = false;
  onDestroy(() => {
    stopNote();
    disposed = true;
    if (debugActive && debugId !== null) void cancelDebug(debugId).catch(() => {});
  });

  async function pollDebug(id: number, original: string) {
    try {
      while (!disposed && debugId === id) {
        if (debugBusy) { await new Promise((resolve) => setTimeout(resolve, 50)); continue; }
        const version = debugControlVersion;
        const status = await getDebug(id);
        if (disposed || debugId !== id) return;
        if (debugBusy || version !== debugControlVersion) continue;
        debugInfo = status;
        if (status.state === 'finished' || status.state === 'failed' || status.state === 'cancelled') {
          debugActive = false;
          if (status.answer) {
            if (preview?.step !== debugStep) previewTab = 0;
            preview = status.answer;
            previewFromCache = true;
            previewStale = original !== JSON.stringify($state.snapshot(p));
            previewTab = Math.min(previewTab, Math.max(0, status.answer.routes.length - 1));
            counts = Object.fromEntries(status.answer.counts.map((c) => [c.step, c]));
          }
          return;
        }
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    } catch (e) {
      if (!disposed && debugId === id) {
        void cancelDebug(id).catch(() => {});
        debugActive = false;
        loadError = failure(e);
      }
    }
  }

  async function beginDebug(step: string) {
    if (!cachedInputs || cachedInputs.step !== step || !debugCondition.trim()) return;
    const snapshot = $state.snapshot(p);
    const original = JSON.stringify(snapshot);
    debugBusy = true;
    loadError = '';
    try {
      const started = await startDebug(snapshot, step, cachedInputs.cache_id, debugCondition, runtimeSecrets());
      if (disposed) { void cancelDebug(started.id).catch(() => {}); return; }
      debugStep = step;
      debugOriginal = original;
      debugId = started.id;
      debugInfo = null;
      debugActive = true;
      void pollDebug(started.id, original);
    } catch (e) { loadError = failure(e); }
    finally { debugBusy = false; }
  }
  async function continueDebug() {
    if (debugId === null) return;
    debugControlVersion++;
    debugBusy = true;
    const previousHits = debugInfo?.hits;
    try {
      await resumeDebug(debugId);
      if (debugInfo?.state === 'paused' && debugInfo.hits === previousHits) debugInfo = { ...debugInfo, state: 'running', row: null };
    } catch (e) { loadError = failure(e); }
    finally { debugBusy = false; }
  }
  async function stopDebug() {
    if (debugId === null) return;
    debugControlVersion++;
    debugBusy = true;
    try { await cancelDebug(debugId); } catch (e) { loadError = failure(e); }
    finally { debugBusy = false; }
  }

  async function prepareCachedInputs(step: string) {
    const snapshot = $state.snapshot(p);
    const original = JSON.stringify(snapshot);
    caching = true;
    loadError = '';
    try {
      const cache = await cacheInputs(snapshot, step, runtimeSecrets());
      if (original !== JSON.stringify($state.snapshot(p))) {
        cachedInputs = null;
        loadError = t('pe.cache.changed');
        return;
      }
      cachedInputs = { ...cache, step };
      cachedTarget = step;
    } catch (e) {
      loadError = failure(e);
    } finally {
      caching = false;
    }
  }

  async function showCachedPreview(step: string, requestedTarget?: string) {
    if (!cachedInputs || cachedInputs.step !== step) return;
    const snapshot = $state.snapshot(p);
    const original = JSON.stringify(snapshot);
    const target = requestedTarget ?? (cachedTarget || step);
    previewing = target;
    cachedPreviewing = true;
    loadError = '';
    try {
      const a = await previewCached(snapshot, step, cachedInputs.cache_id, runtimeSecrets(), target);
      if (original !== JSON.stringify($state.snapshot(p))) return;
      if (preview?.step !== target) previewTab = 0;
      preview = a;
      previewFromCache = true;
      previewStale = false;
      previewTab = Math.min(previewTab, Math.max(0, a.routes.length - 1));
      counts = Object.fromEntries(a.counts.map((c) => [c.step, c]));
    } catch (e) {
      if (original === JSON.stringify($state.snapshot(p))) loadError = failure(e);
    } finally {
      cachedPreviewing = false;
      previewing = null;
    }
  }

  async function forgetCachedInputs() {
    caching = true;
    try {
      await clearCachedInputs();
      cachedInputs = null;
    } catch (e) {
      loadError = failure(e);
    } finally {
      caching = false;
    }
  }

  let traceColumnName = $state('');
  let tracingColumn = $state(false);
  let columnTrace = $state<{ step: string; column: string; signature: string; answer: ColumnLineageAnswer } | null>(null);

  async function traceColumn(step: string) {
    const snapshot = $state.snapshot(p);
    const signature = JSON.stringify(snapshot);
    const column = traceColumnName;
    tracingColumn = true;
    try {
      const answer = await columnLineage(snapshot, step, column);
      columnTrace = { step, column, signature, answer };
    } catch (e) { loadError = failure(e); }
    finally { tracingColumn = false; }
  }

  // Columns coming into a step, for the column table (read with a preview of the step before it).
  let incoming = $state<Record<string, { name: string; type: string }[]>>({});
  let incomingError = $state<Record<string, string>>({});
  let readingColumns = $state<string | null>(null);

  async function readColumns(step: string) {
    const from = inputOf(p, step);
    if (!from) return;
    readingColumns = step;
    try {
      const a = await previewStep($state.snapshot(p), from, runtimeSecrets());
      const r = a.routes.find((x) => x.to === step) ?? a.routes[0];
      if (a.problem || !r) incomingError = { ...incomingError, [step]: a.problem?.message ?? t('pe.preview.none') };
      else {
        incoming = { ...incoming, [step]: r.columns };
        const { [step]: _, ...rest } = incomingError;
        incomingError = rest;
      }
    } catch (e) {
      incomingError = { ...incomingError, [step]: failure(e) };
    } finally {
      readingColumns = null;
    }
  }

  async function runNow() {
    if (!confirm(t('pe.runConfirm'))) return;
    await follow(() => startRun($state.snapshot(p), runtimeSecrets(), profileSteps));
  }

  /** Runs a past run's pipeline again, after opening it in the editor. */
  async function again(e: RunEntry) {
    try {
      const old = await pipelineOfRun(e.id);
      const same = JSON.stringify({ ...old, layout: {}, canvas_notes: [], setting_notes: [], source_comments: [] }) === JSON.stringify({ ...$state.snapshot(p), layout: {}, canvas_notes: [], setting_notes: [], source_comments: [] });
      if (!same && !confirm(t('pe.history.replace', { name: e.name || t('pe.untitled') }))) return;
      if (!same) {
        p = old;
      resetProfiles();
        sel = null;
        preview = null;
      }
      if (!confirm(t('pe.runConfirm'))) return;
      await follow(() => runAgain(e.id, secretList()));
    } catch (err) {
      loadError = failure(err);
    }
  }

  /** The top-level action a workflow run failed at, if any. */
  function failedAction(a: RunAnswer | null | undefined): string | null {
    return [...(a?.actions ?? [])].reverse().find((x) => !x.ok && x.depth === 0)?.name ?? null;
  }

  /** Runs a failed workflow again from the action that failed. */
  async function resume(id: number) {
    if (!confirm(t('pe.resumeConfirm'))) return;
    await follow(() => resumeRun(id, secretList()));
  }

  async function openRun(e: RunEntry) {
    try {
      const old = await pipelineOfRun(e.id);
      if (p.steps.length && !confirm(t('pe.history.replace', { name: e.name || t('pe.untitled') }))) return;
      p = old;
      resetProfiles();
      sel = null;
      preview = null;
    } catch (err) {
      loadError = failure(err);
    }
  }

  async function loadSchedules() {
    try {
      scheduleList = await listSchedules();
      schError = '';
    } catch (e) {
      schError = failure(e);
    }
  }

  function newSchedule() {
    schError = '';
    schForm = {
      id: null,
      name: p.name || t(isWf ? 'pe.untitledWf' : 'pe.untitled'),
      enabled: true,
      when: { every: 'day', time: '07:00' },
      catch_up: 'once',
      replace: true,
    };
  }

  function editSchedule(x: Schedule) {
    schError = '';
    schForm = {
      id: x.id,
      name: x.name,
      enabled: x.enabled,
      when: structuredClone($state.snapshot(x.when)),
      catch_up: x.catch_up,
      replace: false,
    };
  }

  /** Switches the form to another kind of timetable, keeping the time. */
  function setEvery(every: Timetable['every']) {
    if (!schForm) return;
    const time = 'time' in schForm.when ? schForm.when.time : '07:00';
    schForm.when =
      every === 'minutes'
        ? { every, minutes: 60 }
        : every === 'day'
          ? { every, time }
          : every === 'week'
            ? { every, days: [1, 2, 3, 4, 5], time }
            : { every, day: 1, time };
  }

  async function submitSchedule() {
    if (!schForm) return;
    const f = $state.snapshot(schForm);
    try {
      await saveSchedule({
        id: f.id ?? undefined,
        name: f.name,
        enabled: f.enabled,
        when: f.when,
        catch_up: f.catch_up,
        pipeline: f.id === null || f.replace ? $state.snapshot(p) : undefined,
      });
      schForm = null;
      await loadSchedules();
    } catch (e) {
      schError = failure(e);
    }
  }

  async function toggleSchedule(x: Schedule, enabled: boolean) {
    try {
      await saveSchedule({ id: x.id, name: x.name, enabled, when: $state.snapshot(x.when), catch_up: x.catch_up });
      await loadSchedules();
    } catch (e) {
      schError = failure(e);
    }
  }

  async function removeSchedule(x: Schedule) {
    if (!confirm(t('sch.deleteConfirm', { name: x.name }))) return;
    try {
      await deleteSchedule(x.id);
      if (schForm?.id === x.id) schForm = null;
      await loadSchedules();
    } catch (e) {
      schError = failure(e);
    }
  }

  async function openSchedule(x: Schedule) {
    try {
      const old = await pipelineOfSchedule(x.id);
      if (p.steps.length && !confirm(t('pe.history.replace', { name: x.pipeline || t('pe.untitled') }))) return;
      p = old;
      resetProfiles();
      sel = null;
      preview = null;
    } catch (e) {
      schError = failure(e);
    }
  }

  /** Short weekday names, Monday first, in the page's language. */
  const weekdays = $derived(
    [1, 2, 3, 4, 5, 6, 7].map((d) => new Date(2024, 0, d).toLocaleDateString(i18n.locale, { weekday: 'short' })),
  );

  function nextAt(ms: number): string {
    return new Date(ms).toLocaleString(i18n.locale, {
      weekday: 'short',
      month: 'numeric',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  }

  function describe(w: Timetable): string {
    switch (w.every) {
      case 'minutes':
        return t('sch.desc.minutes', { n: i18n.number(w.minutes) });
      case 'day':
        return t('sch.desc.day', { time: w.time });
      case 'week':
        return t('sch.desc.week', { days: w.days.map((d) => weekdays[d - 1]).join(' '), time: w.time });
      case 'month':
        return t('sch.desc.month', { day: i18n.number(w.day), time: w.time });
    }
  }

  async function loadRuns() {
    try {
      const l = await runHistory();
      runs = l.runs;
      runStore = l.store;
    } catch (e) {
      loadError = failure(e);
    }
  }

  /** Rows per second through each step while a run goes. */
  let rates = $state<Record<string, number>>({});

  /** The rows a step has taken (an input: sent). */
  function rowsOf(c: Count): number {
    const s = p.steps.find((x) => x.name === c.step);
    return s && roleOf(s.type) === 'input' ? c.rows_out : c.rows_in;
  }

  async function follow(begin: () => Promise<{ id: number }>) {
    running = true;
    runResult = null;
    counts = {};
    loadError = '';
    runMillis = 0;
    try {
      const { id } = await begin();
      runId = id;
      cancelling = false;
      if (showHistory) loadRuns();
      rates = {};
      let last: { millis: number; rows: Record<string, number> } | null = null;
      // Counts so far, until the run ends.
      for (;;) {
        await new Promise((ok) => setTimeout(ok, 250));
        const st = await runStatus(id);
        runMillis = st.millis;
        counts = Object.fromEntries(st.counts.map((c) => [c.step, c]));
        // Rows per second for each step, smoothed over about a second.
        const rows = Object.fromEntries(st.counts.map((c) => [c.step, rowsOf(c)]));
        if (last && st.millis > last.millis) {
          const next: Record<string, number> = {};
          for (const [step, n] of Object.entries(rows)) {
            const now = ((n - (last.rows[step] ?? 0)) * 1000) / (st.millis - last.millis);
            next[step] = rates[step] === undefined ? now : rates[step] * 0.6 + now * 0.4;
          }
          rates = next;
        }
        last = { millis: st.millis, rows };
        if (st.answer) {
          runResult = st.answer;
          const at = st.answer.problem?.step;
          if (at && p.steps.some((s) => s.name === at)) sel = { kind: 'step', name: at };
          break;
        }
      }
    } catch (e) {
      loadError = failure(e);
    } finally {
      running = false;
      if (showHistory) loadRuns();
    }
  }

  function when(ms: number): string {
    return new Date(ms).toLocaleString(i18n.locale, {
      month: 'numeric',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    });
  }

  function typeName(ty: string): string {
    const base = ty.split('(')[0];
    return i18n.has(`type.${base}`) ? t(`type.${base}`) : ty;
  }

  function routeLabel(r: PreviewAnswer['routes'][number], step: string): string {
    if (!r.to) {
      const s = p.steps.find((x) => x.name === step);
      return s && roleOf(s.type) === 'output' ? t('pe.preview.writes') : t(`pe.route.${r.when}`);
    }
    return `${t(`pe.route.${r.when}`)} → ${r.to}`;
  }

  const seconds = (ms: number) => (ms / 1000).toFixed(ms < 10000 ? 2 : 1);

  // --- Database connections ----------------------------------------------

  const conns = $derived(connections(p));
  const secretList = (): Secrets => Object.entries(secrets).filter(([, v]) => v !== '');
  const runtimeSecrets = (): Secrets => runtimeParameters(secretList(), profile, profileValues, p.parameters);
  let previousRuntime = '';
  $effect(() => {
    const current = JSON.stringify(runtimeSecrets());
    if (previousRuntime && previousRuntime !== current) {
      // Rows and cached inputs belong to the values used to obtain them.
      previewRequest++;
      previewing = null;
      if (preview) previewStale = true;
      counts = {};
      cachedInputs = null;
      incoming = {};
      incomingError = {};
    }
    previousRuntime = current;
  });

  async function loadLibrary() {
    try {
      library = await savedConnections();
    } catch {
      library = null;
    }
  }

  const savedOf = (name: string) => library?.connections.find((c) => c.name === name) ?? null;
  /** Saved connections this pipeline does not have yet. */
  const reusable = $derived(library?.connections.filter((c) => !p.parameters.some(([k]) => k === urlParam(c.name))) ?? []);

  function useSaved(name: string) {
    const c = savedOf(name);
    if (!c) return;
    update({ ...p, parameters: [...p.parameters, [urlParam(c.name), c.url]] });
    const parsed = parseConnection(urlParam(c.name), c.url);
    if (parsed) editConnection(parsed);
  }

  async function forgetSaved() {
    if (!draftFrom || !confirm(t('pe.db.forgetConfirm', { name: draftFrom }))) return;
    try {
      await forgetConnection(draftFrom);
      draftShare = false;
      draftKeep = false;
      await loadLibrary();
    } catch (e) {
      connError = failure(e);
    }
  }

  function editConnection(c: Connection | null) {
    let n = 1;
    while (!c && p.parameters.some(([k]) => k === urlParam(n === 1 ? 'DB' : `DB${n}`))) n++;
    draft = c ? { ...c } : { name: n === 1 ? 'DB' : `DB${n}`, kind: 'postgres', host: 'localhost', port: '', database: '', user: '', file: '' };
    draftFrom = c?.name ?? null;
    draftPassword = c ? (secrets[passwordParam(c.name)] ?? '') : '';
    const old = c ? (p.parameters.find(([k]) => k === urlParam(c.name))?.[1] ?? '') : '';
    draftUsesPassword = old.includes(`\${${passwordParam(c?.name ?? '')}}`);
    const saved = c ? savedOf(c.name) : null;
    draftShare = !!saved;
    draftKeep = !!saved?.password_kept;
    connError = '';
    dbTest = null;
    sel = { kind: 'conn' };
  }

  const draftUrl = $derived(draft ? connectionUrl(draft, draftUsesPassword || draftPassword !== '') : '');

  async function testConnection() {
    if (!draft) return;
    testing = true;
    connError = '';
    try {
      const list: Secrets = [...secretList().filter(([k]) => k !== passwordParam(draft!.name))];
      if (draftPassword) list.push([passwordParam(draft.name), draftPassword]);
      dbTest = await testDb(draftUrl, $state.snapshot(p.parameters), list);
    } catch (e) {
      connError = failure(e);
    } finally {
      testing = false;
    }
  }

  async function saveConnection() {
    if (!draft) return;
    const d = draft;
    const name = d.name.trim();
    connError = '';
    if (!/^[A-Za-z][A-Za-z0-9_]*$/.test(name)) {
      connError = t('pe.db.badName');
      return;
    }
    if (name !== draftFrom && p.parameters.some(([k]) => k === urlParam(name))) {
      connError = t('pe.duplicate', { name: urlParam(name) });
      return;
    }
    const url = connectionUrl({ ...d, name }, draftUsesPassword || draftPassword !== '' || (draftKeep && !!savedOf(name)?.password_kept));
    let params = p.parameters.filter(([k]) => k !== urlParam(name) && k !== urlParam(draftFrom ?? name));
    const at = p.parameters.findIndex(([k]) => k === urlParam(draftFrom ?? name));
    params.splice(at < 0 ? params.length : at, 0, [urlParam(name), url]);
    let steps = p.steps;
    if (draftFrom && draftFrom !== name) {
      const from = connectionRef(draftFrom);
      steps = p.steps.map((s) => ({
        ...s,
        fields: s.fields.map((f) => (f.key === 'url' && f.value.trim() === from ? { ...f, value: connectionRef(name) } : f)),
      }));
    }
    if (draftPassword) secrets = { ...secrets, [passwordParam(name)]: draftPassword };
    if (dbTest?.ok) tables = { ...tables, [`\${${urlParam(name)}}`]: dbTest.tables };
    update({ ...p, parameters: params, steps });
    draftFrom = name;
    draft = { ...d, name };
    if (!draftShare) return;
    const kept = savedOf(name)?.password_kept ?? false;
    const password = draftKeep ? (draftPassword || undefined) : kept ? '' : undefined;
    try {
      await keepConnection(name, url, password);
      await loadLibrary();
    } catch (e) {
      connError = failure(e);
    }
  }

  function deleteConnection() {
    if (!draftFrom) return;
    const k = urlParam(draftFrom);
    update({ ...p, parameters: p.parameters.filter(([n]) => n !== k) });
    draft = null;
    sel = null;
  }

  // Table names for the database step being edited.
  $effect(() => {
    const s = selectedStep;
    if (!s || !DB_STEPS.has(s.type)) return;
    const raw = s.fields.find((f) => f.key === 'url')?.value ?? '';
    const url = plainString(raw);
    if (!url || url in tables) return;
    tables = { ...tables, [url]: [] };
    testDb(url, $state.snapshot(p.parameters), secretList())
      .then((a) => (tables = { ...tables, [url]: a.ok ? a.tables : [] }))
      .catch(() => {});
  });

  const ROLES = $derived<Role[]>(isWf ? ['action'] : ['input', 'transform', 'output']);
</script>

<section class="editor" aria-label={t('nav.pipeline')}>
  <header class="toolbar">
    <div class="title">
      <h1>{p.name || t(isWf ? 'pe.untitledWf' : 'pe.untitled')}</h1>
      {#if p.steps.length}
        <span
          class="status"
          data-state={running ? 'running' : checking ? 'checking' : problem ? 'bad' : 'ok'}
          role="status"
        >
          {#if running}
            {t('pe.running')} <span class="mono">{seconds(runMillis)} s</span>
          {:else if checking}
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
      <button class="btn icon-only" title={t('pe.undo')} aria-label={t('pe.undo')} onclick={undo} disabled={!canUndo}>
        <Undo2 size={16} strokeWidth={1.5} />
      </button>
      <button class="btn icon-only" title={t('pe.redo')} aria-label={t('pe.redo')} onclick={redo} disabled={!canRedo}>
        <Redo2 size={16} strokeWidth={1.5} />
      </button>
      <button
        class="btn icon-only"
        title={t('pe.arrange')}
        aria-label={t('pe.arrange')}
        onclick={() => update({ ...p, layout: arrange(p) })}
        disabled={!p.steps.length}
      >
        <Network size={16} strokeWidth={1.5} />
      </button>
      <div class="menu-wrap">
        <button class="btn" aria-expanded={newMenu} onclick={() => (newMenu = !newMenu)}>
          <FilePlus size={16} strokeWidth={1.5} />{t('pe.new')}
        </button>
        {#if newMenu}
          <div class="menu" role="menu">
            <button role="menuitem" onclick={() => startNew('pipeline')}>
              <span>{t('pe.newPipeline')}</span><span class="muted small">{t('pe.newPipelineHint')}</span>
            </button>
            <button role="menuitem" onclick={() => startNew('workflow')}>
              <span>{t('pe.newWorkflow')}</span><span class="muted small">{t('pe.newWorkflowHint')}</span>
            </button>
            <p class="menu-head">{t('pe.templates')}</p>
            {#each TEMPLATE_IDS as id (id)}
              <button role="menuitem" onclick={() => startFrom(id)}>
                <span>{t(`tpl.${id}`)}</span><span class="muted small">{t(`tpl.${id}Hint`)}</span>
              </button>
            {/each}
          </div>
        {/if}
      </div>
      <button class="btn" onclick={() => fileInput.click()}>
        <FolderOpen size={16} strokeWidth={1.5} />{t('pe.open')}
      </button>
      <button
        class="btn"
        aria-pressed={showFind}
        onclick={() => {
          showFind = !showFind;
          if (showFind) search(true);
        }}
      >
        <Search size={16} strokeWidth={1.5} />{t('pe.find.button')}
      </button>
      <button
        class="btn"
        aria-pressed={showTests}
        onclick={() => {
          showTests = !showTests;
          if (showTests) loadTests();
        }}
      >
        <FlaskConical size={16} strokeWidth={1.5} />{t('pe.tests.button')}
      </button>
      <button class="btn" aria-pressed={showDiff} onclick={() => (showDiff = !showDiff)}>
        {t('pe.diff.button')}
      </button>
      <button class="btn" aria-pressed={showToml} onclick={() => (showToml = !showToml)} disabled={!answer}>
        <Code size={16} strokeWidth={1.5} />{t('pe.toml')}
      </button>
      <button
        class="btn"
        aria-pressed={showHistory}
        onclick={() => {
          showHistory = !showHistory;
          if (showHistory) loadRuns();
        }}
      >
        <History size={16} strokeWidth={1.5} />{t('pe.history.button')}
      </button>
      <button
        class="btn"
        aria-pressed={showSchedules}
        onclick={() => {
          showSchedules = !showSchedules;
          if (showSchedules) loadSchedules();
        }}
      >
        <CalendarClock size={16} strokeWidth={1.5} />{t('sch.button')}
      </button>
      {#if running && runId !== null}
        <button
          class="btn"
          onclick={async () => {
            cancelling = true;
            try {
              await cancelRun(runId!);
            } catch (e) {
              loadError = failure(e);
            }
          }}
          disabled={cancelling}
        >
          <Square size={16} strokeWidth={1.5} />{cancelling ? t('pe.cancelling') : t('pe.cancel')}
        </button>
      {:else}
        <button class="btn" onclick={runNow} disabled={!answer || !!problem || running || checking}>
          <Play size={16} strokeWidth={1.5} />{t('pe.runNow')}
        </button>
      {/if}
      {#if !isWf}
        <label class="profile-toggle" title={t('pe.profile.hint')}>
          <input type="checkbox" bind:checked={profileSteps} disabled={running} /> {t('pe.profile.enable')}
        </label>
      {/if}
      <button class="btn primary" onclick={download} disabled={!answer}>
        <Download size={16} strokeWidth={1.5} />{t('pe.save')}
      </button>
      <input
        bind:this={fileInput}
        class="visually-hidden"
        type="file"
        accept=".toml,.hpl,.hwf"
        onchange={(e) => {
          const f = (e.currentTarget as HTMLInputElement).files?.[0];
          if (f) open(f);
          (e.currentTarget as HTMLInputElement).value = '';
        }}
      />
    </div>
  </header>

  <details class="runtime-environments">
    <summary>{t('env.title')}: {t(`env.${profile}`)}</summary>
    <p>{t('env.scope')}</p>
    <p>{t('env.history')}</p>
    <label class="env-select">{t('env.title')}
      <select class="select" value={profile} disabled={running || !!previewing || debugActive || debugBusy || caching || cachedPreviewing} onchange={(e) => (profile = e.currentTarget.value as Profile)}>
        {#each profileNames as name}<option value={name}>{t(`env.${name}`)}</option>{/each}
      </select>
    </label>
    {#if profile !== 'default'}
      <h2>{t('env.overrides')}</h2>
      <p>{t('env.hint')}</p>
      {#if !p.parameters.some(([name]) => !!name)}<p>{t('env.empty')}</p>{/if}
      <div class="env-values">
        {#each p.parameters.filter(([name]) => !!name) as [name], index (index)}
          <label>{name}
            <input type="password" class="input mono" autocomplete="off" aria-label={t('env.value', { name })}
              value={profileValues[profile][name] ?? ''} disabled={running || !!previewing || debugActive || debugBusy || caching || cachedPreviewing}
              oninput={(e) => setProfileValue(name, e.currentTarget.value)} />
          </label>
        {/each}
      </div>
    {/if}
  </details>

  {#if loadError}
    <div class="banner bad" role="alert"><TriangleAlert size={16} strokeWidth={1.5} /><p class="mono">{loadError}</p></div>
  {/if}
  {#if debugActive && selectedStep?.name !== debugStep}
    <div class="banner neutral" role="status">
      <p>{t('pe.debug.running')}: {debugStep}</p>
      {#if p.steps.some((step) => step.name === debugStep)}
        <button class="btn" onclick={() => (sel = { kind: 'step', name: debugStep })}>{t('pe.debug.show')}</button>
      {/if}
      <button class="btn" onclick={stopDebug} disabled={debugBusy}>{t('pe.debug.cancel')}</button>
    </div>
  {/if}
  {#if runResult?.cancelled}
    <div class="banner neutral" role="status">
      <Square size={16} strokeWidth={1.5} />
      <p>{t(runResult.actions?.some((x) => x.ok && x.depth === 0) ? 'pe.runCancelledWf' : 'pe.runCancelled')}</p>
      <button class="icon" aria-label={t('pe.close')} title={t('pe.close')} onclick={() => (runResult = null)}>
        <X size={16} strokeWidth={1.5} />
      </button>
    </div>
  {:else if runResult?.problem}
    {@const rp = runResult.problem}
    <button
      type="button"
      class="banner bad"
      onclick={() => {
        if (rp.step) sel = { kind: 'step', name: rp.step };
        else if (rp.hop !== null) sel = { kind: 'hop', index: rp.hop };
      }}
    >
      <TriangleAlert size={16} strokeWidth={1.5} /><span><strong>{t('pe.runFailed')}</strong>
        <span class="mono">{rp.message}</span></span>
    </button>
    {@const from = failedAction(runResult)}
    <div class="retry">
      {#if from && runId !== null}
        {@const failedRun = runId}
        <button class="btn" onclick={() => resume(failedRun)} disabled={running}>
          <StepForward size={16} strokeWidth={1.5} />{t('pe.resume', { name: from })}
        </button>
      {/if}
      <button class="btn" onclick={runNow} disabled={!answer || !!problem || running}>
        <RotateCcw size={16} strokeWidth={1.5} />{t('pe.history.again')}
      </button>
      <span class="muted small">{from ? t('pe.resumeHint') : t('pe.history.againHint')}</span>
    </div>
    {#if !runResult.actions && runResult.state}
      <div class="run-state" data-state={runResult.state}>
        <p class="small">
          <strong>{t(runResult.state === 'partial' ? 'pe.state.partial' : 'pe.state.rolledBack')}</strong>
          {t(runResult.state === 'partial' ? 'pe.state.partialHint' : 'pe.state.rolledBackHint')}
        </p>
        {#if runResult.output_states?.length}
          <ul class="out-states">
            {#each runResult.output_states as o (o.name)}
              <li data-state={o.state}><span>{o.name}</span> <span class="small">{t(`pe.out.${o.state}`)}</span></li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}
  {:else if runResult}
    <div class="banner ok" role="status">
      <CircleCheck size={16} strokeWidth={1.5} />
      <div>
        {#if runResult.actions}
          <p>{t('pe.wf.done', { seconds: seconds(runResult.millis), n: i18n.number(runResult.actions.length) })}</p>
        {:else}
        <p>
          {t('pe.runDone', {
            seconds: seconds(runResult.millis),
            read: i18n.number(runResult.read),
            written: i18n.number(runResult.written),
          })}
          {#if runResult.rejected}<span class="neg">{t('pe.rejected', { n: i18n.number(runResult.rejected) })}</span>{/if}
        </p>
        {#if runResult.checkpoint_unsaved}<p class="neg small">{t('pe.state.checkpoint')}</p>{/if}
        {#if runResult.rejected_rows && runId !== null}
          <a class="download" href={rejectedUrl(runId)} download="rejected-{runId}.csv">
            <FileDown size={14} strokeWidth={1.5} />{t('pe.rejectedDownload')}
          </a>
        {/if}
        <ul class="outputs">
          {#each runResult.outputs as [name, where] (name)}
            <li><span>{name}</span> <span class="mono muted">{where}</span></li>
          {/each}
        </ul>
        {/if}
      </div>
      <button class="icon" aria-label={t('pe.close')} title={t('pe.close')} onclick={() => (runResult = null)}>
        <X size={16} strokeWidth={1.5} />
      </button>
    </div>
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
      <input
        class="input palette-q"
        type="search"
        bind:value={paletteQuery}
        placeholder={t('pe.paletteSearch')}
        aria-label={t('pe.paletteSearch')}
      />
      {#each ROLES as role (role)}
        {@const shown = types.filter(
          (x) => x.role === role && x.kind === kind && matchesAll(paletteQuery, x.type, ...stepSearchLabels(x.type, x.kind)),
        )}
        {#if shown.length}<h2>{t(`pe.role.${role}`)}</h2>{/if}
        <ul>
          {#each shown as ty (ty.type)}
            <li>
              <button type="button" onclick={() => addStep(ty.type)} data-role={role}>
                <Plus size={14} strokeWidth={1.5} />
                <span>{label(ty.type)}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/each}
      <section class="canvas-note-list" aria-label={t('pe.canvasNotes')}>
        <h2>{t('pe.canvasNotes')}</h2>
        <button type="button" class="note-add" onclick={addNote}><Plus size={14} /> {t('pe.addNote')}</button>
        {#if (p.canvas_notes ?? []).length || (p.setting_notes ?? []).length || p.steps.some((step) => step.fields.some((field) => field.key === 'note' && plainString(field.value)))}
          <input class="input palette-q" type="search" bind:value={noteQuery} placeholder={t('pe.searchNotes')} aria-label={t('pe.searchNotes')} />
          <ul>
            {#each p.canvas_notes ?? [] as note, i (i)}
              {#if matchesAll(noteQuery, note.text)}
                <li><button type="button" class="note-link" onclick={() => focusNote(i)}>{note.text.trim().split('\n')[0] || t('pe.emptyNote')}</button></li>
              {/if}
            {/each}
            {#each p.steps as step (step.name)}
              {@const description = plainString(step.fields.find((field) => field.key === 'note')?.value ?? '')}
              {#if description && matchesAll(noteQuery, step.name, description)}
                <li><button type="button" class="note-link" onclick={() => focusStepDescription(step.name)}>{step.name}: {description.trim().split('\n')[0]}</button></li>
              {/if}
            {/each}
            {#each p.setting_notes ?? [] as note (`${note.step}\0${note.key}`)}
              {#if p.steps.some((step) => step.name === note.step) && matchesAll(noteQuery, note.step, note.key, note.text)}
                <li><button type="button" class="note-link" onclick={() => focusSettingNote(note.step, note.key)}>{note.step} / {note.key}: {note.text.trim().split('\n')[0]}</button></li>
              {/if}
            {/each}
          </ul>
        {/if}
        {#if (p.source_comments ?? []).length}
          <details class="source-comments">
            <summary>{t('pe.xmlComments', { n: i18n.number((p.source_comments ?? []).length) })}</summary>
            {#each p.source_comments ?? [] as comment, i (i)}
              <div><span class="mono">{comment.parent}</span><pre>{comment.text}</pre></div>
            {/each}
          </details>
        {/if}
      </section>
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
            {#if h.when !== firstRoute && layout[h.from] && layout[h.to]}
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
          {#each p.canvas_notes ?? [] as note, i (i)}
            {@const noteStyle = hopNoteStyle(note)}
            <div class="canvas-note" data-note-index={i} style:left="{Math.max(0, note.x ?? 40)}px" style:top="{Math.max(0, note.y ?? 40)}px" style:width="{Math.max(120, note.width ?? 220)}px" style:height="{Math.max(80, note.height ?? 120)}px" style:background-color={noteStyle.background} style:border-color={noteStyle.border}>
              <div class="canvas-note-head">
                <button type="button" class="note-move" aria-label={t('pe.moveNote')} title={t('pe.moveNote')} onpointerdown={(e) => noteDown(e, i, false)} onkeydown={(e) => noteKey(e, i, false)}>⋮⋮</button>
                <span>{t('pe.canvasNote')}</span>
                <button type="button" class="note-delete" aria-label={t('pe.deleteNote')} title={t('pe.deleteNote')} onclick={() => deleteNote(i)}><X size={14} /></button>
              </div>
              <textarea aria-label={t('pe.noteText')} value={note.text} style:color={noteStyle.foreground} style:font-family={noteStyle.fontFamily} style:font-size={noteStyle.fontSize} style:font-weight={noteStyle.fontWeight} style:font-style={noteStyle.fontStyle} oninput={(e) => setNote(i, { text: e.currentTarget.value })}></textarea>
              <button type="button" class="note-resize" aria-label={t('pe.resizeNote')} title={t('pe.resizeNote')} onpointerdown={(e) => noteDown(e, i, true)} onkeydown={(e) => noteKey(e, i, true)}>◢</button>
            </div>
          {/each}
          {#each p.steps as s (s.name)}
            {@const role = roleOf(s.type)}
            {@const at = layout[s.name]}
            <div
              class="node"
              data-name={s.name}
              data-role={role}
              class:selected={sel?.kind === 'step' && sel.name === s.name}
              class:bad={problem?.step === s.name || stoppedAt === s.name}
              class:running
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
              {#if stoppedAt === s.name && !actionResults.get(s.name)}
                <span class="count mono neg" title={runResult?.problem?.message ?? preview?.problem?.message ?? ''}>
                  {t('pe.stoppedHere')}
                </span>
              {/if}
              {#if actionResults.get(s.name)}
                {@const ar = actionResults.get(s.name)!}
                <span class="count mono" class:neg={!ar.ok} title={ar.message}>
                  {ar.ok ? t('pe.wf.ok') : t('pe.wf.failed')} · {seconds(ar.millis)} s
                </span>
              {/if}
              {#if counts[s.name]}
                {@const c = counts[s.name]}
                <span class="count mono" title={t('pe.countTitle')}>
                  {#if role === 'input'}{i18n.number(c.rows_out)}{:else if role === 'output'}{i18n.number(
                      c.rows_in,
                    )}{:else}{i18n.number(c.rows_in)} → {i18n.number(c.rows_out)}{/if}
                  {#if c.processing_ns !== undefined}<span class="muted" title={t('pe.profile.hint')}> · {t('pe.profile.time', { seconds: (c.processing_ns / 1e9).toFixed(3) })}</span>{/if}
                  {#if c.to_false}<span class="muted">· {t('pe.count.false', { n: i18n.number(c.to_false) })}</span>{/if}
                  {#if c.rejected + c.to_error}<span class="neg">· {t('pe.count.error', { n: i18n.number(c.rejected + c.to_error) })}</span>{/if}
                  {#if running && rates[s.name] !== undefined}<span class="muted rate">· {t('pe.count.rate', {
                        n: i18n.number(Math.round(rates[s.name])),
                      })}</span>{/if}
                </span>
              {/if}
              {#if role !== 'input'}<span class="port in" aria-hidden="true"></span>{/if}
              {#if role !== 'output'}
                <span class="port out" aria-hidden="true" onpointerdown={(e) => portDown(e, s.name)}></span>
              {/if}
            </div>
          {/each}
        </div>
        {#if !p.steps.length && !(p.canvas_notes ?? []).length}
          <div class="empty">
            <h2>{isWf ? t('pe.empty.wfTitle') : t('pe.empty.title')}</h2>
            <p>{isWf ? t('pe.empty.wfBody') : t('pe.empty.body')}</p>
          </div>
        {/if}
      </div>
      {#if p.steps.length}<p class="canvas-hint">{t('pe.connectHint')}</p>{/if}
      {#if showFind}
        <section class="preview history find" aria-label={t('pe.find.title')}>
          <header>
            <h2>{t('pe.find.title')}</h2>
            <input
              class="input find-q"
              type="search"
              bind:value={findQuery}
              oninput={() => search()}
              placeholder={t('pe.find.placeholder')}
              aria-label={t('pe.find.placeholder')}
            />
            <span class="muted small mono" title={found?.folder ?? ''}>{found?.folder ?? ''}</span>
            <span class="spacer"></span>
            <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={() => (showFind = false)}>
              <X size={16} strokeWidth={1.5} />
            </button>
          </header>
          <div class="rows">
            {#if findError}<p class="note bad">{findError}</p>{/if}
            {#if found?.files.length}
              <table class="data">
                <thead>
                  <tr>
                    <th scope="col">{t('pe.find.name')}</th>
                    <th scope="col">{t('pe.find.steps')}</th>
                    <th scope="col">{t('pe.find.modified')}</th>
                    <th scope="col"></th>
                  </tr>
                </thead>
                <tbody>
                  {#each found.files as f (f.path)}
                    <tr>
                      <td class="what" title={f.description}>
                        {f.name}
                        <span class="muted small mono">{f.path}</span>
                        {#if f.problem}<span class="neg small mono">{f.problem}</span>{/if}
                      </td>
                      <td class="what">
                        <span class="muted small">{t(f.kind === 'workflow' ? 'pe.find.actionsN' : 'pe.find.stepsN', { n: i18n.number(f.steps.length) })}{f.format === 'hop' ? ` · ${t('pe.find.hop')}` : ''}</span>
                        <span class="small">{f.steps.join(' · ')}</span>
                      </td>
                      <td class="mono">{when(f.modified)}</td>
                      <td class="acts">
                        <button class="link" onclick={() => openFound(f)}>
                          <FolderOpen size={14} strokeWidth={1.5} />{t('pe.history.open')}
                        </button>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
              {#if found.more}<p class="note">{t('pe.find.more', { n: i18n.number(found.files.length) })}</p>{/if}
            {:else if found}
              <p class="note">{findQuery.trim() ? t('pe.find.none') : t('pe.find.empty')}</p>
            {/if}
          </div>
        </section>
      {/if}
      {#if showTests}
        <section class="preview history find tests" aria-label={t('pe.tests.title')}>
          <header>
            <h2>{t('pe.tests.title')}</h2>
            <span class="muted small mono" title={tests?.folder ?? ''}>{tests?.folder ?? ''}</span>
            {#if testsDone.length}
              <span class="small" class:neg={testsDone.some((r) => !r.ok)}>
                {t('pe.tests.summary', {
                  ok: i18n.number(testsDone.filter((r) => r.ok).length),
                  bad: i18n.number(testsDone.filter((r) => !r.ok).length),
                })}
              </span>
            {/if}
            <span class="spacer"></span>
            <button class="btn" onclick={runAllTests} disabled={testsRunning || !tests?.tests.some((x) => !x.problem)}>
              <Play size={16} strokeWidth={1.5} />{t('pe.tests.runAll')}
            </button>
            <button class="icon" title={t('pe.tests.reload')} aria-label={t('pe.tests.reload')} onclick={loadTests}>
              <RefreshCw size={16} strokeWidth={1.5} />
            </button>
            <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={() => (showTests = false)}>
              <X size={16} strokeWidth={1.5} />
            </button>
          </header>
          <div class="rows">
            {#if testsError}<p class="note bad">{testsError}</p>{/if}
            {#if tests?.tests.length}
              <table class="data">
                <thead>
                  <tr>
                    <th scope="col">{t('pe.tests.name')}</th>
                    <th scope="col">{t('pe.tests.pipeline')}</th>
                    <th scope="col">{t('pe.tests.result')}</th>
                    <th scope="col"></th>
                  </tr>
                </thead>
                <tbody>
                  {#each tests.tests as tf (tf.path)}
                    {@const r = testResults[tf.path]}
                    <tr>
                      <td class="what">
                        {tf.name}
                        <span class="muted small mono">{tf.path}</span>
                        {#if tf.problem}<span class="neg small mono">{tf.problem}</span>{/if}
                      </td>
                      <td class="what">
                        {#if tf.pipeline_path}
                          <button class="link" onclick={() => openTested(tf)}>
                            <FolderOpen size={14} strokeWidth={1.5} /><span class="mono">{tf.pipeline}</span>
                          </button>
                        {:else}<span class="mono">{tf.pipeline}</span>{/if}
                      </td>
                      <td class="what">
                        {#if r === 'running'}
                          <span class="muted">{t('pe.tests.running')}</span>
                        {:else if r?.ok}
                          <span class="pos test-mark"><CircleCheck size={14} strokeWidth={1.5} />{t('pe.tests.passed')}</span>
                          <span class="muted small mono">{t('pe.tests.ms', { n: i18n.number(r.elapsed_ms) })}</span>
                        {:else if r}
                          <span class="neg test-mark"><TriangleAlert size={14} strokeWidth={1.5} />{t('pe.tests.failed', { n: i18n.number(r.failures.length) })}</span>
                          <ul class="failures">
                            {#each r.failures as f, i (i)}<li class="small mono">{f}</li>{/each}
                          </ul>
                          <span class="muted small mono">{t('pe.tests.ms', { n: i18n.number(r.elapsed_ms) })}</span>
                        {/if}
                      </td>
                      <td class="acts">
                        <button class="link" onclick={() => runOneTest(tf.path)} disabled={!!tf.problem || r === 'running'}>
                          <Play size={14} strokeWidth={1.5} />{t('pe.tests.run')}
                        </button>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else if tests}
              <p class="note">{t('pe.tests.empty')}</p>
            {/if}
          </div>
        </section>
      {/if}
      {#if showSchedules}
        <section class="preview history schedules" aria-label={t('sch.title')}>
          <header>
            <h2>{t('sch.title')}</h2>
            <span class="muted small">{t('sch.hint')}</span>
            <span class="spacer"></span>
            {#if !schForm}
              <button class="link" onclick={newSchedule} disabled={!answer || !!problem}>
                <Plus size={14} strokeWidth={1.5} />{t('sch.add')}
              </button>
            {/if}
            <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={() => (showSchedules = false)}>
              <X size={16} strokeWidth={1.5} />
            </button>
          </header>
          <div class="rows">
            {#if schError}<p class="note bad">{schError}</p>{/if}
            {#if schForm}
              {@const f = schForm}
              <form
                class="sch-form"
                onsubmit={(e) => {
                  e.preventDefault();
                  submitSchedule();
                }}
              >
                <label class="field">
                  <span>{t('sch.name')}</span>
                  <input class="input" bind:value={f.name} required />
                </label>
                <label class="field">
                  <span>{t('sch.every')}</span>
                  <select
                    class="select"
                    value={f.when.every}
                    onchange={(e) => setEvery((e.currentTarget as HTMLSelectElement).value as Timetable['every'])}
                  >
                    <option value="minutes">{t('sch.kind.minutes')}</option>
                    <option value="day">{t('sch.kind.day')}</option>
                    <option value="week">{t('sch.kind.week')}</option>
                    <option value="month">{t('sch.kind.month')}</option>
                  </select>
                </label>
                {#if f.when.every === 'minutes'}
                  <label class="field">
                    <span>{t('sch.minutes')}</span>
                    <input class="input mono" type="number" min="5" max="1440" bind:value={f.when.minutes} required />
                  </label>
                {:else}
                  {#if f.when.every === 'week'}
                    {@const w = f.when}
                    <fieldset class="field days">
                      <legend>{t('sch.days')}</legend>
                      {#each weekdays as name, i (i)}
                        <label class="day">
                          <input
                            type="checkbox"
                            checked={w.days.includes(i + 1)}
                            onchange={(e) => {
                              const on = (e.currentTarget as HTMLInputElement).checked;
                              w.days = on ? [...w.days, i + 1].sort() : w.days.filter((d) => d !== i + 1);
                            }}
                          />{name}
                        </label>
                      {/each}
                    </fieldset>
                  {:else if f.when.every === 'month'}
                    <label class="field">
                      <span>{t('sch.day')}</span>
                      <input class="input mono" type="number" min="1" max="31" bind:value={f.when.day} required />
                    </label>
                  {/if}
                  <label class="field">
                    <span>{t('sch.time')}</span>
                    <input class="input mono" type="time" bind:value={f.when.time} required />
                  </label>
                {/if}
                <label class="field">
                  <span>{t('sch.catchUp')}</span>
                  <select class="select" bind:value={f.catch_up}>
                    <option value="once">{t('sch.catchUp.once')}</option>
                    <option value="skip">{t('sch.catchUp.skip')}</option>
                  </select>
                </label>
                {#if f.id !== null}
                  <label class="check">
                    <input type="checkbox" bind:checked={f.replace} disabled={!answer || !!problem} />{t('sch.replace')}
                  </label>
                {:else}
                  <p class="muted small">{t('sch.what', { name: p.name || t(isWf ? 'pe.untitledWf' : 'pe.untitled') })}</p>
                {/if}
                <div class="sch-acts">
                  <button class="btn" type="button" onclick={() => (schForm = null)}>{t('sch.cancel')}</button>
                  <button class="btn" type="submit"><CalendarClock size={16} strokeWidth={1.5} />{t('sch.save')}</button>
                </div>
              </form>
            {/if}
            {#if scheduleList.length}
              <table class="data">
                <thead>
                  <tr>
                    <th scope="col">{t('sch.on')}</th>
                    <th scope="col">{t('sch.name')}</th>
                    <th scope="col">{t('sch.every')}</th>
                    <th scope="col">{t('sch.next')}</th>
                    <th scope="col"></th>
                  </tr>
                </thead>
                <tbody>
                  {#each scheduleList as x (x.id)}
                    <tr>
                      <td>
                        <input
                          type="checkbox"
                          checked={x.enabled}
                          aria-label={t('sch.onFor', { name: x.name })}
                          onchange={(e) => toggleSchedule(x, (e.currentTarget as HTMLInputElement).checked)}
                        />
                      </td>
                      <td class="what">
                        {x.name}
                        <span class="muted small">{x.pipeline || t(x.kind === 'workflow' ? 'pe.untitledWf' : 'pe.untitled')}</span>
                        {#if x.needs_env.length}
                          <span class="caution small">{t('sch.needsEnv', { names: x.needs_env.join(', ') })}</span>
                        {/if}
                        {#if x.missed}
                          <span class="caution small missed">
                            {t('sch.missed', { n: i18n.number(x.missed.count), from: when(x.missed.first_at), to: when(x.missed.last_at) })}
                            {x.missed.run ? t('sch.caughtUp', { id: x.missed.run }) : t('sch.notCaughtUp')}
                          </span>
                        {/if}
                      </td>
                      <td>{describe(x.when)}</td>
                      <td class="mono">{x.enabled && x.next_at ? nextAt(x.next_at) : t('sch.off')}</td>
                      <td class="acts">
                        <button class="link" onclick={() => openSchedule(x)}>{t('pe.history.open')}</button>
                        <button class="link" onclick={() => editSchedule(x)}>{t('sch.edit')}</button>
                        <button class="link" onclick={() => removeSchedule(x)}>
                          <Trash2 size={14} strokeWidth={1.5} />{t('sch.delete')}
                        </button>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else if !schForm && !schError}
              <p class="note">{t('sch.empty')}</p>
            {/if}
          </div>
        </section>
      {/if}
      {#if showHistory}
        <section class="preview history" aria-label={t('pe.history.title')}>
          <header>
            <h2>{t('pe.history.title')}</h2>
            <span class="muted small" title={runStore?.path ?? ''}>
              {#if !runStore}{t('pe.history.hint')}{:else if runStore.keep_days}{t('pe.history.kept', {
                  days: i18n.number(runStore.keep_days),
                  path: runStore.path,
                })}{:else}{t('pe.history.keptAll', { path: runStore.path })}{/if}
            </span>
            <span class="spacer"></span>
            {#if runs.length}
              <a class="link" href={runsExportUrl('csv')} download title={t('pe.history.exportHint')}>
                <FileDown size={14} strokeWidth={1.5} />{t('pe.history.exportCsv')}
              </a>
              <a class="link" href={runsExportUrl('json')} download title={t('pe.history.exportHint')}>
                <FileDown size={14} strokeWidth={1.5} />JSON
              </a>
            {/if}
            <button class="icon" title={t('pe.preview.refresh')} aria-label={t('pe.preview.refresh')} onclick={loadRuns}>
              <RefreshCw size={16} strokeWidth={1.5} />
            </button>
            <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={() => (showHistory = false)}>
              <X size={16} strokeWidth={1.5} />
            </button>
          </header>
          <div class="rows">
            {#if runs.length}
              <table class="data">
                <thead>
                  <tr>
                    <th scope="col">{t('pe.history.state')}</th>
                    <th scope="col">{t('pe.history.started')}</th>
                    <th scope="col">{t('pe.history.pipeline')}</th>
                    <th scope="col" class="num">{t('pe.history.read')}</th>
                    <th scope="col" class="num">{t('pe.history.written')}</th>
                    <th scope="col" class="num">{t('pe.history.rejected')}</th>
                    <th scope="col" class="num">{t('pe.history.time')}</th>
                    <th scope="col"></th>
                  </tr>
                </thead>
                <tbody>
                  {#each runs as e (e.id)}
                    <tr>
                      <td>
                        <span class="state" data-state={!e.done ? 'running' : e.ok ? 'ok' : e.state === 'cancelled' ? 'cancelled' : 'bad'}>
                          {#if !e.done}{t('pe.running')}{:else if e.ok}<CircleCheck size={14} strokeWidth={1.5} />{t(
                              'pe.history.ok',
                            )}{:else if e.state === 'cancelled'}<Square size={14} strokeWidth={1.5} />{t('pe.state.cancelled')}{:else if e.state === 'partial'}<TriangleAlert
                              size={14}
                              strokeWidth={1.5}
                            />{t('pe.state.partial')}{:else if e.state === 'rolled-back'}<TriangleAlert size={14} strokeWidth={1.5} />{t(
                              'pe.state.rolledBack',
                            )}{:else}<TriangleAlert size={14} strokeWidth={1.5} />{t('pe.history.failed')}{/if}
                        </span>
                        {#if e.recovered_by}<span class="muted small recovered">{t('pe.state.recovered', { id: e.recovered_by })}</span>{/if}
                      </td>
                      <td class="mono">{when(e.started_at)}</td>
                      <td class="what" title={e.problem?.message ?? ''}>
                        {e.name || t(e.kind === 'workflow' ? 'pe.untitledWf' : 'pe.untitled')}
                        <span class="muted small mono" title={e.version}>{t('pe.history.version', { v: e.version.slice(0, 7) })}</span>
                        {#if e.again_of}<span class="muted small">{t('pe.history.againOf', { id: e.again_of })}</span>{/if}
                        {#if e.trigger}<span class="muted small">{t('pe.history.scheduled', { name: e.trigger })}</span>{/if}
                        {#if e.problem}<span class="neg small mono">{e.problem.message}</span>{/if}
                        {#if e.state === 'partial' && e.output_states.length}
                          <span class="small out-line">
                            {#each e.output_states as o, i (o.name)}{i ? ' · ' : ''}{o.name}: <span data-state={o.state}>{t(`pe.out.${o.state}`)}</span>{/each}
                          </span>
                        {/if}
                      </td>
                      <td class="num mono">{e.done && e.ok ? i18n.number(e.read) : ''}</td>
                      <td class="num mono">{e.done && e.ok ? i18n.number(e.written) : ''}</td>
                      <td class="num mono" class:neg={e.rejected > 0}>{e.done && e.rejected ? i18n.number(e.rejected) : ''}</td>
                      <td class="num mono">{seconds(e.millis)} s</td>
                      <td class="acts">
                        <button class="link" onclick={() => openRun(e)}>{t('pe.history.open')}</button>
                        {#if e.rejected > 0}
                          <a class="link" href={rejectedUrl(e.id)} download="rejected-{e.id}.csv" title={t('pe.rejectedDownload')}>
                            <FileDown size={14} strokeWidth={1.5} />{t('pe.history.rejectedFile')}
                          </a>
                        {/if}
                        <button class="link" onclick={() => again(e)} disabled={running || !e.done}>
                          <RotateCcw size={14} strokeWidth={1.5} />{t('pe.history.again')}
                        </button>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else}
              <p class="note">{t('pe.history.empty')}</p>
            {/if}
          </div>
        </section>
      {/if}
      {#if preview}
        {@const pv = preview}
        {@const r = pv.routes[previewTab]}
        <section class="preview" aria-label={t('pe.preview.title', { name: pv.step })}>
          <header>
            <h2>{t('pe.preview.title', { name: pv.step })}</h2>
            {#if previewFromCache}<span class="muted small">{t('pe.cache.using')}</span>{/if}
            {#if previewStale}<span class="stale">{t('pe.preview.stale')}</span>{/if}
            <span class="spacer"></span>
            {#if pvFiltered}
              <button class="btn ghost sm" onclick={() => (pvFilters = [])}>
                <X size={14} strokeWidth={1.5} />{t('tbl.clear')}
              </button>
            {/if}
            <button
              class="btn sm"
              class:secondary={pvFiltering}
              aria-pressed={pvFiltering}
              title={t('tbl.note')}
              onclick={() => (pvFiltering = !pvFiltering)}
            >
              <ListFilter size={14} strokeWidth={1.5} />{t('tbl.filter')}
            </button>
            <button
              class="icon"
              title={t('pe.preview.refresh')}
              aria-label={t('pe.preview.refresh')}
              disabled={!!previewing || (previewFromCache && !cachedInputs)}
              onclick={() => previewFromCache && cachedInputs ? showCachedPreview(cachedInputs.step, pv.step) : showPreview(pv.step)}
            >
              <RefreshCw size={16} strokeWidth={1.5} />
            </button>
            <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={() => (preview = null)}>
              <X size={16} strokeWidth={1.5} />
            </button>
          </header>
          {#if pv.blocked}
            <p class="note">{t('pe.preview.blocked')}</p>
          {:else if pv.problem}
            <p class="note bad mono">{pv.problem.message}</p>
          {:else}
            {#if pv.routes.length > 1}
              <div class="tabs" role="tablist">
                {#each pv.routes as rr, i (i)}
                  <button
                    role="tab"
                    aria-selected={i === previewTab}
                    data-when={rr.when}
                    onclick={() => (previewTab = i)}
                  >
                    {routeLabel(rr, pv.step)} <span class="mono">{i18n.number(rr.total)}</span>
                  </button>
                {/each}
              </div>
            {/if}
            {#if r}
              {@const shown = viewRows(r.rows)}
              <div class="rows">
                {#if r.columns.length}
                  <table class="data">
                    <thead>
                      <tr>
                        <th class="ln mono" scope="col">#</th>
                        {#each r.columns as c, i (i)}
                          <th scope="col" aria-sort={ariaSort(pvSort, i)}>
                            <SortButton
                              name={c.name}
                              type={typeName(c.type)}
                              col={i}
                              sort={pvSort}
                              onsort={(k) => (pvSort = nextSort(pvSort, k))}
                            />
                          </th>
                        {/each}
                      </tr>
                      {#if pvFiltering}
                        <FilterRow names={r.columns.map((c) => c.name)} bind:filters={pvFilters} top={44} />
                      {/if}
                    </thead>
                    <tbody>
                      {#each shown as { n, row } (n)}
                        <tr>
                          <td class="ln mono">{n}</td>
                          {#each row as v, j (j)}<td class:null={v === ''}>{v}</td>{/each}
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                {/if}
                {#if !r.rows.length}<p class="note">{t('pe.preview.none')}</p>
                {:else if pvFiltered && !shown.length}<p class="note">{t('tbl.none')}</p>{/if}
              </div>
              <p class="foot">
                {#if pv.routes.length === 1}{routeLabel(r, pv.step)} ·
                {/if}{t('pe.preview.shown', { shown: i18n.number(r.rows.length), total: i18n.number(r.total) })}{#if pvFiltered}
                  · {t('tbl.matched', { shown: i18n.number(shown.length), total: i18n.number(r.rows.length) })}{/if}
                · {seconds(pv.millis)} s · <span title={t('pe.baseDirTitle')}>{t('pe.baseDir', { dir: pv.base_dir })}</span>
              </p>
            {/if}
          {/if}
        </section>
      {/if}
      {#if showDiff}
        <section class="definition-diff" aria-label={t('pe.diff.button')}>
          <h2>{t('pe.diff.button')}</h2>
          <p>{t('pe.diff.hint')}</p>
          <div class="diff-actions">
            <button class="btn" onclick={captureDefinition} disabled={diffBusy}>{t('pe.diff.capture')}</button>
            <button class="btn" onclick={compareDefinition} disabled={diffBusy || diffBaseline === null}>{t('pe.diff.compare')}</button>
          </div>
          {#if diffBaseline !== null}<p role="status">{t('pe.diff.captured')}</p>{/if}
          {#if diffError}<p role="alert">{diffError}</p>{/if}
          {#if diffStale}<p role="status">{t('pe.diff.stale')}</p>{/if}
          {#if diffResult !== null}
            {#if diffResult.every(line => line.kind === 'same')}
              <p>{t('pe.diff.same')}</p>
            {:else}
              <pre class="diff-lines mono" aria-label={t('pe.diff.button')}>{#each diffResult as line}<span class:added={line.kind === 'added'} class:removed={line.kind === 'removed'}>{line.kind === 'added' ? '+' : line.kind === 'removed' ? '−' : ' '} {line.text}
</span>{/each}</pre>
            {/if}
          {/if}
        </section>
      {/if}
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
        {#if !isWf}
          {@const flow = lineage(p, s.name)}
          <details class="lineage">
            <summary>{t('pe.lineage.title')}</summary>
            <p class="muted small">{t('pe.lineage.hint')}</p>
            {#each [{ title: t('pe.lineage.upstream'), hops: flow.upstream }, { title: t('pe.lineage.downstream'), hops: flow.downstream }] as group}
              <h3>{group.title}</h3>
              {#if group.hops.length}
                <ul>
                  {#each group.hops as hop, i (i)}
                    <li><button onclick={() => sel = { kind: 'step', name: hop.from }}>{hop.from}</button> → <button onclick={() => sel = { kind: 'step', name: hop.to }}>{hop.to}</button> <span class="muted">({t(`pe.route.${hop.when}`)})</span></li>
                  {/each}
                </ul>
              {:else}
                <p class="muted small">{t('pe.lineage.empty')}</p>
              {/if}
            {/each}
            <h3>{t('pe.columnLineage.title')}</h3>
            <p class="muted small">{t('pe.columnLineage.hint')}</p>
            <div class="column-trace-controls">
              <input aria-label={t('pe.columnLineage.column')} placeholder={t('pe.columnLineage.column')} bind:value={traceColumnName} />
              <button class="btn" onclick={() => traceColumn(s.name)} disabled={!traceColumnName || tracingColumn}>{t('pe.columnLineage.trace')}</button>
            </div>
            {#if columnTrace?.step === s.name && columnTrace.column === traceColumnName}
              {#if columnTrace.signature !== JSON.stringify(p)}
                <p class="muted small">{t('pe.columnLineage.stale')}</p>
              {:else if columnTrace.answer.error}
                <p class="muted small">{columnTrace.answer.error}</p>
              {:else}
                {#if columnTrace.answer.truncated}<p class="muted small">{t('pe.columnLineage.truncated')}</p>{/if}
                <ul class="column-trace-results">
                  {#each columnTrace.answer.nodes as node (JSON.stringify([node.step, node.column]))}
                    <li>
                      <button onclick={() => sel = { kind: 'step', name: node.step }}>{node.step}</button> · <strong>{node.column}</strong>
                      <span class="muted">— {t(`pe.columnLineage.${node.status}`)}</span>
                      {#if node.dependencies.length}
                        <div class="muted small">{t('pe.columnLineage.depends')}: {node.dependencies.map((d) => `${d.step} · ${d.column}`).join(', ')}</div>
                      {/if}
                    </li>
                  {/each}
                </ul>
              {/if}
            {/if}
          </details>
          <button class="btn preview-btn" onclick={() => showPreview(s.name)} disabled={!!previewing || caching || debugActive || debugBusy || running}>
            <TableProperties size={16} strokeWidth={1.5} />{previewing === s.name
              ? t('pe.preview.loading')
              : t('pe.preview.button')}
          </button>
          <p class="muted small">{t('pe.preview.hint')}</p>
          {#if inputOf(p, s.name)}
            <section class="cache-controls" aria-label={t('pe.cache.title')}>
              <h3>{t('pe.cache.title')}</h3>
              <p class="muted small">{t('pe.cache.hint')}</p>
              <button class="btn" onclick={() => prepareCachedInputs(s.name)} disabled={caching || !!previewing || debugActive || debugBusy || running}>
                {caching ? t('pe.cache.working') : t('pe.cache.prepare')}
              </button>
              {#if cachedInputs?.step === s.name}
                <p class="muted small">{cachedInputs.inputs.map((input) => `${input.from}: ${input.rows}`).join(', ')}</p>
                <label class="field">
                  <span>{t('pe.cache.target')}</span>
                  <select class="input" bind:value={cachedTarget} disabled={caching || !!previewing || debugActive || debugBusy || running}>
                    <option value={s.name}>{s.name}</option>
                    {#each p.steps.filter((candidate) => candidate.name !== s.name && lineage(p, s.name).downstream.some((hop) => hop.to === candidate.name)) as candidate}
                      <option value={candidate.name}>{candidate.name}</option>
                    {/each}
                  </select>
                </label>
                <p class="muted small">{t('pe.cache.targetHint')}</p>
                <button class="btn" onclick={() => showCachedPreview(s.name)} disabled={caching || !!previewing || debugActive || debugBusy || running}>
                  {t('pe.cache.replay')}
                </button>
                <button class="btn" onclick={forgetCachedInputs} disabled={caching || !!previewing || debugActive || debugBusy || running}>
                  {t('pe.cache.clear')}
                </button>
                {#if ty?.role === 'transform'}
                <label class="field">
                  <span>{t('pe.debug.condition')}</span>
                  <input class="input mono" bind:value={debugCondition} placeholder={t('pe.debug.example')} disabled={debugActive || debugBusy} />
                </label>
                <p class="muted small">{t('pe.debug.hint')}</p>
                {#if !debugActive}
                  <button class="btn" onclick={() => beginDebug(s.name)} disabled={!debugCondition.trim() || debugBusy || caching || !!previewing || running}>{t('pe.debug.start')}</button>
                {:else if debugStep === s.name}
                  <p class="muted small">{debugInfo?.state === 'paused' ? t('pe.debug.paused', { n: debugInfo.hits }) : t('pe.debug.running')}</p>
                  {#if debugOriginal !== JSON.stringify(p)}<p class="muted small">{t('pe.debug.changed')}</p>{/if}
                  {#if debugInfo?.row}
                    <p class="muted small">{t('pe.debug.row', { n: debugInfo.row.number })}</p>
                    <div class="debug-row"><table><tbody>
                      {#each debugInfo.row.cells as cell, i (i)}
                        <tr><th>{cell.name} <span class="muted">{cell.type}</span></th><td class="mono">{cell.value === null ? 'NULL' : cell.value === '' ? '""' : cell.value}</td></tr>
                      {/each}
                    </tbody></table></div>
                  {/if}
                  <button class="btn" onclick={continueDebug} disabled={debugBusy || debugInfo?.state !== 'paused'}>{t('pe.debug.continue')}</button>
                  <button class="btn" onclick={stopDebug} disabled={debugBusy}>{t('pe.debug.cancel')}</button>
                {/if}
                {#if !debugActive && debugStep === s.name && debugInfo?.state === 'finished'}
                  <p class="muted small" role="status">{t('pe.debug.completed', { n: debugInfo.hits })}</p>
                {:else if !debugActive && debugStep === s.name && debugInfo?.state === 'cancelled'}
                  <p class="muted small" role="status">{t('pe.debug.cancelled')}</p>
                {:else if !debugActive && debugStep === s.name && debugInfo?.error}
                  <p class="err" role="alert">{debugInfo.error}</p>
                {/if}
                {/if}
              {/if}
            </section>
          {/if}
        {:else if actionResults.get(s.name)}
          {@const ar = actionResults.get(s.name)!}
          <p class="action-result mono" class:neg={!ar.ok}>{ar.message}</p>
        {/if}
        <fieldset class="step-settings" disabled={debugActive || debugBusy}>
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
        {#if s.type === 'calc'}
          {@const upstream = p.steps.find((step) => step.name === inputOf(p, s.name))}
          {#if upstream && (upstream.type === 'join' || upstream.type === 'lookup')}
            {#key upstream.name}
              <JoinLookupMap type={upstream.type} name={upstream.name}
                fields={Object.fromEntries(upstream.fields.map((f) => [f.key, f.value]))}
                onchange={(fields) => setFields(upstream.name, fields)} />
            {/key}
          {/if}
          <ExpressionMap
            value={fieldValue(s.name, 'columns')}
            from={inputOf(p, s.name)}
            columns={incoming[s.name] ?? null}
            reading={readingColumns === s.name}
            error={incomingError[s.name] ?? ''}
            preview={preview?.step === s.name ? preview : null}
            previewing={previewing === s.name}
            stale={previewStale}
            onread={() => readColumns(s.name)}
            onchange={(v) => setField(s.name, 'columns', v)}
            onpreview={() => showPreview(s.name)}
          />
        {:else if s.type === 'join' || s.type === 'lookup'}
          {#key s.name}
            <JoinLookupMap type={s.type} name={s.name}
              fields={Object.fromEntries(s.fields.map((f) => [f.key, f.value]))}
              onchange={(fields) => setFields(s.name, fields)} />
          {/key}
        {:else if COLUMN_STEPS[s.type]}
          <ColumnMap
            type={s.type}
            value={fieldValue(s.name, 'columns')}
            from={inputOf(p, s.name)}
            columns={incoming[s.name] ?? null}
            reading={readingColumns === s.name}
            error={incomingError[s.name] ?? ''}
            onread={() => readColumns(s.name)}
            onchange={(v) => setField(s.name, 'columns', v)}
          />
        {/if}
        {#each [...new Set([...(ty?.keys ?? []), ...s.fields.map((f) => f.key), ...(p.setting_notes ?? []).filter((note) => note.step === s.name).map((note) => note.key)])] as k (k)}
          {@const v = fieldValue(s.name, k)}
          {@const kind = fieldKind(s.type, k)}
          {@const plain = plainString(v)}
          {@const bad = problem?.step === s.name && (problem.key === k || problem.message.includes(`\`${k}\``))}
          <label class="field" class:bad class:step-description={k === 'note'}>
            <span class:mono={k !== 'note'}>{k === 'note' ? t('pe.description') : k}</span>
            {#if k === 'note' && (plain !== null || !v.trim())}
              <textarea class="input" rows="3" value={plain ?? ''} onchange={(e) => {
                const text = e.currentTarget.value;
                setField(s.name, k, text ? tomlString(text) : '');
              }}></textarea>
            {:else if k === 'url' && DB_STEPS.has(s.type)}
              {@const isRef = conns.some((c) => connectionRef(c.name) === v.trim())}
              <select
                class="select"
                value={isRef ? v.trim() : ''}
                onchange={(e) => {
                  const x = (e.currentTarget as HTMLSelectElement).value;
                  if (x) setField(s.name, k, x);
                }}
              >
                <option value="">{conns.length ? t('pe.db.pick') : t('pe.db.none')}</option>
                {#each conns as c (c.name)}
                  <option value={connectionRef(c.name)}>{c.name} · {DB_LABEL[c.kind]}</option>
                {/each}
              </select>
              {#if !isRef}
                <input
                  class="input mono"
                  placeholder="postgres://user:$&#123;PASSWORD&#125;@host/db"
                  value={plain ?? v}
                  onchange={(e) => {
                    const x = (e.currentTarget as HTMLInputElement).value;
                    setField(s.name, k, x ? tomlString(x) : '');
                  }}
                />
              {/if}
            {:else if k === 'table' && DB_STEPS.has(s.type)}
              {@const url = plainString(fieldValue(s.name, 'url')) ?? ''}
              <input
                class="input"
                list="tables-list"
                value={plain ?? ''}
                onchange={(e) => {
                  const x = (e.currentTarget as HTMLInputElement).value;
                  setField(s.name, k, x ? tomlString(x) : '');
                }}
              />
              <datalist id="tables-list">
                {#each tables[url] ?? [] as name (name)}<option value={name}></option>{/each}
              </datalist>
            {:else if k === 'send'}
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
          {#if k !== 'note'}
            <details class="setting-note" data-setting-key={k} open={!!settingNote(s.name, k)}>
              <summary>{t('pe.settingDescription', { key: k })}{settingNote(s.name, k) ? ' •' : ''}</summary>
              <textarea class="input" rows="2" aria-label={t('pe.settingDescription', { key: k })} value={settingNote(s.name, k)} onchange={(e) => setSettingNote(s.name, k, e.currentTarget.value)}></textarea>
            </details>
          {/if}
        {/each}
        </fieldset>
      {:else if sel?.kind === 'conn' && draft}
        <div class="insp-head">
          <span class="kind">{t('pe.db.connection')}</span>
          {#if draftFrom}
            <button class="icon" title={t('pe.db.delete')} aria-label={t('pe.db.delete')} onclick={deleteConnection}>
              <Trash2 size={16} strokeWidth={1.5} />
            </button>
          {/if}
        </div>
        <label class="field">
          <span>{t('pe.db.name')}</span>
          <input class="input mono" bind:value={draft.name} autocomplete="off" spellcheck="false" />
          <span class="muted small">{t('pe.db.nameHint', { param: urlParam(draft.name || 'NAME') })}</span>
        </label>
        <label class="field">
          <span>{t('pe.db.kind')}</span>
          <select class="select" bind:value={draft.kind}>
            {#each DB_KINDS as k (k)}<option value={k}>{DB_LABEL[k]}</option>{/each}
          </select>
        </label>
        {#if draft.kind === 'sqlite'}
          <label class="field">
            <span>{t('pe.db.file')}</span>
            <input class="input mono" bind:value={draft.file} placeholder="data/sales.db" />
          </label>
        {:else}
          <div class="pair">
            <label class="field">
              <span>{t('pe.db.host')}</span>
              <input class="input mono" bind:value={draft.host} placeholder="localhost" />
            </label>
            <label class="field">
              <span>{t('pe.db.port')}</span>
              <input class="input mono" bind:value={draft.port} placeholder={DB_PORT[draft.kind]} inputmode="numeric" />
            </label>
          </div>
          <label class="field">
            <span>{t('pe.db.database')}</span>
            <input class="input mono" bind:value={draft.database} />
          </label>
          <label class="field">
            <span>{t('pe.db.user')}</span>
            <input class="input mono" bind:value={draft.user} autocomplete="off" />
          </label>
          <label class="field">
            <span>{t('pe.db.password')}</span>
            <input
              class="input"
              type="password"
              bind:value={draftPassword}
              autocomplete="new-password"
              placeholder={savedOf(draft.name)?.password_kept ? t('pe.db.passwordKept') : ''}
            />
            <span class="muted small">{t('pe.db.passwordNote', { name: passwordParam(draft.name || 'NAME') })}</span>
          </label>
        {/if}
        {#if library}
          <label class="check">
            <input type="checkbox" bind:checked={draftShare} />{t('pe.db.share')}
          </label>
          {#if draft.kind !== 'sqlite'}
            <label class="check">
              <input
                type="checkbox"
                bind:checked={draftKeep}
                disabled={!draftShare || !library.keychain}
              />{t('pe.db.keep')}
            </label>
            {#if !library.keychain}
              <span class="muted small">{t('pe.db.noKeychain', { name: passwordParam(draft.name || 'NAME') })}</span>
            {/if}
          {/if}
        {/if}
        <p class="url mono">{shownUrl(draftUrl)}</p>
        <div class="row">
          <button class="btn" onclick={testConnection} disabled={testing}>
            <Database size={16} strokeWidth={1.5} />{testing ? t('pe.db.testing') : t('pe.db.test')}
          </button>
          <button class="btn primary" onclick={saveConnection}>{t('pe.db.save')}</button>
        </div>
        {#if draftFrom && savedOf(draftFrom)}
          <button class="link" onclick={forgetSaved}>{t('pe.db.forget')}</button>
        {/if}
        {#if connError}<span class="err">{connError}</span>{/if}
        {#if dbTest}
          {#if dbTest.ok}
            <div class="db-ok" role="status">
              <CircleCheck size={16} strokeWidth={1.5} />
              <span>{t('pe.db.ok', { db: [dbTest.dialect, dbTest.version].filter(Boolean).join(' '), n: i18n.number(dbTest.tables.length) + (dbTest.more ? '+' : '') })}</span>
            </div>
            {#if dbTest.tables.length}
              <ul class="tables mono">
                {#each dbTest.tables.slice(0, 50) as name (name)}<li>{name}</li>{/each}
              </ul>
            {/if}
          {:else if dbTest.missing.length}
            <p class="err">{t('pe.db.missing', { names: dbTest.missing.join(', ') })}</p>
          {:else}
            <p class="err mono">{dbTest.error}</p>
          {/if}
        {/if}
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
          <span>{t(isWf ? 'pe.routeWf' : 'pe.route')}</span>
          <select
            class="select"
            value={selectedHop.when}
            onchange={(e) => setRoute(i, (e.currentTarget as HTMLSelectElement).value as When)}
          >
            {#each ROUTES[kind] as r (r)}
              <option value={r}>{t(`pe.route.${r}`)}</option>
            {/each}
          </select>
        </label>
      {:else}
        <div class="insp-head"><span class="kind">{t(isWf ? 'pe.workflow' : 'pe.pipeline')}</span></div>
        <label class="field">
          <span>{t('pe.name')}</span>
          <input class="input" bind:value={p.name} placeholder={t(isWf ? 'pe.untitledWf' : 'pe.untitled')} />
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
        <h2>{t('pe.db.title')}</h2>
        {#each conns as c (c.name)}
          <button class="conn" onclick={() => editConnection(c)}>
            <Database size={16} strokeWidth={1.5} />
            <span class="conn-name mono">{c.name}</span>
            <span class="conn-where mono">{DB_LABEL[c.kind]} · {c.kind === 'sqlite' ? c.file : `${c.host}/${c.database}`}</span>
          </button>
        {/each}
        <button class="link" onclick={() => editConnection(null)}>
          <Plus size={14} strokeWidth={1.5} />{t('pe.db.add')}
        </button>
        {#if reusable.length}
          <select
            class="select reuse"
            aria-label={t('pe.db.reuse')}
            value=""
            onchange={(e) => {
              const el = e.currentTarget as HTMLSelectElement;
              useSaved(el.value);
              el.value = '';
            }}
          >
            <option value="" disabled>{t('pe.db.reuse')}</option>
            {#each reusable as c (c.name)}<option value={c.name}>{c.name}</option>{/each}
          </select>
        {/if}
        <h2>{t('pe.params')}</h2>
        {#each p.parameters as param, i (i)}
          {#if !parseConnection(param[0], param[1])}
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
          {/if}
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
  .btn.icon-only {
    width: 36px;
    padding: 0;
    justify-content: center;
  }

  .btn[disabled] {
    opacity: 0.5;
    cursor: default;
  }
  .btn[aria-pressed='true'] {
    background: var(--raised);
    border-color: var(--line-strong);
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
  .banner.neutral {
    background: var(--raised);
    color: var(--muted);
    cursor: default;
    align-items: center;
  }
  .banner.neutral p {
    flex: 1;
    margin: 0;
  }
  .download {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-top: 4px;
    color: var(--accent);
    font-size: 13px;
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

  .canvas-note {
    position: absolute;
    display: flex;
    flex-direction: column;
    background: #fff8d9;
    color: #362d18;
    border: 1px solid #b8a66c;
    border-radius: 4px;
    box-shadow: var(--shadow-sm);
    overflow: hidden;
  }
  .canvas-note-head { display: flex; align-items: center; gap: 4px; min-height: 26px; font-size: 12px; background: #f5e9b6; }
  .canvas-note-head span { flex: 1; }
  .canvas-note-head button, .note-resize { border: 0; background: transparent; color: inherit; cursor: pointer; }
  .note-move { cursor: move !important; touch-action: none; padding: 3px 8px; }
  .note-delete { padding: 3px 6px; }
  .canvas-note textarea { flex: 1; width: 100%; min-height: 0; resize: none; padding: 6px 8px; border: 0; background: transparent; color: inherit; font: inherit; }
  .note-resize { position: absolute; bottom: 0; right: 0; cursor: nwse-resize; touch-action: none; }
  .source-comments { margin-top: 8px; font-size: 12px; color: var(--text-2); }
  .source-comments summary { cursor: pointer; }
  .source-comments pre { white-space: pre-wrap; overflow-wrap: anywhere; font: inherit; }
  .setting-note { margin: -4px 0 10px; font-size: 12px; color: var(--text-2); }
  .setting-note summary { cursor: pointer; }
  .setting-note textarea { width: 100%; margin-top: 4px; }
  .canvas-note-list { border-top: 1px solid var(--line); margin-top: 16px; padding-top: 4px; }
  .canvas-note-list .note-add { display: flex; align-items: center; gap: 4px; }
  .canvas-note-list .note-link { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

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
  .edge[data-when='failure'] .line {
    stroke: var(--negative);
    stroke-dasharray: 6 4;
  }
  .edge[data-when='always'] .line {
    stroke-dasharray: 2 4;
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

  .node.running {
    border-color: var(--accent);
    animation: pulse 1.2s var(--ease) infinite;
  }
  @keyframes pulse {
    50% {
      border-color: var(--line-strong);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .node.running {
      animation: none;
    }
  }

  /* Rows through the step, under its card. */
  .count {
    position: absolute;
    top: calc(100% + 4px);
    left: 2px;
    width: 184px;
    font-size: 11px;
    line-height: 1.4;
    color: var(--text-2);
  }
  .neg {
    color: var(--negative);
  }
  .pos {
    color: var(--positive);
  }
  .run-state {
    padding: 8px 16px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-card);
    color: var(--text-2);
  }
  .run-state[data-state='partial'] {
    border-color: var(--caution);
  }
  .run-state strong {
    color: var(--text);
  }
  .run-state p {
    margin: 0;
  }
  .out-states {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
  }
  .out-states [data-state='written'] .small,
  .out-line [data-state='written'] {
    color: var(--positive);
  }
  .out-states [data-state='rolled-back'] .small {
    color: var(--muted);
  }
  .out-states [data-state='not-uploaded'] .small,
  .out-line [data-state='not-uploaded'] {
    color: var(--negative);
  }
  .recovered {
    display: block;
  }
  .test-mark {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .failures {
    margin: 4px 0;
    padding-left: 16px;
    word-break: break-word;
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

  .preview {
    display: flex;
    flex-direction: column;
    min-height: 0;
    max-height: 42%;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
  }
  .preview header,
  .tabs,
  .foot {
    flex-shrink: 0;
  }
  .preview header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 8px 8px 16px;
    border-bottom: 1px solid var(--line);
  }
  .preview h2 {
    font-size: 14px;
    font-weight: 600;
  }
  .preview .stale {
    font-size: 12px;
    color: var(--caution);
  }
  .preview .spacer {
    flex: 1;
  }
  .tabs {
    display: flex;
    gap: 4px;
    padding: 8px 16px 0;
    border-bottom: 1px solid var(--line);
    overflow-x: auto;
  }
  .tabs button {
    padding: 6px 12px;
    border: 1px solid transparent;
    border-bottom: none;
    border-radius: var(--r-control) var(--r-control) 0 0;
    background: none;
    color: var(--text-2);
    font: inherit;
    font-size: 13px;
    white-space: nowrap;
    cursor: pointer;
  }
  .tabs button[aria-selected='true'] {
    border-color: var(--line);
    background: var(--raised);
    color: var(--text);
  }
  .tabs button[data-when='error'] {
    color: var(--negative);
  }
  .rows {
    overflow: auto;
    min-height: 0;
  }
  .note {
    padding: 16px;
    color: var(--text-2);
  }
  .note.bad {
    color: var(--negative);
  }
  .foot {
    padding: 6px 16px;
    border-top: 1px solid var(--line);
    font-size: 12px;
    color: var(--muted);
  }
  .data {
    border-collapse: separate;
    border-spacing: 0;
    min-width: 100%;
    font-size: 13px;
  }
  .data th,
  .data td {
    padding: 0 12px;
    height: 32px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
    text-align: left;
    max-width: 280px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .data thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    height: 44px;
    background: var(--raised);
    font-weight: 500;
    border-bottom: 1px solid var(--line-strong);
  }
  .data .ln {
    position: sticky;
    left: 0;
    width: 1%;
    color: var(--muted);
    font-size: 12px;
    text-align: right;
    background: var(--card);
    border-right: 1px solid var(--line);
  }
  .data thead .ln {
    z-index: 2;
    background: var(--raised);
  }
  .data td.null {
    background: color-mix(in srgb, var(--muted) 6%, transparent);
  }

  .banner.ok {
    align-items: flex-start;
    background: color-mix(in srgb, var(--positive) 8%, var(--card));
    color: var(--positive);
  }
  .banner.ok > div {
    flex: 1;
    color: var(--text);
  }
  .banner .icon {
    color: var(--text-2);
  }
  .outputs {
    list-style: none;
    padding: 0;
    margin-top: 4px;
    font-size: 13px;
  }

  .conn {
    display: grid;
    grid-template-columns: 16px 1fr;
    column-gap: 8px;
    align-items: center;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: var(--r-control);
    background: var(--card);
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .conn + .conn {
    margin-top: 6px;
  }
  .conn:hover {
    background: var(--raised);
  }
  .conn :global(svg) {
    color: var(--accent);
  }
  .conn-name {
    font-size: 13px;
    font-weight: 500;
  }
  .conn-where {
    grid-column: 2;
    font-size: 11px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pair {
    display: grid;
    grid-template-columns: 1fr 88px;
    gap: 8px;
  }
  .url {
    font-size: 11px;
    color: var(--muted);
    word-break: break-all;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .db-ok {
    display: flex;
    gap: 8px;
    align-items: center;
    color: var(--positive);
    font-size: 13px;
  }
  .db-ok span {
    color: var(--text);
  }
  .tables {
    list-style: none;
    padding: 0;
    max-height: 200px;
    overflow: auto;
    font-size: 12px;
    color: var(--text-2);
    border-top: 1px solid var(--line);
  }
  .tables li {
    padding: 3px 0;
    border-bottom: 1px solid var(--line);
  }

  .retry {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: -8px;
  }
  .history .what {
    max-width: 240px;
  }
  .history .data th,
  .history .data td {
    padding: 0 10px;
  }
  .history .what span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .history .num {
    text-align: right;
  }
  .state {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
  }
  .state[data-state='ok'] {
    color: var(--positive);
  }
  .state[data-state='bad'] {
    color: var(--negative);
  }
  .state[data-state='running'] {
    color: var(--accent);
  }
  .acts {
    white-space: nowrap;
  }
  .sch-form {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 12px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--line);
  }
  .sch-form .field {
    min-width: 120px;
  }
  .sch-form .days {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .days legend {
    padding: 0;
    margin-bottom: 4px;
  }
  .day,
  .check {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 13px;
    color: var(--text);
  }
  .sch-acts {
    display: flex;
    gap: 8px;
    margin-left: auto;
  }
  .caution {
    color: var(--caution);
  }
  .pair {
    display: grid;
    grid-template-columns: 1fr 96px;
    gap: 8px;
  }
  .reuse {
    width: 100%;
    color: var(--text-2);
  }
  .acts .link + .link {
    margin-left: 12px;
  }

  .menu-wrap {
    position: relative;
  }
  .menu {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 10;
    display: grid;
    min-width: 260px;
    padding: 4px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-card);
    background: var(--card);
    box-shadow: var(--shadow-sm);
  }
  .menu button {
    display: grid;
    gap: 2px;
    padding: 8px 12px;
    border: 0;
    border-radius: var(--r-control);
    background: none;
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .menu button:hover {
    background: var(--raised);
  }
  .menu-head {
    margin: 4px 0 0;
    padding: 8px 12px 4px;
    border-top: 1px solid var(--line);
    font-size: 12px;
    color: var(--muted);
  }
  .menu {
    max-height: 70vh;
    overflow-y: auto;
  }
  .palette-q {
    height: 32px;
    margin-bottom: 4px;
  }
  .find h2 {
    white-space: nowrap;
  }
  .find-q {
    flex: 0 1 280px;
    min-width: 120px;
    height: 32px;
  }
  .find header .mono {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .action-result {
    font-size: 12px;
    color: var(--text-2);
    word-break: break-word;
  }

  .preview-btn {
    width: 100%;
    justify-content: center;
  }

  .canvas-hint {
    font-size: 12px;
    color: var(--muted);
  }

  .definition-diff { border: 1px solid var(--line); border-radius: var(--r-card); background: var(--card); padding: 12px; }
  .definition-diff h2 { margin: 0; font-size: 1rem; }
  .definition-diff p { margin: 8px 0; font-size: .8125rem; }
  .diff-actions { display: flex; gap: 8px; flex-wrap: wrap; }
  .diff-lines { max-height: 280px; overflow: auto; white-space: pre; font-size: .75rem; line-height: 1.5; }
  .diff-lines span { display: block; }
  .diff-lines .added { background: #d6f5de; color: #164d26; }
  .diff-lines .removed { background: #ffe1e1; color: #762323; }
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
  .runtime-environments { border: 1px solid var(--line); border-radius: var(--r-control); padding: 10px; }
  .runtime-environments summary { cursor: pointer; font-weight: 600; }
  .runtime-environments p { font-size: .8125rem; margin: 8px 0; }
  .runtime-environments h2 { font-size: .9rem; margin: 12px 0 6px; }
  .env-select, .env-values label { display: grid; gap: 4px; }
  .env-values { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(220px, 100%), 1fr)); gap: 8px; }
  .profile-toggle { display: inline-flex; align-items: center; gap: 4px; font-size: .8125rem; }
  .step-settings { display: flex; flex-direction: column; gap: 12px; min-width: 0; margin: 0; padding: 0; border: 0; }
  .lineage { border: 1px solid var(--line); border-radius: var(--r-control); padding: 10px; overflow-wrap: anywhere; }
  .lineage summary { cursor: pointer; font-weight: 600; }
  .lineage h3 { margin: 10px 0 4px; font-size: .8125rem; }
  .lineage ul { padding-left: 20px; margin: 4px 0; font-size: .8125rem; }
  .column-trace-controls { display: flex; gap: 8px; align-items: center; }
  .column-trace-controls input { min-width: 0; width: 100%; }
  .column-trace-results li { margin-bottom: 8px; }
  .lineage button { color: var(--accent); background: none; border: 0; padding: 2px; text-align: left; cursor: pointer; text-decoration: underline; }
  .cache-controls { display: flex; flex-direction: column; gap: 8px; border: 1px solid var(--line); border-radius: var(--r-control); padding: 10px; }
  .cache-controls h3 { margin: 0; font-size: .8125rem; }
  .debug-row { overflow-x: auto; }
  .debug-row table { width: 100%; border-collapse: collapse; font-size: .8125rem; }
  .debug-row th, .debug-row td { text-align: left; border-bottom: 1px solid var(--line); padding: 4px; overflow-wrap: anywhere; }
  .cache-controls p { margin: 0; }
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

  /* shadcn ghost button, small. */
  .link {
    justify-self: start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 28px;
    margin-left: -8px;
    border: 0;
    border-radius: var(--r-control);
    padding: 0 8px;
    background: none;
    color: var(--text);
    font-size: 13px;
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--fast) var(--ease);
  }
  .link:hover {
    background: var(--raised);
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
