<script lang="ts">
  import { onMount, onDestroy, untrack, tick } from 'svelte';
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
    Sparkles,
    MessageSquareText,
    Ellipsis,
    ZoomIn,
    ZoomOut,
    Maximize,
    Keyboard,
    Copy,
    Diff,
    Save,
  } from '@lucide/svelte';
  import FlowArt from './FlowArt.svelte';
  import StepIcon from './StepIcon.svelte';
  import AiChat from './AiChat.svelte';
  import DesignCheck from './DesignCheck.svelte';
  import { checkDesign } from './designCheck';
  import { readTags } from './library';
  import { settingLabel } from './editor/settingLabels';
  import { choices, isMain, SUGGESTIONS } from './editor/settings';
  import { i18n, stepSearchLabels } from './i18n.svelte';
  import { listenForDrops } from './drop';
  import { History as Changes } from './history';
  import UnitCatalog from './UnitCatalog.svelte';
  import ReferenceUses from './ReferenceUses.svelte';
  import HistoryPanel from './editor/HistoryPanel.svelte';
  import SchedulesPanel from './editor/SchedulesPanel.svelte';
  import TestsPanel from './editor/TestsPanel.svelte';
  import FindPanel from './editor/FindPanel.svelte';
  import FilePicker from './editor/FilePicker.svelte';
  import OutputFiles from './OutputFiles.svelte';
  import { tabTitle } from './tabTitle';
  import ConfirmDialog from './editor/ConfirmDialog.svelte';
  import { parseMissingColumn, renameColumn } from './columnFix';
  import SaveAsDialog from './editor/SaveAsDialog.svelte';
  import { access, openAllowed } from './access.svelte';
  import ShortcutsHelp from './editor/ShortcutsHelp.svelte';
  import { copySteps, insertOnHop, pasteSteps, type Clip } from './editor/canvas';
  import { failure } from './editor/failure';
  import { Finder } from './editor/finder.svelte';
  import { Schedules } from './editor/schedules.svelte';
  import { UnitTests } from './editor/unitTests.svelte';
  import { definitionDiff, type DiffLine } from './definitionDiff';
  import ColumnMap from './ColumnMap.svelte';
  import ConditionEditor from './ConditionEditor.svelte';
  import GroupByEditor from './GroupByEditor.svelte';
  import SortEditor from './SortEditor.svelte';
  import { localSignature } from './autoColumns';
  import { readProblem } from './problemText';
  import { importNotes, scriptLine, stepNotes, unconverted } from './stepNotes';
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
    createFile,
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
    repeatsOfRun,
    runHistory,
    cancelRun,
    matchesAll,
    shownUrl,
    openFile,
    forgetConnection,
    keepConnection,
    savedConnections,
    pipelineOfSchedule,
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
    type Schedule,
    type Timetable,
    type RunList,
    type Finding,
    type Pipeline,
    type Step,
    type CanvasNote,
    type Role,
    type StepType,
    type When,
  } from './pipeline';

  import { previewAllowed, saveAllowed, type OpenedFile } from './access.svelte';

  /** A file of the folder, opened with the rights of the user's roles: what
   * those do not allow is left out here and refused by the server. */
  const {
    limited = null,
    onclose = () => {},
    openPath = null,
    scheduleOnOpen = false,
    onopened = () => {},
  }: { limited?: OpenedFile | null; onclose?: () => void; openPath?: string | null; scheduleOnOpen?: boolean; onopened?: () => void } = $props();
  // The file does not change while the editor is open.
  // svelte-ignore state_referenced_locally
  const file = limited;
  const readOnly = !!file && (!file.can.edit || !!file.closed);
  /** Settings of steps of this type stay as they are. */
  const locked = (type: string) => readOnly || (!!file && !file.trusted && !file.free.includes(type));
  const canPreview = !file || (file.can.run && file.can.edit && !file.closed);
  let version = file?.version ?? '';
  let saving = $state(false);
  let savedNote = $state(false);

  const t = i18n.t;
  const STORAGE_KEY = 'hoppin.pipeline';

  let initialLink: Linked | null = null;

  function load(): Pipeline {
    if (file) return { ...emptyPipeline(), ...file.pipeline };
    try {
      const saved = localStorage.getItem(STORAGE_KEY);
      if (saved) {
        const { linked_file, ...rest } = JSON.parse(saved);
        initialLink = linked_file ?? null;
        return { ...emptyPipeline(), ...rest };
      }
    } catch {
      // A damaged or missing copy: start empty.
    }
    return emptyPipeline();
  }

  const initial = load();
  let p = $state<Pipeline>(initial);
  let types = $state<StepType[]>([]);
  let sel = $state<{ kind: 'step'; name: string } | { kind: 'hop'; index: number } | { kind: 'conn' } | null>(null);
  let savedText = $state(JSON.stringify(initial));
  const unsaved = $derived(!!file && !readOnly && JSON.stringify(p) !== savedText);

  // --- The file in the folder that is being edited ---------------------------

  /** An administrator's file, opened from the folder: saving writes it back. */
  interface Linked {
    path: string;
    /** As read: saving fails if someone else changed it since. */
    version: string;
    /** The definition as the file has it. */
    saved: string;
    /** Whether rewriting the file was agreed to. */
    agreed?: boolean;
  }
  let linked = $state<Linked | null>(initialLink);
  const dirty = $derived(!!linked && JSON.stringify(p) !== linked.saved);
  // The definition and the file it belongs to are kept under one key, so that
  // whoever writes another definition there also lets go of the file.
  $effect(() => {
    if (file) return;
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(linked ? { ...p, linked_file: linked } : p));
    } catch {
      // Storage full or off: the pipeline still lives in the page.
    }
  });

  interface Question {
    message: string;
    choices: { id: string; label: string }[];
    items?: string[];
    answer: (id: string | null) => void;
  }
  let question = $state<Question | null>(null);
  function ask(message: string, choices: Question['choices'], items?: string[]): Promise<string | null> {
    return new Promise((done) => {
      question = {
        message,
        choices,
        items,
        answer: (id) => {
          question = null;
          done(id);
        },
      };
    });
  }

  /** Writes the opened file; false when it was not. */
  async function saveLinked(): Promise<boolean> {
    if (!linked || saving) return false;
    if (!linked.agreed) {
      const yes = await ask(t('pe.overwrite', { path: linked.path }), [{ id: 'save', label: t('wf.save') }]);
      if (!yes || !linked) return false;
      linked.agreed = true;
    }
    const snapshot = $state.snapshot(p);
    const to = linked;
    saving = true;
    loadError = '';
    try {
      const { version } = await saveAllowed(to.path, to.version, snapshot);
      to.version = version;
      to.saved = JSON.stringify(snapshot);
      savedNote = true;
      return true;
    } catch (e) {
      loadError = failure(e);
      // Sent for approval: it is not unsaved work to ask about again.
      if (e instanceof ApiError && e.code === 'proposed') {
        to.saved = JSON.stringify(snapshot);
        return true;
      }
      return false;
    } finally {
      saving = false;
    }
  }

  // --- A column that is not there -------------------------------------------

  /** The step's settings with the meant column, when it can be offered. */
  function columnRepair(step: string | null, message: string) {
    const missing = parseMissingColumn(message);
    const s = p.steps.find((x) => x.name === step);
    if (!missing || !s) return null;
    const fields = missing.meant && !locked(s.type) ? renameColumn(s.fields, missing.name, missing.meant) : null;
    return { ...missing, step: s.name, fields: fields && Object.fromEntries(fields.map((f) => [f.key, f.value])) };
  }

  function applyRepair(step: string, fields: Record<string, string>) {
    setFields(step, fields);
    sel = { kind: 'step', name: step };
    runResult = null;
    preview = null;
  }

  // --- Picking column names -------------------------------------------------

  /** The setting that was being typed in: a column chip goes there. */
  let lastField: HTMLInputElement | HTMLTextAreaElement | null = null;

  function rememberField(e: FocusEvent) {
    const el = e.target;
    if ((el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) && el.closest('.setting')) {
      lastField = el.closest('.setting-note') ? null : el;
    }
  }

  function insertColumn(name: string) {
    const el = lastField?.isConnected ? lastField : null;
    if (!el) return;
    const at = el.selectionStart ?? el.value.length;
    const end = el.selectionEnd ?? at;
    // A raw setting is TOML: the name goes in as a string, into the list.
    if (el.classList.contains('raw')) {
      const quoted = JSON.stringify(name);
      const v = el.value.trimEnd();
      if (!v) el.value = `[${quoted}]`;
      else if (v.endsWith(']')) el.value = `${v.slice(0, -1)}${/\[\s*\]$/.test(v) ? '' : ', '}${quoted}]`;
      else el.setRangeText(quoted, at, end, 'end');
    } else {
      el.setRangeText(name, at, end, 'end');
    }
    el.dispatchEvent(new Event('change', { bubbles: true }));
    el.focus();
  }

  /** Set while a name is being asked for; told whether the file was written. */
  let naming = $state<{ done: (saved: boolean) => void } | null>(null);

  /** Saves under a new name, asked for in the page. */
  function saveAs(): Promise<boolean> {
    return new Promise((done) => (naming = { done }));
  }

  function named(saved: boolean) {
    const n = naming;
    naming = null;
    n?.done(saved);
  }

  async function writeNew(path: string) {
    const snapshot = $state.snapshot(p);
    const made = await createFile(path, snapshot);
    linked = { path: made.path, version: made.version, saved: JSON.stringify(snapshot), agreed: true };
    savedNote = true;
    named(true);
  }

  /** Whether what is in the editor may be replaced, saving it first if wanted. */
  async function replaceOk(message = t('pe.newConfirm')): Promise<boolean> {
    if (linked) {
      if (!dirty) return true;
      const id = await ask(t('pe.unsaved', { path: linked.path }), [
        { id: 'save', label: t('pe.saveThenGo') },
        { id: 'discard', label: t('pe.dontSave') },
      ]);
      return id === 'save' ? saveLinked() : id === 'discard';
    }
    if (!p.steps.length) return true;
    const id = await ask(message, [
      { id: 'save', label: t('pe.saveThenGo') },
      { id: 'discard', label: t('pe.discard') },
    ]);
    return id === 'save' ? saveAs() : id === 'discard';
  }
  let answer = $state<Answer | null>(null);
  let checking = $state(false);
  let findings = $state<Finding[]>([]);
  let notes = $state<string[]>([]);
  let noteQuery = $state('');
  let showToml = $state(false);
  // Stays open across views of the page.
  let showAi = $state(!file && sessionStorage.getItem('hoppin.ai.open') === '1');
  $effect(() => {
    if (!file) sessionStorage.setItem('hoppin.ai.open', showAi ? '1' : '');
  });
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
  /** Also lets go of the file: what comes next is not it. */
  function resetProfiles() { profile = 'default'; profileValues = emptyProfiles(); linked = null; savedNote = false; fitSoon(); }
  /** Once another definition is drawn: shrink until all of it shows. */
  function fitSoon() { void tick().then(() => { if (canvas && p.steps.length) fit(); }); }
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
  let fileInput = $state<HTMLInputElement>();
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
  // Which settings are shown first is decided when a step is picked, so that a
  // field does not jump elsewhere while it is being filled in.
  const selectedName = $derived(selectedStep?.name ?? '');
  const filledAtPick = $derived.by(() => {
    const name = selectedName;
    return untrack(() => new Set(p.steps.find((x) => x.name === name)?.fields.map((f) => f.key) ?? []));
  });
  let moreSettings = $state(false);
  /** Steps selected together (two or more). */
  let group = $state<string[]>([]);
  let clip: Clip | null = null;
  let zoom = $state(1);
  let help = $state(false);
  /** The selection rectangle being drawn on the background. */
  let box = $state<{ x: number; y: number; w: number; h: number } | null>(null);
  /** The setting a file or folder is being picked for. */
  let picking = $state<{ step: string; key: string; value: string } | null>(null);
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

  $effect(() => {
    document.title = tabTitle(p.name, running, runResult);
    return () => (document.title = 'Hoppin');
  });

  onMount(() => {
    fitSoon();
    if (!file) loadLibrary();
    if (openPath) {
      openFound({ path: openPath } as FoundFile)
        .then(async (ok) => {
          if (!ok || !scheduleOnOpen) return;
          sch.show = true;
          await sch.load();
          if (answer && !answer.problem) sch.add();
        })
        .finally(onopened);
    }
    stepTypes()
      .then((x) => (types = x))
      .catch(() => (loadError = t('error.server')));
    const stop = file ? () => {} : listenForDrops(open, () => {});
    const key = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      const mod = e.ctrlKey || e.metaKey;
      if (mod && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 's') {
        // The browser would save the page.
        e.preventDefault();
        if (document.querySelector('dialog[open]')) return;
        if (file) {
          if (unsaved && !problem && !checking) void saveFile();
        } else if (linked) {
          if (dirty) void saveLinked();
        } else if (p.steps.length) void saveAs();
        return;
      }
      if (target.closest('input, textarea, select')) return;
      // Keys belong to an open dialog, not to the canvas.
      if (document.querySelector('dialog[open]')) return;
      const lower = e.key.toLowerCase();
      if (mod && !e.altKey && lower === 'c') {
        // Selected text on the page is copied as usual.
        if (!window.getSelection()?.toString() && chosen().length) copy();
      } else if (mod && !e.altKey && lower === 'v') {
        if (clip) { e.preventDefault(); paste(); }
      } else if (mod && !e.altKey && lower === 'd') {
        e.preventDefault();
        duplicate();
      } else if (mod && !e.altKey && lower === 'a') {
        e.preventDefault();
        selectAll();
      } else if (!mod && e.key === '?') {
        help = true;
      } else if (mod && !e.altKey && (e.key === 'z' || e.key === 'Z' || e.key === 'y')) {
        e.preventDefault();
        if (e.key === 'y' || e.shiftKey) redo();
        else undo();
      } else if ((e.key === 'Delete' || e.key === 'Backspace') && (sel || group.length)) {
        e.preventDefault();
        deleteSelection();
      } else if (e.key === 'Escape') {
        sel = null;
        group = [];
      }
    };
    window.addEventListener('keydown', key);
    // The toolbar's menus close on a click elsewhere.
    const outside = (e: PointerEvent) => {
      for (const menu of document.querySelectorAll<HTMLDetailsElement>('.more-menu[open], .runtime-environments[open]')) {
        if (!menu.contains(e.target as Node)) menu.open = false;
      }
    };
    window.addEventListener('pointerdown', outside);
    return () => {
      stop();
      window.removeEventListener('keydown', key);
      window.removeEventListener('pointerdown', outside);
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
    if (snapshot !== savedText) savedNote = false;
    clearTimeout(timer);
    if (!p.steps.length) {
      answer = null;
      findings = [];
      return;
    }
    checking = true;
    const id = ++request;
    timer = setTimeout(async () => {
      try {
        const a = await compose(JSON.parse(snapshot));
        if (id === request) answer = a;
        // Advice only: nothing waits for it, and the editor works without it.
        if (id === request) checking = false;
        // The check is for administrators only: it reads the child files.
        const found =
          a.problem || limited ? [] : await checkDesign(JSON.parse(snapshot)).catch(() => []);
        if (id === request) findings = found;
      } catch (e) {
        if (id === request) loadError = e instanceof ApiError && e.offline ? t('error.server') : String(e);
      } finally {
        if (id === request) checking = false;
      }
    }, 300);
  });

  function update(next: Pipeline) {
    if (readOnly) return;
    p = next;
  }

  // --- Undo -----------------------------------------------------------------

  let changes = new Changes();
  /** Counts drags, so the moves of one drag are undone together. */
  let drags = 0;
  let canUndo = $state(false);
  let canRedo = $state(false);

  function restore(s: string | null) {
    if (s === null || readOnly) return;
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

  /** Adds a step: at `at`, into the hop `into`, or after the selected step. */
  function addStep(ty: string, at?: [number, number], into?: number) {
    if (locked(ty)) return;
    const name = freeName(p, label(ty));
    // `input` stands for the rows of the step before, whatever its name.
    const fields = ty === 'sql' && !isWf ? [{ key: 'sql', value: tomlString('SELECT *\nFROM input') }] : [];
    const hop = into ?? (!at && sel?.kind === 'hop' ? sel.index : undefined);
    // Only a step with an input and an output fits into a hop.
    const fits = hop !== undefined && p.hops[hop] && roleOf(ty) !== 'input' && roleOf(ty) !== 'output';
    const after = at ? null : selectedStep;
    let next: Pipeline = { ...p, steps: [...p.steps, { name, type: ty, fields }], layout: { ...layout } };
    if (fits) {
      const [mx, my] = middle(p.hops[hop].from, p.hops[hop].to);
      next.layout[name] = at ?? free(next.layout, Math.max(0, Math.round((mx - NODE_W / 2) / 8) * 8), Math.round((my - NODE_H / 2) / 8) * 8);
      next = insertOnHop(next, hop, name);
    } else if (at) {
      next.layout[name] = at;
    } else if (after && roleOf(after.type) !== 'output' && roleOf(ty) !== 'input') {
      next.hops = [...p.hops, { from: after.name, to: name, when: firstRoute }];
      const [x, y] = layout[after.name];
      next.layout[name] = free(next.layout, x + NODE_W + 72, y);
    } else {
      const xs = Object.values(layout);
      const x = roleOf(ty) === 'input' ? 48 : xs.reduce((m, [x]) => Math.max(m, x + NODE_W + 72), 48);
      next.layout[name] = free(next.layout, x, 48);
    }
    update(next);
    group = [];
    sel = { kind: 'step', name };
  }

  // --- Several steps at once ----------------------------------------------

  /** The steps that are selected, one or more. */
  function chosen(): string[] {
    const names = group.length ? group : sel?.kind === 'step' ? [sel.name] : [];
    return names.filter((n) => p.steps.some((x) => x.name === n));
  }

  function selectGroup(names: string[]) {
    group = names.length > 1 ? names : [];
    sel = names.length ? { kind: 'step', name: names[names.length - 1] } : null;
  }

  const selectAll = () => selectGroup(p.steps.map((x) => x.name));

  function copy() {
    clip = copySteps($state.snapshot(p), chosen(), $state.snapshot(layout));
  }

  function paste(from: Clip | null = clip) {
    if (!from || (from.kind ?? 'pipeline') !== (p.kind ?? 'pipeline')) return;
    if (from.steps.some((s) => locked(s.type))) return;
    let offset = 32;
    while (Object.values(layout).some(([x, y]) => Object.values(from.layout).some(([a, b]) => a + offset === x && b + offset === y))) offset += 32;
    const out = pasteSteps($state.snapshot({ ...p, layout }), $state.snapshot(from), offset);
    update(out.pipeline);
    selectGroup(out.names);
  }

  function duplicate() {
    paste(copySteps($state.snapshot(p), chosen(), $state.snapshot(layout)));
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
    if (group.length > 1) update(chosen().reduce(removeStep, p));
    else if (sel?.kind === 'step') update(removeStep(p, sel.name));
    else if (sel?.kind === 'hop') update({ ...p, hops: p.hops.filter((_, i) => i !== (sel as { index: number }).index) });
    group = [];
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
    moreSettings = true;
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
    const note: CanvasNote = { text: '', x: Math.round(canvas.scrollLeft / zoom) + 40, y: Math.round(canvas.scrollTop / zoom) + 40, width: 240, height: 140 };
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
    const dx = Math.round((e.clientX - startX) / zoom), dy = Math.round((e.clientY - startY) / zoom);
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

  let moving: { name: string; dx: number; dy: number; moved: boolean; from: Pipeline['layout'] } | null = null;
  let linking = $state<{ from: string; x: number; y: number } | null>(null);

  function point(e: PointerEvent): [number, number] {
    const r = canvas.getBoundingClientRect();
    return [(e.clientX - r.left + canvas.scrollLeft) / zoom, (e.clientY - r.top + canvas.scrollTop) / zoom];
  }

  function nodeDown(e: PointerEvent, name: string) {
    if (e.button !== 0) return;
    nameError = '';
    if (e.shiftKey || e.ctrlKey || e.metaKey) {
      const now = chosen();
      selectGroup(now.includes(name) ? now.filter((n) => n !== name) : [...now, name]);
      return;
    }
    const [x, y] = point(e);
    const [nx, ny] = layout[name];
    moving = { name, dx: x - nx, dy: y - ny, moved: false, from: $state.snapshot(layout) };
    drags++;
    if (!group.includes(name)) group = [];
    sel = { kind: 'step', name };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up, { once: true });
  }

  function portDown(e: PointerEvent, from: string) {
    e.stopPropagation();
    if (e.button !== 0 || readOnly) return;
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
        const from = moving.from;
        const names = group.includes(moving.name) ? group : [moving.name];
        // The group keeps its shape: it stops when one of them reaches an edge.
        const mx = Math.max(at[0] - from[moving.name][0], -Math.min(...names.map((n) => from[n][0])));
        const my = Math.max(at[1] - from[moving.name][1], -Math.min(...names.map((n) => from[n][1])));
        p.layout = { ...layout, ...Object.fromEntries(names.map((n) => [n, [from[n][0] + mx, from[n][1] + my] as [number, number]])) };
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

  /** On the background: drag to scroll, shift-drag to select a rectangle. */
  function backgroundDown(e: PointerEvent) {
    const target = e.target as Element;
    // The lines' layer covers the sheet: anything that is not a thing on it is background.
    if (e.button !== 0 || target.closest('.node, .canvas-note, .route, .hit, button')) return;
    // Dragging must not select the page's text; a field being edited is left first.
    e.preventDefault();
    (document.activeElement as HTMLElement | null)?.blur();
    const select = e.shiftKey;
    const [sx, sy] = point(e);
    const start = { x: e.clientX, y: e.clientY, left: canvas.scrollLeft, top: canvas.scrollTop };
    if (!select) {
      sel = null;
      group = [];
    }
    const drag = (ev: PointerEvent) => {
      if (select) {
        const [x, y] = point(ev);
        box = { x: Math.min(x, sx), y: Math.min(y, sy), w: Math.abs(x - sx), h: Math.abs(y - sy) };
      } else {
        canvas.scrollLeft = start.left - (ev.clientX - start.x);
        canvas.scrollTop = start.top - (ev.clientY - start.y);
      }
    };
    const end = () => {
      window.removeEventListener('pointermove', drag);
      window.removeEventListener('pointerup', end);
      window.removeEventListener('pointercancel', end);
      const b = box;
      if (b) selectGroup(p.steps.map((x) => x.name).filter((n) => {
        const [x, y] = layout[n];
        return x < b.x + b.w && x + NODE_W > b.x && y < b.y + b.h && y + NODE_H > b.y;
      }));
      box = null;
    };
    window.addEventListener('pointermove', drag);
    window.addEventListener('pointerup', end);
    window.addEventListener('pointercancel', end);
  }

  // --- Zoom ----------------------------------------------------------------

  const ZOOMS = [0.4, 1.5];
  function setZoom(z: number) {
    zoom = Math.min(ZOOMS[1], Math.max(ZOOMS[0], Math.round(z * 20) / 20));
  }

  /** Shrinks (never enlarges) until every step is on screen. */
  function fit() {
    const all = Object.values(layout);
    if (!all.length) return setZoom(1);
    const w = Math.max(...all.map(([x]) => x)) + NODE_W + 48;
    const h = Math.max(...all.map(([, y]) => y)) + NODE_H + 48;
    setZoom(Math.min(1, Math.floor(Math.min(canvas.clientWidth / w, canvas.clientHeight / h) * 20) / 20));
    canvas.scrollTo(0, 0);
  }

  function wheel(e: WheelEvent) {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    setZoom(zoom + (e.deltaY < 0 ? 0.1 : -0.1));
  }

  // --- Dragging from the step list -----------------------------------------

  const STEP_DRAG = 'application/x-hoppin-step';

  function dropStep(e: DragEvent) {
    const ty = e.dataTransfer?.getData(STEP_DRAG);
    if (!ty) return;
    e.preventDefault();
    const [x, y] = point(e as unknown as PointerEvent);
    const snap = (v: number) => Math.max(0, Math.round(v / 8) * 8);
    const at: [number, number] = [snap(x - NODE_W / 2), snap(y - NODE_H / 2)];
    const hop = (e.target as Element).closest<SVGElement>('[data-hop]')?.dataset.hop;
    addStep(ty, hop === undefined ? at : undefined, hop === undefined ? undefined : Number(hop));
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
    // An opened file replaces what is there; only unsaved changes are worth asking about.
    if (dirty && !(await replaceOk())) return;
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
  /** On a phone the palette is opened with a button, so the canvas comes first. */
  let paletteOpen = $state(false);
  /** Filters the step palette. */
  let paletteQuery = $state('');

  /** Starts from a template, after asking when the editor has steps. */
  async function startFrom(id: TemplateId) {
    newMenu = false;
    if (!(await replaceOk())) return;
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

  async function openFound(f: FoundFile) {
    if (!(await replaceOk())) return false;
    try {
      const a = await openFile(f.path);
      if (!a.pipeline) {
        loadError = a.problem?.message ?? 'error';
        return false;
      }
      // Only a definition of Hoppin's own can be written back.
      const saved = /\.toml$/i.test(f.path) ? await openAllowed(f.path).catch(() => null) : null;
      // Undo must not bring another file's steps into this one.
      changes = new Changes();
      // The text and the version of one read, so that a change in between is not lost.
      p = saved ? { ...emptyPipeline(), ...saved.pipeline } : a.pipeline;
      resetProfiles();
      if (saved) linked = { path: saved.path, version: saved.version, saved: JSON.stringify(p) };
      notes = a.notes ?? [];
      answer = a;
      sel = null;
      preview = null;
      runResult = null;
      counts = {};
      return true;
    } catch (e) {
      finder.error = failure(e);
      return false;
    }
  }

  // --- Pipeline unit tests ------------------------------------------------

  function openTested(tf: TestFile) {
    if (tf.pipeline_path) openFound({ path: tf.pipeline_path } as FoundFile);
  }

  async function startNew(kind: Kind) {
    newMenu = false;
    if (!(await replaceOk())) return;
    p = emptyPipeline(kind);
      resetProfiles();
    preview = null;
    runResult = null;
    counts = {};
    notes = [];
    answer = null;
    sel = null;
  }

  /** Writes the definition back to its file. */
  async function saveFile() {
    if (!file || !answer || saving) return;
    const snapshot = $state.snapshot(p);
    saving = true;
    loadError = '';
    try {
      version = (await saveAllowed(file.path, version, snapshot)).version;
      savedText = JSON.stringify(snapshot);
      savedNote = true;
    } catch (e) {
      loadError = failure(e);
      if (e instanceof ApiError && e.code === 'proposed') savedText = JSON.stringify(snapshot);
    } finally {
      saving = false;
    }
  }

  function closeFile() {
    if (!unsaved || confirm(t('wf.leave'))) onclose();
  }

  /** The rows a step sends on, as far as the user's roles allow. */
  const previewOf = (pipeline: Pipeline, step: string) =>
    file ? previewAllowed(file.path, pipeline, step) : previewStep(pipeline, step, runtimeSecrets());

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

  let previewRequest = 0;
  async function showPreview(step: string) {
    if (caching || cachedPreviewing || debugActive || debugBusy) return;
    const request = ++previewRequest;
    const snapshot = $state.snapshot(p);
    const original = JSON.stringify(snapshot);
    previewing = step;
    loadError = '';
    try {
      const a = await previewOf(snapshot, step);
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

  async function readColumns(step: string, quiet = false) {
    const from = inputOf(p, step);
    if (!from) return;
    readingColumns = step;
    try {
      const a = await previewOf($state.snapshot(p), from);
      const r = a.routes.find((x) => x.to === step) ?? a.routes[0];
      if (a.problem || !r) {
        if (!quiet) incomingError = { ...incomingError, [step]: a.problem?.message ?? t('pe.preview.none') };
      } else {
        incoming = { ...incoming, [step]: r.columns };
        const { [step]: _, ...rest } = incomingError;
        incomingError = rest;
      }
    } catch (e) {
      if (!quiet) incomingError = { ...incomingError, [step]: failure(e) };
    } finally {
      if (readingColumns === step) readingColumns = null;
    }
  }

  /** The columns each step sends on, read for the choices of a join or lookup. */
  let sent = $state<Record<string, { name: string; type: string }[]>>({});
  /** What was last read unasked, so that the same definition is read once. */
  const readAlready = new Map<string, string>();

  async function readSent(step: string) {
    try {
      const a = await previewOf($state.snapshot(p), step);
      const r = a.routes[0];
      if (!a.problem && r) sent = { ...sent, [step]: r.columns };
    } catch {
      // Without them the names are typed; the preview button says why.
    }
  }

  // Columns are read as a step is picked, when that only means reading local files.
  $effect(() => {
    const name = selectedName;
    if (!name || isWf) return;
    const step = p.steps.find((x) => x.name === name);
    if (!step) return;
    const wanted: { key: string; sig: string | null; read: () => void }[] = [];
    const from = inputOf(p, name);
    if (from) {
      wanted.push({ key: `in:${name}`, sig: localSignature(p, from), read: () => void readColumns(name, true) });
    }
    if (step.type === 'join' || step.type === 'lookup') {
      for (const source of new Set([...p.hops.filter((h) => h.to === name).map((h) => h.from)])) {
        wanted.push({ key: `out:${source}`, sig: localSignature(p, source), read: () => void readSent(source) });
      }
    }
    const due = wanted.filter((w) => w.sig !== null && readAlready.get(w.key) !== w.sig);
    if (!due.length) return;
    const timer = setTimeout(() => {
      for (const w of due) {
        readAlready.set(w.key, w.sig!);
        untrack(w.read);
      }
    }, 400);
    return () => clearTimeout(timer);
  });

  /** The columns to offer for the keys of a join or lookup, as far as they were read. */
  function joinColumns(step: Step) {
    const of = (name: string | null) => (name ? (sent[name] ?? []).map((c) => c.name) : []);
    const field = (key: string) => plainString(step.fields.find((f) => f.key === key)?.value ?? '');
    const inputs = p.hops.filter((h) => h.to === step.name).map((h) => h.from);
    const reference = step.type === 'join' ? field('right') : field('from');
    const main = step.type === 'join' ? field('left') : (inputs.find((x) => x !== reference) ?? null);
    return { mainColumns: of(main), refColumns: of(reference) };
  }

  /** The problem in the interface language, when it is one of the usual ones. */
  const said = $derived.by(() => {
    const found = problem ? readProblem(problem.message) : null;
    if (!found || !problem?.step) return null;
    const label = (key: string) => t('pe.msg.list', { name: settingLabel(found.type, key, i18n.locale) });
    if (found.kind === 'needs') {
      const settings = found.keys.map(label).join(t('pe.msg.separator'));
      return t(found.either ? 'pe.msg.either' : 'pe.msg.needs', { step: problem.step, settings });
    }
    const text = t('pe.msg.unknown', { step: problem.step, key: found.key });
    return found.suggestion ? `${text} ${t('pe.msg.suggest', { to: found.suggestion })}` : text;
  });

  /** The files, tables and topics the output steps write to. */
  function writeTargets(): string[] {
    const outputs = new Set(types.filter((x) => x.role === 'output' && x.kind === 'pipeline').map((x) => x.type));
    return p.steps.filter((s) => outputs.has(s.type)).map((s) => {
      const value = (key: string) => {
        const v = s.fields.find((f) => f.key === key)?.value ?? '';
        return plainString(v) ?? v.trim();
      };
      const to = value('file') || value('table') || value('topic');
      return to ? `${s.name} → ${to}` : s.name;
    });
  }

  async function confirmRun(message: string): Promise<boolean> {
    return (await ask(message, [{ id: 'run', label: t('pe.runNow') }], isWf ? [] : writeTargets())) === 'run';
  }

  async function runNow() {
    if (!(await confirmRun(t('pe.runConfirm')))) return;
    await follow(() => startRun($state.snapshot(p), runtimeSecrets(), profileSteps));
  }

  /** What to ask before a run is done again. Nothing is ever run again by
   *  itself, so what it would add twice is said here. */
  async function againMessage(e: RunEntry) {
    const said = [t('pe.runConfirm')];
    if (e.done && !e.ok) said.push(t('rerun.unfinished', { id: e.id }));
    const r = await repeatsOfRun(e.id);
    if (r.repeats.length) said.push(t('rerun.repeats', { tables: [...new Set(r.repeats.map((x) => x.table))].join(', ') }));
    else if (r.unsure) said.push(t('rerun.unsure'));
    return said.join(' ');
  }

  /** Runs a past run's pipeline again, after opening it in the editor. */
  async function again(e: RunEntry) {
    try {
      const old = await pipelineOfRun(e.id);
      const same = JSON.stringify({ ...old, layout: {}, canvas_notes: [], setting_notes: [], source_comments: [] }) === JSON.stringify({ ...$state.snapshot(p), layout: {}, canvas_notes: [], setting_notes: [], source_comments: [] });
      if (!same && !(await replaceOk(t('pe.history.replace', { name: e.name || t('pe.untitled') })))) return;
      if (!same) {
        p = old;
        resetProfiles();
        sel = null;
        preview = null;
      }
      if (!(await confirmRun(await againMessage(e)))) return;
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
    if ((await ask(t('pe.resumeConfirm'), [{ id: 'run', label: t('pe.runNow') }])) !== 'run') return;
    await follow(() => resumeRun(id, secretList()));
  }

  async function openRun(e: RunEntry) {
    try {
      const [old,status] = await Promise.all([pipelineOfRun(e.id),runStatus(e.id)]);
      if (!(await replaceOk(t('pe.history.replace', { name: e.name || t('pe.untitled') })))) return;
      p = old;
      resetProfiles();
      sel = null;
      preview = null;
      // Let the definition-change effect clear stale counts before restoring the historical result.
      await tick();
      runResult=status.answer??null; runId=e.id;
    } catch (err) {
      loadError = failure(err);
    }
  }

  async function openSchedule(x: Schedule) {
    try {
      const old = await pipelineOfSchedule(x.id);
      if (!(await replaceOk(t('pe.history.replace', { name: x.pipeline || t('pe.untitled') })))) return;
      p = old;
      resetProfiles();
      sel = null;
      preview = null;
    } catch (e) {
      sch.error = failure(e);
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
  const finder = new Finder();
  const unit = new UnitTests(secretList);
  const sch = new Schedules(() => p, () => isWf);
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
    if (file || !s || !DB_STEPS.has(s.type)) return;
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

<section class="editor" class:with-ai={showAi} aria-label={t('nav.pipeline')}>
  <header class="toolbar">
    <div class="title">
      <h1>{p.name || t(isWf ? 'pe.untitledWf' : 'pe.untitled')}</h1>
      {#if linked}
        <span class="file-state" role="status" title={linked.path}>
          <span class="mono path">{linked.path}</span>
          {#if dirty}<span class="unsaved">● {t('pe.notSaved')}</span>{:else if savedNote}<span>{t('wf.saved')}</span>{/if}
        </span>
      {/if}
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
      {#if !readOnly}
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
      {/if}
      {#if file}
        <button class="btn" aria-pressed={showToml} onclick={() => (showToml = !showToml)} disabled={!answer}>
          <Code size={16} strokeWidth={1.5} />{t('pe.toml')}
        </button>
        <button class="btn" onclick={closeFile}>{t('wf.back')}</button>
        {#if !readOnly}
          <button class="btn primary" onclick={saveFile} disabled={!answer || !!problem || checking || saving || !unsaved}>{t('wf.save')}</button>
        {/if}
      {:else}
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
      <button class="btn" title={t('pe.open')} onclick={() => fileInput?.click()}>
        <FolderOpen size={16} strokeWidth={1.5} /><span class="lbl">{t('pe.open')}</span>
      </button>
      <button
        class="btn"
        title={t('pe.find.button')} aria-pressed={finder.show}
        onclick={() => {
          finder.show = !finder.show;
          if (finder.show) finder.search(true);
        }}
      >
        <Search size={16} strokeWidth={1.5} /><span class="lbl">{t('pe.find.button')}</span>
      </button>
      <button class="btn" title={t('ai.button')} aria-pressed={showAi} onclick={() => (showAi = !showAi)}>
        <Sparkles size={16} strokeWidth={1.5} /><span class="lbl">{t('ai.button')}</span>
      </button>
      <button class="btn" title={t('pe.toml')} aria-pressed={showToml} onclick={() => (showToml = !showToml)} disabled={!answer}>
        <Code size={16} strokeWidth={1.5} /><span class="lbl">{t('pe.toml')}</span>
      </button>
      <button
        class="btn"
        title={t('pe.history.button')} aria-pressed={showHistory}
        onclick={() => {
          showHistory = !showHistory;
          if (showHistory) loadRuns();
        }}
      >
        <History size={16} strokeWidth={1.5} /><span class="lbl">{t('pe.history.button')}</span>
      </button>
      <button
        class="btn"
        title={t('sch.button')} aria-pressed={sch.show}
        onclick={() => {
          sch.show = !sch.show;
          if (sch.show) sch.load();
        }}
      >
        <CalendarClock size={16} strokeWidth={1.5} /><span class="lbl">{t('sch.button')}</span>
      </button>
      <details class="more-menu">
        <summary class="btn"><Ellipsis size={16} strokeWidth={1.5} /><span class="lbl">{t('pe.more')}</span></summary>
        <!-- A click on an item closes the menu. -->
        <div class="pop items" role="presentation" onclick={(e) => { if ((e.target as Element).closest('button')) (e.currentTarget as Element).closest('details')!.open = false; }}>
      <button
        class="btn"
        aria-pressed={unit.show}
        onclick={() => {
          unit.show = !unit.show;
          if (unit.show) unit.load();
        }}
      >
        <FlaskConical size={16} strokeWidth={1.5} />{t('pe.tests.button')}
      </button>
      {#if linked}
        <button class="btn" onclick={() => saveAs()} disabled={!p.steps.length || !!problem}>
          <Save size={16} strokeWidth={1.5} />{t('pe.saveAs')}
        </button>
      {/if}
      <button class="btn" aria-pressed={showDiff} onclick={() => (showDiff = !showDiff)}>
        <Diff size={16} strokeWidth={1.5} />{t('pe.diff.button')}
      </button>
      {#if !isWf}
        <label class="profile-toggle" title={t('pe.profile.hint')}>
          <input type="checkbox" bind:checked={profileSteps} disabled={running} /> {t('pe.profile.enable')}
        </label>
      {/if}
        </div>
      </details>
      <details class="runtime-environments">
        <summary class="btn" title={t('env.title')}>{t('env.title')}: {t(`env.${profile}`)}</summary>
        <div class="pop">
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
        </div>
      </details>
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
        <button class="btn primary" onclick={runNow} disabled={!answer || !!problem || running || checking}>
          <Play size={16} strokeWidth={1.5} />{t('pe.runNow')}
        </button>
      {/if}
      <button
        class="btn save-file"
        onclick={() => (linked ? saveLinked() : saveAs())}
        disabled={(linked ? !dirty : !p.steps.length) || !!problem || saving}
        title={`${t('wf.save')}${linked ? `: ${linked.path}` : ''} (Ctrl+S)`}
      >
        <Save size={16} strokeWidth={1.5} /><span class="lbl">{t('wf.save')}</span>
      </button>
      <button class="btn" onclick={download} disabled={!answer} title={t('pe.save')}>
        <Download size={16} strokeWidth={1.5} /><span class="lbl">{t('pe.save')}</span>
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
      {/if}
    </div>
  </header>

  {#if file}
    <p class="muted small limits">
      <span class="mono">{file.path}</span>
      {#if file.closed}{t('wf.closed')}{:else if readOnly}{t('wf.readOnly')}{:else if !file.trusted}{t('wf.rowsOnly')}{/if}
      {#if savedNote}<span role="status">{t('wf.saved')}</span>{/if}
    </p>
  {/if}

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
  {:else if runResult?.state === 'awaiting-review'}
    <div class="banner neutral" role="status"><p><strong>{t('quality.waiting')}</strong></p><a class="btn" href="#/approvals">{t('quality.open')}</a>
      <button class="icon" aria-label={t('pe.close')} title={t('pe.close')} onclick={() => (runResult = null)}><X size={16} strokeWidth={1.5} /></button>
    </div>
  {:else if runResult?.problem}
    {@const rp = runResult.problem}
    {@const repair = columnRepair(rp.step, rp.message)}
    {@const from = failedAction(runResult)}
    <div class="failure">
    <button
      type="button"
      class="banner bad"
      onclick={() => {
        if (rp.step) sel = { kind: 'step', name: rp.step };
        else if (rp.hop !== null) sel = { kind: 'hop', index: rp.hop };
      }}
    >
      <TriangleAlert size={16} strokeWidth={1.5} /><span><strong>{t('pe.runFailed')}</strong>
        {#if repair}<span>{t('pe.col.missing', { step: repair.step, name: repair.name })}</span>{:else}<span class="mono">{rp.message}</span>{/if}</span>
    </button>
    {#if repair}
      {@render columnProblem(rp.step, rp.message, true)}
      <details class="raw"><summary>{t('pe.detail')}</summary><p class="mono small">{rp.message}</p></details>
    {/if}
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
    </div>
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
        {#if !limited && runId !== null}{#key runId}<OutputFiles id={runId} />{/key}{/if}
        {/if}
      </div>
      <button class="icon" aria-label={t('pe.close')} title={t('pe.close')} onclick={() => (runResult = null)}>
        <X size={16} strokeWidth={1.5} />
      </button>
    </div>
  {/if}
  {#if runResult}<ReferenceUses references={runResult.references}/>{/if}
  {#if problem && p.steps.length}
    <button
      type="button"
      class="banner bad"
      onclick={() => {
        if (problem.step) sel = { kind: 'step', name: problem.step };
        else if (problem.hop !== null) sel = { kind: 'hop', index: problem.hop };
      }}
    >
      <TriangleAlert size={16} strokeWidth={1.5} />
      {#if said}<span>{said}</span>{:else}<span class="mono">{problem.message}</span>{/if}
    </button>
    {#if said}
      <details class="problem-detail"><summary>{t('pe.detail')}</summary><p class="mono">{problem.message}</p></details>
    {/if}
  {/if}

  {#if p.steps.some((s) => s.type === 'todo')}
    <p class="draft-note" role="status">{t('pe.todo.draft')}</p>
  {/if}

  {#if findings.length && p.steps.length}
    <DesignCheck {findings} onselect={(name) => (sel = { kind: 'step', name })} />
  {/if}

  <div class="body" class:read-only={readOnly}>
    {#if !readOnly}
    <button type="button" class="btn palette-toggle" aria-expanded={paletteOpen} onclick={() => (paletteOpen = !paletteOpen)}>
      <Plus size={16} strokeWidth={1.5} />{t('pe.palette.add')}
    </button>
    <nav class="palette" class:open={paletteOpen} aria-label={t('pe.palette')}>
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
          (x) => x.role === role && x.kind === kind && !locked(x.type) && matchesAll(paletteQuery, x.type, ...stepSearchLabels(x.type, x.kind)),
        )}
        {#if shown.length}<h2>{t(`pe.role.${role}`)}</h2>{/if}
        <ul>
          {#each shown as ty (ty.type)}
            <li>
              <button type="button" draggable="true" ondragstart={(e) => e.dataTransfer?.setData(STEP_DRAG, ty.type)} onclick={() => { addStep(ty.type); paletteOpen = false; }} data-role={role}>
                <StepIcon type={ty.type} {kind} />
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
    {/if}

    <div class="stage">
      <div
        class="canvas"
        bind:this={canvas}
        role="application"
        aria-label={t('pe.canvas')}
        onpointerdown={backgroundDown}
        onwheel={wheel}
        ondragover={(e) => { if (e.dataTransfer?.types.includes(STEP_DRAG)) e.preventDefault(); }}
        ondrop={dropStep}
      >
        <div class="zoomer sheet-bg" style:width="{size[0] * zoom}px" style:height="{size[1] * zoom}px">
        <div class="plane sheet-bg" style:width="{size[0]}px" style:height="{size[1]}px" style:transform="scale({zoom})">
          {#if box}<div class="select-box" style:left="{box.x}px" style:top="{box.y}px" style:width="{box.w}px" style:height="{box.h}px"></div>{/if}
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
                  data-hop={i}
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
            <div class="canvas-note" data-note-index={i} style:left="{Math.max(0, note.x ?? 40)}px" style:top="{Math.max(0, note.y ?? 40)}px" style:width="{Math.max(120, note.width ?? 220)}px" style:height="{Math.max(80, note.height ?? 120)}px" style:background-color={noteStyle.background} style:border-color={noteStyle.border} style:box-shadow={noteStyle.shadow}>
              <div class="canvas-note-head">
                <button type="button" class="note-move" aria-label={t('pe.moveNote')} title={t('pe.moveNote')} onpointerdown={(e) => noteDown(e, i, false)} onkeydown={(e) => noteKey(e, i, false)}>⋮⋮</button>
                <span>{t('pe.canvasNote')}</span>
                <button type="button" class="note-delete" aria-label={t('pe.deleteNote')} title={t('pe.deleteNote')} onclick={() => deleteNote(i)}><X size={14} /></button>
              </div>
              <textarea aria-label={t('pe.noteText')} readonly={readOnly} value={note.text} style:color={noteStyle.foreground} style:font-family={noteStyle.fontFamily} style:font-size={noteStyle.fontSize} style:font-weight={noteStyle.fontWeight} style:font-style={noteStyle.fontStyle} oninput={(e) => setNote(i, { text: e.currentTarget.value })}></textarea>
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
              class:selected={(sel?.kind === 'step' && sel.name === s.name) || group.includes(s.name)}
              class:bad={problem?.step === s.name || stoppedAt === s.name}
              class:todo={s.type === 'todo'}
              class:running
              title={unconverted(s) ?? undefined}
              style:left="{at[0]}px"
              style:top="{at[1]}px"
              role="button"
              tabindex="0"
              onpointerdown={(e) => nodeDown(e, s.name)}
              onkeydown={(e) => {
                if (e.key === 'Enter') sel = { kind: 'step', name: s.name };
              }}
            >
              <StepIcon type={s.type} {kind} size={26} />
              {#if s.type !== 'todo' && importNotes(notes, s.name).length}
                <span class="node-warn" role="img" aria-label={t('pe.node.warn')} title={importNotes(notes, s.name).join('\n')}><TriangleAlert size={14} strokeWidth={2} /></span>
              {/if}
              <span class="node-type">{label(s.type)}</span>
              <span class="node-name" title={s.name}>{s.name}</span>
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
        </div>
        {#if !p.steps.length && !(p.canvas_notes ?? []).length}
          <div class="empty">
            <FlowArt />
            <h2>{isWf ? t('pe.empty.wfTitle') : t('pe.empty.title')}</h2>
            <p>{isWf ? t('pe.empty.wfBody') : t('pe.empty.body')}</p>
            {#if !file}
              <div class="starters">
                <button type="button" class="btn" onclick={() => { finder.show = true; finder.search(true); }}><Search size={16} strokeWidth={1.5} />{t('pe.empty.find')}</button>
                {#if !isWf}
                  {#each TEMPLATE_IDS as id (id)}
                    <button type="button" class="btn" title={t(`tpl.${id}Hint`)} onclick={() => startFrom(id)}>{t(`tpl.${id}`)}</button>
                  {/each}
                {/if}
              </div>
            {/if}
          </div>
        {/if}
      </div>
      <div class="canvas-bar">
        <p class="canvas-hint">{p.steps.length ? t('pe.connectHint') : ''}</p>
        <button type="button" class="icon" title={t('pe.zoom.out')} aria-label={t('pe.zoom.out')} onclick={() => setZoom(zoom - 0.1)} disabled={zoom <= ZOOMS[0]}><ZoomOut size={16} strokeWidth={1.5} /></button>
        <button type="button" class="zoom-now mono" title={t('pe.zoom.reset')} aria-label={t('pe.zoom.reset')} onclick={() => setZoom(1)}>{Math.round(zoom * 100)}%</button>
        <button type="button" class="icon" title={t('pe.zoom.in')} aria-label={t('pe.zoom.in')} onclick={() => setZoom(zoom + 0.1)} disabled={zoom >= ZOOMS[1]}><ZoomIn size={16} strokeWidth={1.5} /></button>
        <button type="button" class="icon" title={t('pe.zoom.fit')} aria-label={t('pe.zoom.fit')} onclick={fit}><Maximize size={16} strokeWidth={1.5} /></button>
        <button type="button" class="icon" title={t('pe.keys.title')} aria-label={t('pe.keys.title')} onclick={() => (help = true)}><Keyboard size={16} strokeWidth={1.5} /></button>
      </div>
      {#if finder.show}
        <FindPanel {finder} {openFound} {when} onclose={() => (finder.show = false)} />
      {/if}
      {#if unit.show}
        <TestsPanel {unit} {openTested} onclose={() => (unit.show = false)} />
      {/if}
      {#if sch.show}
        <SchedulesPanel {sch} {answer} {problem} {p} {isWf} {openSchedule} {when} onclose={() => (sch.show = false)} />
      {/if}
      {#if showHistory}
        <HistoryPanel {runs} {runStore} {running} {loadRuns} {openRun} {again} {when} {seconds} onclose={() => (showHistory = false)} />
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
            {@render columnProblem(pv.problem.step, pv.problem.message)}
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
      {#if group.length > 1}
        <div class="insp-head">
          <span class="kind">{t('pe.group', { n: i18n.number(group.length) })}</span>
          <button class="icon" title={t('pe.delete')} aria-label={t('pe.delete')} onclick={deleteSelection}>
            <Trash2 size={16} strokeWidth={1.5} />
          </button>
        </div>
        <button class="btn" onclick={duplicate}><Copy size={16} strokeWidth={1.5} />{t('pe.duplicateSteps')}</button>
        <ul class="group-list">
          {#each group as name (name)}<li>{name}</li>{/each}
        </ul>
      {:else if selectedStep}
        {@const s = selectedStep}
        {@const ty = typeOf.get(s.type)}
        <div class="insp-head">
          <span class="kind">{label(s.type)}</span>
          {#if !readOnly}<button class="icon" title={t('pe.delete')} aria-label={t('pe.delete')} onclick={deleteSelection}>
            <Trash2 size={16} strokeWidth={1.5} />
          </button>{/if}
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
          {#if canPreview}
          <button class="btn preview-btn" onclick={() => showPreview(s.name)} disabled={!!previewing || caching || debugActive || debugBusy || running}>
            <TableProperties size={16} strokeWidth={1.5} />{previewing === s.name
              ? t('pe.preview.loading')
              : t('pe.preview.button')}
          </button>
          <p class="muted small">{t('pe.preview.hint')}</p>
          {/if}
          {#if !file && inputOf(p, s.name)}
            <!-- Tools for finding out why, seldom needed. -->
            <details class="inspect-tools" open={debugActive || cachedInputs?.step === s.name}>
            <summary title={t('pe.inspect.hint')}>{t('pe.inspect')}</summary>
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
            </details>
          {/if}
        {:else if actionResults.get(s.name)}
          {@const ar = actionResults.get(s.name)!}
          <p class="action-result mono" class:neg={!ar.ok}>{ar.message}</p>
        {/if}
        <fieldset class="step-settings" disabled={debugActive || debugBusy || locked(s.type)} onfocusin={rememberField}>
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
        {#if s.type === 'todo'}
          <p class="step-note bad" role="note">{t('pe.todo.why')} {unconverted(s)}</p>
        {:else}
          {#each importNotes(notes, s.name) as note, i (i)}
            <p class="step-note" role="note">{note}</p>
          {/each}
        {/if}
        {#if stoppedAt === s.name}
          {@const failed = scriptLine(s, runResult?.problem?.message ?? preview?.problem?.message ?? '')}
          {#if failed}
            <p class="step-note bad" role="alert">{t('pe.js.line', { n: failed.line })}<br /><code>{failed.text}</code></p>
          {/if}
        {/if}
        {#each stepNotes(s) as note (note)}
          <p class="step-note" role="note">{t(note)}</p>
        {/each}
        {#if inputOf(p, s.name) && s.type !== 'calc' && s.type !== 'join' && s.type !== 'lookup' && !COLUMN_STEPS[s.type]}
          {@const columns = incoming[s.name]}
          <div class="column-pick">
            {#if columns}
              <p class="muted small">{t('pe.col.hint')}</p>
              <div class="chips">
                {#each columns as c (c.name)}
                  <button type="button" class="chip mono" title={c.type} onmousedown={(e) => e.preventDefault()} onclick={() => insertColumn(c.name)}>{c.name}</button>
                {/each}
              </div>
            {:else}
              <button type="button" class="link" disabled={readingColumns === s.name} onclick={() => readColumns(s.name)}>{t('pe.col.read')}</button>
            {/if}
            {#if incomingError[s.name]}<p class="err small">{incomingError[s.name]}</p>{/if}
          </div>
        {/if}
        {#if s.type === 'unit-convert'}{#key s.name}<UnitCatalog from={fieldValue(s.name,'from')} to={fieldValue(s.name,'to')} onapply={fields=>setFields(s.name,fields)}/>{/key}{/if}
        {#if s.type === 'calc'}
          {@const upstream = p.steps.find((step) => step.name === inputOf(p, s.name))}
          {#if upstream && (upstream.type === 'join' || upstream.type === 'lookup')}
            {#key upstream.name}
              <JoinLookupMap type={upstream.type} name={upstream.name}
                fields={Object.fromEntries(upstream.fields.map((f) => [f.key, f.value]))}
                {...joinColumns(upstream)}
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
              {...joinColumns(s)}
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
        {#if s.type}
        {@const keys = [...new Set([...(ty?.keys ?? []), ...s.fields.map((f) => f.key), ...(p.setting_notes ?? []).filter((note) => note.step === s.name).map((note) => note.key)])]}
        {@const first = (k: string) => isMain(s.type, k) || filledAtPick.has(k) || (problem?.step === s.name && (problem.key === k || problem.message.includes(`\`${k}\``)))}
        {@const main = keys.filter((k) => k !== 'note' && first(k))}
        {@const rest = keys.filter((k) => k !== 'note' && !first(k))}
        {#snippet setting(k: string)}
          {@const v = fieldValue(s.name, k)}
          {@const kind = fieldKind(s.type, k)}
          {@const plain = plainString(v)}
          {@const bad = problem?.step === s.name && (problem.key === k || problem.message.includes(`\`${k}\``))}
          {#if k === 'condition' && s.type === 'filter' && (plain !== null || !v.trim())}
            {#key s.name}
              <ConditionEditor
                step={s.name}
                value={plain ?? ''}
                columns={incoming[s.name] ?? null}
                reading={readingColumns === s.name}
                onread={() => readColumns(s.name)}
                onchange={(x) => setField(s.name, k, x ? tomlString(x) : '')}
              />
            {/key}
          {/if}
          {#if k === 'columns' && s.type === 'sort'}
            {#key s.name}
              <SortEditor
                value={v}
                columns={incoming[s.name] ?? null}
                reading={readingColumns === s.name}
                onread={() => readColumns(s.name)}
                onchange={(x) => setField(s.name, k, x)}
              />
            {/key}
          {:else if k === 'group' && (s.type === 'group-by' || s.type === 'group-by-all')}
            {#key s.name}
              <GroupByEditor
                group={v}
                aggregates={fieldValue(s.name, 'aggregates')}
                columns={incoming[s.name] ?? null}
                reading={readingColumns === s.name}
                onread={() => readColumns(s.name)}
                onchange={(values) => setFields(s.name, values)}
              />
            {/key}
          {/if}
          <div class="setting">
          <label class="field" class:bad class:step-description={k === 'note'}>
            <span class="setting-name">
              {#if k === 'note'}{t('pe.description')}{:else}
                {settingLabel(s.type, k, i18n.locale)}
                {#if settingLabel(s.type, k, i18n.locale) !== k}<span class="key mono">{k}</span>{/if}
              {/if}
            </span>
            {#if k === 'note' && (plain !== null || !v.trim())}
              <textarea class="input" rows="3" value={plain ?? ''} onchange={(e) => {
                const text = e.currentTarget.value;
                setField(s.name, k, text ? tomlString(text) : '');
              }}></textarea>
            {:else if k === 'sql' && s.type === 'sql' && !isWf && (plain !== null || !v.trim())}
              <textarea class="input mono" rows="8" spellcheck="false" value={plain ?? ''} onchange={(e) => {
                const text = e.currentTarget.value;
                setField(s.name, k, text ? tomlString(text) : '');
              }}></textarea>
            {:else if choices(s.type, k) && (plain !== null || !v.trim())}
              {@const options = choices(s.type, k)!}
              <select
                class="select mono"
                value={plain ?? ''}
                onchange={(e) => {
                  const x = e.currentTarget.value;
                  setField(s.name, k, x ? tomlString(x) : '');
                }}
              >
                <option value="">{t('pe.unset')}</option>
                {#each plain && !options.includes(plain) ? [plain, ...options] : options as o (o)}
                  <option value={o}>{i18n.has(`choice.${s.type}.${k}.${o}`)?t(`choice.${s.type}.${k}.${o}`):o}</option>
                {/each}
              </select>
            {:else if SUGGESTIONS[k] && (plain !== null || !v.trim())}
              <input
                class="input mono"
                list="suggest-{k}"
                value={plain ?? ''}
                onchange={(e) => {
                  const x = e.currentTarget.value;
                  setField(s.name, k, x ? tomlString(x) : '');
                }}
              />
              <datalist id="suggest-{k}">
                {#each SUGGESTIONS[k] as o (o)}<option value={o}></option>{/each}
              </datalist>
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
            {:else if (k === 'file' || k === 'folder') && (plain !== null || !v.trim())}
              <div class="pick-row">
                <input
                  class="input"
                  value={plain ?? ''}
                  onchange={(e) => {
                    const x = e.currentTarget.value;
                    setField(s.name, k, x ? tomlString(x) : '');
                  }}
                />
                <button
                  type="button"
                  class="btn"
                  title={t(k === 'folder' ? 'pick.folder' : 'pick.file')}
                  aria-label={t(k === 'folder' ? 'pick.folder' : 'pick.file')}
                  onclick={() => (picking = { step: s.name, key: k, value: plain ?? '' })}
                  hidden={!!file && !access.me?.admin}
                >
                  <FolderOpen size={16} strokeWidth={1.5} />
                </button>
              </div>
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
          {#if k === 'sql' && s.type === 'sql' && !isWf}<p class="muted small">{t('pe.sql.hint')}</p>{/if}
          {#if k !== 'note'}
            <details class="setting-note" data-setting-key={k} open={!!settingNote(s.name, k)}>
              <summary title={t('pe.settingDescription', { key: k })}>
                <MessageSquareText size={13} strokeWidth={1.5} />
                <span class="visually-hidden">{t('pe.settingDescription', { key: k })}</span>
              </summary>
              <textarea class="input" rows="2" aria-label={t('pe.settingDescription', { key: k })} value={settingNote(s.name, k)} onchange={(e) => setSettingNote(s.name, k, e.currentTarget.value)}></textarea>
            </details>
          {/if}
          </div>
        {/snippet}
        {#each main as k (k)}{@render setting(k)}{/each}
        {#if keys.includes('note')}{@render setting('note')}{/if}
        {#if rest.length}
          <details class="more-settings" bind:open={moreSettings}>
            <summary>{t('pe.moreSettings', { n: i18n.number(rest.length) })}</summary>
            <div class="more-body">
              {#each rest as k (k)}{@render setting(k)}{/each}
            </div>
          </details>
        {/if}
        {/if}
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
        {#if draft.kind === 'snowflake'}
          <label class="field">
            <span>{t('pe.db.snowflakeName')}</span>
            <input class="input mono" bind:value={draft.connection} autocomplete="off" spellcheck="false" />
            <span class="muted small">{t('pe.db.snowflakeNote')}</span>
          </label>
        {:else if draft.kind === 'sqlite'}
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
          {#if draft.kind !== 'sqlite' && draft.kind !== 'snowflake'}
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
          {#if !file}<button class="btn" onclick={testConnection} disabled={testing}>
            <Database size={16} strokeWidth={1.5} />{testing ? t('pe.db.testing') : t('pe.db.test')}
          </button>{/if}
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
          {#if !readOnly}<button class="icon" title={t('pe.delete')} aria-label={t('pe.delete')} onclick={deleteSelection}>
            <Trash2 size={16} strokeWidth={1.5} />
          </button>{/if}
        </div>
        <p class="hop-ends">{selectedHop.from} → {selectedHop.to}</p>
        <label class="field">
          <span>{t(isWf ? 'pe.routeWf' : 'pe.route')}</span>
          <select
            class="select"
            disabled={readOnly}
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
          <input class="input" disabled={readOnly} bind:value={p.name} placeholder={t(isWf ? 'pe.untitledWf' : 'pe.untitled')} />
        </label>
        <label class="field">
          <span>{t('pe.description')}</span>
          <textarea
            class="input"
            rows="2"
            disabled={readOnly}
            value={p.description ?? ''}
            onchange={(e) => (p.description = (e.currentTarget as HTMLTextAreaElement).value || null)}
          ></textarea>
        </label>
        <label class="field">
          <span>{t('lib.tags')}</span>
          <input
            class="input"
            disabled={readOnly}
            value={(p.tags ?? []).join(', ')}
            placeholder={t('lib.tags.example')}
            onchange={(e) => (p.tags = readTags((e.currentTarget as HTMLInputElement).value))}
          />
        </label>
        <fieldset class="step-settings" disabled={readOnly || (!!file && !file.trusted)}>
        <h2>{t('pe.db.title')}</h2>
        {#each conns as c (c.name)}
          <button class="conn" onclick={() => editConnection(c)}>
            <Database size={16} strokeWidth={1.5} />
            <span class="conn-name mono">{c.name}</span>
            <span class="conn-where mono">{DB_LABEL[c.kind]} · {c.kind === 'sqlite' ? c.file : c.kind === 'snowflake' ? c.connection : `${c.host}/${c.database}`}</span>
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
        </fieldset>
        {#if !isWf}
          {@const functions = p.functions ?? []}
          {@const files = p.function_files ?? []}
          <fieldset class="step-settings" disabled={readOnly}>
            <h2>{t('pe.fn.title')}</h2>
            <p class="muted small">{t('pe.fn.hint')}</p>
            {#each functions as [name, body], i (i)}
              <div class="param">
                <input
                  class="input mono"
                  aria-label={t('pe.fn.name')}
                  placeholder="tax(amount)"
                  value={name}
                  onchange={(e) => (p.functions = functions.map((f, j) => (j === i ? [e.currentTarget.value, body] : f)))}
                />
                <input
                  class="input mono"
                  aria-label={t('pe.fn.body')}
                  placeholder="round(amount * 1.1)"
                  value={body}
                  onchange={(e) => (p.functions = functions.map((f, j) => (j === i ? [name, e.currentTarget.value] : f)))}
                />
                <button class="icon" aria-label={t('pe.fn.remove', { name })} onclick={() => (p.functions = functions.filter((_, j) => j !== i))}>
                  <X size={16} strokeWidth={1.5} />
                </button>
              </div>
            {/each}
            <button class="link" onclick={() => (p.functions = [...functions, ['', '']])}>
              <Plus size={14} strokeWidth={1.5} />{t('pe.fn.add')}
            </button>
          </fieldset>
          <fieldset class="step-settings" disabled={readOnly || (!!file && !file.trusted)}>
            <p class="muted small">{t('pe.fn.files')}</p>
            {#each files as path, i (i)}
              <div class="param one">
                <input
                  class="input mono"
                  aria-label={t('pe.fn.file')}
                  placeholder="../common/functions.toml"
                  value={path}
                  onchange={(e) => (p.function_files = files.map((f, j) => (j === i ? e.currentTarget.value : f)))}
                />
                <button class="icon" aria-label={t('pe.fn.fileRemove', { name: path })} onclick={() => (p.function_files = files.filter((_, j) => j !== i))}>
                  <X size={16} strokeWidth={1.5} />
                </button>
              </div>
            {/each}
            <button class="link" onclick={() => (p.function_files = [...files, ''])}>
              <Plus size={14} strokeWidth={1.5} />{t('pe.fn.fileAdd')}
            </button>
          </fieldset>
        {/if}
        {#if answer && !problem}
          <p class="muted small run">{t('pe.run', { file: fileName(p) })}</p>
        {/if}
      {/if}

      {#if notes.length}
        <section class="notes">
          <h2>{t('pe.notes')}</h2>
          <p class="muted small"><a href="#/output-compare">{t('pe.notes.compare')}</a></p>
          <ul>
            {#each notes as n, i (i)}<li>{n}</li>{/each}
          </ul>
        </section>
      {/if}
    </aside>
  </div>

  {#if help}
    <ShortcutsHelp onclose={() => (help = false)} />
  {/if}

  {#snippet columnProblem(step: string | null, message: string, said = false)}
    {@const c = columnRepair(step, message)}
    {#if c}
      <div class="column-problem">
        {#if !said}<span>{t('pe.col.missing', { step: c.step, name: c.name })}</span>{/if}
        {#if c.fields}
          <button type="button" class="btn sm" onclick={() => applyRepair(c.step, c.fields!)}>{t('pe.col.fix', { to: c.meant! })}</button>
        {/if}
        <span class="muted small">{t('pe.col.list', { names: c.columns.join(', ') })}</span>
      </div>
    {/if}
  {/snippet}

  {#if naming}
    <SaveAsDialog initial={fileName(p)} onsave={writeNew} onclose={() => named(false)} />
  {/if}

  {#if question}
    <ConfirmDialog message={question.message} items={question.items} choices={question.choices} onpick={question.answer} />
  {/if}

  {#if picking}
    {@const target = picking}
    <FilePicker
      folders={target.key === 'folder'}
      start={target.value}
      onpick={(path) => {
        setField(target.step, target.key, tomlString(path));
        picking = null;
      }}
      onclose={() => (picking = null)}
    />
  {/if}

  {#if showAi}
    <AiChat
      pipeline={() => $state.snapshot(p)}
      selected={selectedStep?.name ?? null}
      onapply={(next) => {
        update(next);
        sel = null;
        preview = null;
      }}
      onclose={() => (showAi = false)}
    />
  {/if}
</section>

<style>
  /* Keep the canvas and toolbar clear of the chat drawer where there is room. */
  @media (min-width: 1100px) {
    .editor.with-ai {
      padding-right: 428px;
    }
  }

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
  .more-menu, .runtime-environments { position: relative; }
  .more-menu > summary, .runtime-environments > summary { list-style: none; cursor: pointer; white-space: nowrap; }
  .more-menu > summary::-webkit-details-marker, .runtime-environments > summary::-webkit-details-marker { display: none; }
  .pop { position: absolute; right: 0; top: calc(100% + 4px); z-index: 10; min-width: 220px; max-height: 70vh; overflow: auto; padding: 8px; border: 1px solid var(--line-strong); border-radius: var(--r-card); background: var(--card); box-shadow: var(--shadow-sm); }
  .pop.items { display: flex; flex-direction: column; gap: 4px; }
  .pop.items .btn { justify-content: flex-start; border-color: transparent; box-shadow: none; }
  .runtime-environments .pop { width: min(360px, 80vw); }
  /* On narrower screens these buttons keep only their icon. */
  @media (max-width: 1919px) {
    .actions .btn .lbl { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
    .actions > .btn:has(.lbl), .actions .more-menu > .btn { width: 36px; padding: 0; justify-content: center; }
    .editor.with-ai .actions { flex-wrap: wrap; }
    /* The name stays readable; the file's path is in the tooltip. */
    .file-state .path { display: none; }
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
  .btn.icon-only,
  .stage > :global(.history .btn.icon-only) {
    width: 36px;
    padding: 0;
    justify-content: center;
  }

  .btn[disabled],
  .stage > :global(.history .btn[disabled]) {
    opacity: 0.5;
    cursor: default;
  }
  .btn[aria-pressed='true'],
  .stage > :global(.history .btn[aria-pressed='true']) {
    background: var(--raised);
    border-color: var(--line-strong);
  }

  .step-note { margin: 0; padding: 8px 10px; border-left: 3px solid var(--caution); background: var(--raised); font-size: 12px; }
  .problem-detail { margin: -2px 0 0; padding: 0 12px; font-size: 12px; color: var(--muted); }
  .problem-detail p { margin: 4px 0; white-space: pre-wrap; }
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
  .palette button :global(.step-icon) {
    color: var(--text-2);
  }
  .palette button[data-role='input'],
  .palette button[data-role='output'],
  .node[data-role='input'],
  .node[data-role='output'] {
    --icon-mark: var(--accent);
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
  .setting { position: relative; }
  .zoomer { overflow: hidden; }
  .plane { transform-origin: 0 0; }
  .select-box { position: absolute; z-index: 5; border: 1px dashed var(--accent); background: var(--accent-soft); opacity: 0.6; pointer-events: none; }
  .canvas-bar { display: flex; align-items: center; gap: 2px; }
  .canvas-bar .canvas-hint { flex: 1; min-width: 0; }
  .canvas-bar .icon:disabled { opacity: 0.4; cursor: default; }
  .zoom-now { min-width: 48px; height: 32px; border: 0; border-radius: var(--r-control); background: none; color: var(--text-2); font-size: 12px; cursor: pointer; }
  .zoom-now:hover { background: var(--raised); }
  .group-list { margin: 0; padding-left: 18px; font-size: 13px; overflow-wrap: anywhere; }
  .pick-row { display: flex; gap: 4px; }
  .pick-row .btn { flex: none; width: 36px; padding: 0; justify-content: center; }
  .setting-name { padding-right: 24px; }
  .setting .key { margin-left: 4px; font-size: 11px; color: var(--muted); }
  .setting-note { font-size: 12px; color: var(--text-2); }
  .setting-note summary { position: absolute; top: 0; right: 0; display: inline-flex; padding: 2px 4px; border-radius: var(--r-control); color: var(--muted); cursor: pointer; list-style: none; }
  .setting-note summary::-webkit-details-marker { display: none; }
  .setting-note summary:hover, .setting-note[open] summary { color: var(--text); background: var(--raised); }
  .more-settings { border-top: 1px solid var(--line); padding-top: 8px; }
  .more-settings > summary { cursor: pointer; font-size: 13px; font-weight: 500; }
  .more-body { display: flex; flex-direction: column; gap: 12px; margin-top: 12px; }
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
  .edge.bad .line,
  .stage > :global(.history .edge.bad .line) {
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
    padding: 10px 14px 10px 12px;
    display: grid;
    grid-template-columns: 26px minmax(0, 1fr);
    align-content: center;
    gap: 2px 10px;
    border-radius: var(--r-card);
    border: 1px solid var(--line-strong);
    background: var(--card);
    box-shadow: var(--shadow-sm);
    cursor: grab;
    user-select: none;
    transition: border-color var(--fast) var(--ease);
  }
  .node > :global(.step-icon) {
    grid-row: 1 / span 2;
    align-self: center;
    color: var(--text-2);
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
  .node.todo {
    border: 2px dashed var(--negative);
    background: color-mix(in srgb, var(--negative) 10%, var(--card));
  }
  .node-warn { position: absolute; top: -8px; right: -8px; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; border: 1px solid var(--caution); background: var(--card); color: var(--caution); }
  .step-note.bad { border-left-color: var(--negative); white-space: pre-wrap; }
  .step-note code { font-family: var(--mono, monospace); }
  .draft-note { margin: 0; padding: 8px 12px; border-left: 3px solid var(--negative); background: var(--raised); font-size: 13px; }
  .node.bad,
  .stage > :global(.history .node.bad) {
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
  .neg,
  .stage > :global(.history .neg) {
    color: var(--negative);
  }
  .stage > :global(.history .pos) {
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
  .stage > :global(.history .out-states [data-state='written'] .small),
  .stage > :global(.history .out-line [data-state='written']) {
    color: var(--positive);
  }
  .out-states [data-state='rolled-back'] .small,
  .stage > :global(.history .out-states [data-state='rolled-back'] .small) {
    color: var(--muted);
  }
  .out-states [data-state='not-uploaded'] .small,
  .stage > :global(.history .out-states [data-state='not-uploaded'] .small),
  .stage > :global(.history .out-line [data-state='not-uploaded']) {
    color: var(--negative);
  }
  .stage > :global(.history .recovered) {
    display: block;
  }
  .stage > :global(.history .test-mark) {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .stage > :global(.history .failures) {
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
  .column-problem {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 4px 2px;
    font-size: 14px;
  }

  .column-pick .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    max-height: 96px;
    overflow: auto;
  }

  .column-pick p {
    margin: 0 0 4px;
  }

  .chip {
    padding: 2px 8px;
    border: 1px solid var(--line-strong);
    border-radius: 999px;
    background: var(--card);
    color: var(--text);
    font-size: 12px;
    cursor: pointer;
  }

  .chip:hover {
    border-color: var(--accent);
  }

  .starters {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 12px;
    pointer-events: auto;
  }

  .file-state {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
    font-size: 13px;
    color: var(--muted);
  }

  .file-state .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 16ch;
  }

  .unsaved {
    color: var(--text);
    white-space: nowrap;
  }

  .empty > :global(.flow-art) {
    justify-self: center;
    margin-bottom: 16px;
  }
  .empty h2 {
    font-size: 20px;
    font-weight: 600;
  }
  .empty p {
    color: var(--text-2);
    max-width: 32rem;
    margin-inline: auto;
  }

  .preview,
  .stage > :global(.history.preview) {
    display: flex;
    flex-direction: column;
    min-height: 0;
    max-height: 42%;
    border-radius: var(--r-card);
    border: 1px solid var(--line);
    background: var(--card);
  }
  /* The schedule form needs more room than a list of rows. */
  .stage > :global(.history.schedules:has(form)) {
    max-height: 78%;
  }
  .preview header,
  .stage > :global(.history.preview header),
  .tabs,
  .foot {
    flex-shrink: 0;
  }
  .preview header,
  .stage > :global(.history.preview header) {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 8px 8px 16px;
    border-bottom: 1px solid var(--line);
  }
  .preview h2,
  .stage > :global(.history.preview h2) {
    font-size: 14px;
    font-weight: 600;
  }
  .preview .stale,
  .stage > :global(.history.preview .stale) {
    font-size: 12px;
    color: var(--caution);
  }
  .preview .spacer,
  .stage > :global(.history.preview .spacer) {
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
  .rows,
  .stage > :global(.history .rows) {
    overflow: auto;
    min-height: 0;
  }
  .note,
  .stage > :global(.history .note) {
    padding: 16px;
    color: var(--text-2);
  }
  .note.bad,
  .stage > :global(.history .note.bad) {
    color: var(--negative);
  }
  .foot {
    padding: 6px 16px;
    border-top: 1px solid var(--line);
    font-size: 12px;
    color: var(--muted);
  }
  .data,
  .stage > :global(.history .data) {
    border-collapse: separate;
    border-spacing: 0;
    min-width: 100%;
    font-size: 13px;
  }
  .data th,
  .stage > :global(.history .data th),
  .data td,
  .stage > :global(.history .data td) {
    padding: 0 12px;
    height: 32px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
    text-align: left;
    max-width: 280px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .data thead th,
  .stage > :global(.history .data thead th) {
    position: sticky;
    top: 0;
    z-index: 1;
    height: 44px;
    background: var(--raised);
    font-weight: 500;
    border-bottom: 1px solid var(--line-strong);
  }
  .data .ln,
  .stage > :global(.history .data .ln) {
    position: sticky;
    left: 0;
    width: 1%;
    color: var(--muted);
    font-size: 12px;
    text-align: right;
    background: var(--card);
    border-right: 1px solid var(--line);
  }
  .data thead .ln,
  .stage > :global(.history .data thead .ln) {
    z-index: 2;
    background: var(--raised);
  }
  .data td.null,
  .stage > :global(.history .data td.null) {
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
  .banner .icon,
  .stage > :global(.history .banner .icon) {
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
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
  }
  /* Everything about a failed run in one box. */
  .failure {
    display: grid;
    justify-items: start;
    gap: 8px;
    padding: 10px 16px;
    border-radius: var(--r-card);
    background: var(--negative-soft);
  }
  .failure .banner {
    padding: 0;
    background: none;
  }
  .failure .column-problem {
    padding: 0;
  }
  .failure .run-state {
    justify-self: stretch;
    padding: 0;
    border: 0;
  }
  .raw summary {
    cursor: pointer;
    color: var(--muted);
    font-size: 12px;
  }
  .raw p {
    margin: 4px 0 0;
    overflow-wrap: anywhere;
  }
  .stage > :global(.history.history .what) {
    max-width: 240px;
  }
  .stage > :global(.history.history .data th),
  .stage > :global(.history.history .data td) {
    padding: 0 10px;
  }
  .stage > :global(.history.history .what span) {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .stage > :global(.history.history .num) {
    text-align: right;
  }
  .stage > :global(.history .state) {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
  }
  .stage > :global(.history .state[data-state='ok']) {
    color: var(--positive);
  }
  .stage > :global(.history .state[data-state='bad']) {
    color: var(--negative);
  }
  .stage > :global(.history .state[data-state='running']) {
    color: var(--accent);
  }
  .stage > :global(.history .acts) {
    white-space: nowrap;
  }
  .stage > :global(.history .sch-form) {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 12px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--line);
  }
  .stage > :global(.history .sch-form .field) {
    min-width: 120px;
  }
  .stage > :global(.history .sch-form .days) {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .stage > :global(.history .days legend) {
    padding: 0;
    margin-bottom: 4px;
  }
  .stage > :global(.history .day),
  .check,
  .stage > :global(.history .check) {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 13px;
    color: var(--text);
  }
  .stage > :global(.history .sch-acts) {
    display: flex;
    gap: 8px;
    margin-left: auto;
  }
  .stage > :global(.history .caution) {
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
  .stage > :global(.history .acts .link + .link) {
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
  .stage > :global(.history.find h2) {
    white-space: nowrap;
  }
  .stage > :global(.history .find-q) {
    flex: 0 1 280px;
    min-width: 120px;
    height: 32px;
  }
  .stage > :global(.history.find header .mono) {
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
  .runtime-environments p { font-size: .8125rem; margin: 8px 0; }
  .runtime-environments h2 { font-size: .9rem; margin: 12px 0 6px; }
  .env-select, .env-values label { display: grid; gap: 4px; }
  .env-values { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(220px, 100%), 1fr)); gap: 8px; }
  .profile-toggle { display: inline-flex; align-items: center; gap: 4px; font-size: .8125rem; }
  .body.read-only { grid-template-columns: minmax(0, 1fr) 320px; }
  .limits { margin: 0; }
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
  .inspect-tools > summary { cursor: pointer; font-size: 13px; font-weight: 500; padding: 4px 0; }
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

  .icon,
  .stage > :global(.history .icon) {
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
  .icon:hover,
  .stage > :global(.history .icon:hover) {
    background: var(--raised);
    color: var(--negative);
  }

  .field,
  .stage > :global(.history .field) {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--text-2);
  }
  .field.bad .input,
  .stage > :global(.history .field.bad .input),
  .field.bad .select,
  .stage > :global(.history .field.bad .select) {
    border-color: var(--negative);
  }

  .input,
  .stage > :global(.history .input) {
    width: 100%;
    min-width: 0;
    height: 36px;
    padding: 0 12px;
    border-radius: var(--r-control);
    border: 1px solid var(--line-strong);
    background: var(--card);
    color: var(--text);
  }
  textarea.input,
  .stage > :global(.history textarea.input) {
    height: auto;
    padding: 8px 12px;
    resize: vertical;
  }
  .raw {
    font-size: 12px;
  }
  .field .select,
  .stage > :global(.history .field .select) {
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

  .param.one {
    grid-template-columns: 1fr auto;
  }

  /* shadcn ghost button, small. */
  .link,
  .stage > :global(.history .link) {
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
  .link:hover,
  .stage > :global(.history .link:hover) {
    background: var(--raised);
  }

  .hop-ends {
    font-size: 14px;
    overflow-wrap: anywhere;
  }

  .muted,
  .stage > :global(.history .muted) {
    color: var(--muted);
  }
  .small,
  .stage > :global(.history .small) {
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

  .palette-toggle {
    display: none;
  }

  @media (max-width: 1100px) {
    .editor {
      height: auto;
    }
    .body,
    .body.read-only {
      grid-template-columns: 1fr;
    }
    .canvas {
      height: 520px;
    }
  }

  /* After the rules above, so that it wins on a phone. */
  @media (max-width: 700px) {
    .palette-toggle {
      display: inline-flex;
      justify-content: center;
    }
    .palette:not(.open) {
      display: none;
    }
    .palette.open {
      max-height: 55vh;
      overflow: auto;
    }
    .canvas {
      height: 55vh;
    }
  }
</style>
