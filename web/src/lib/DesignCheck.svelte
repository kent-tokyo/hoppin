<script lang="ts">
  import { Info, TriangleAlert } from '@lucide/svelte';
  import { findingText } from './designCheck';
  import { i18n } from './i18n.svelte';
  import type { Finding } from './pipeline';

  let { findings, onselect }: { findings: Finding[]; onselect: (name: string) => void } = $props();

  const t = i18n.t;
  const warnings = $derived(findings.filter((f) => f.level === 'warning').length);
  const notes = $derived(findings.length - warnings);
</script>

<!-- Open for warnings; notes alone stay folded until asked for. -->
<details class="design" open={warnings > 0} data-level={warnings ? 'warning' : 'note'}>
  <summary>
    {#if warnings}<TriangleAlert size={16} strokeWidth={1.5} />{:else}<Info size={16} strokeWidth={1.5} />{/if}
    <strong>{t('dc.title')}</strong>
    {#if warnings}<span>{t('dc.warnings', { n: i18n.number(warnings) })}</span>{/if}
    {#if notes}<span class="muted">{t('dc.notes', { n: i18n.number(notes) })}</span>{/if}
    <span class="muted small hint">{t('dc.hint')}</span>
  </summary>
  <ul>
    {#each findings as f (f.code + '\n' + f.at + '\n' + f.message)}
      <li>
        <button type="button" onclick={() => onselect(f.at)}>
          <span class="tag small" data-level={f.level}>{t(`dc.${f.level}`)}</span>
          <span>
            {findingText(f)}
            {#if f.changed}<strong class="changed">{t('dc.changed')}</strong>{/if}
          </span>
        </button>
      </li>
    {/each}
  </ul>
</details>

<style>
  .design {
    border: 1px solid var(--line);
    border-radius: var(--r-card);
    font-size: 13px;
  }
  summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    padding: 10px 14px;
    cursor: pointer;
  }
  .hint {
    margin-left: auto;
  }
  ul {
    max-height: 220px;
    margin: 0;
    padding: 0 6px 6px;
    overflow-y: auto;
    list-style: none;
  }
  li button {
    display: flex;
    gap: 10px;
    align-items: baseline;
    width: 100%;
    padding: 6px 8px;
    border: 0;
    border-radius: var(--r-control);
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  li button:hover {
    background: var(--raised);
  }
  .changed {
    display: block;
    color: var(--caution);
  }
  .tag {
    flex: none;
    color: var(--muted);
  }
  .tag[data-level='warning'] {
    color: var(--caution);
    font-weight: 600;
  }
  .design[data-level='warning'] summary :global(svg) {
    color: var(--caution);
  }
</style>
