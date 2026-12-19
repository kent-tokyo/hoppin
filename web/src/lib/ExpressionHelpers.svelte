<script lang="ts">
  import { i18n } from './i18n.svelte';

  interface Props {
    name: string;
    expression: string;
    onchange: (expression: string) => void;
  }
  let { name, expression, onchange }: Props = $props();
  const t = i18n.t;
  let fallback = $state('');
  let condition = $state('');

  function fillNull() {
    if (fallback.trim() && expression.trim()) {
      onchange(`coalesce((${expression}), (${fallback}))`);
    }
  }
  function branch() {
    if (condition.trim() && fallback.trim() && expression.trim()) {
      onchange(`case when (${condition}) then (${expression}) else (${fallback}) end`);
    }
  }
</script>

<details>
  <summary>{t('pe.expr.rules')}</summary>
  <div class="rules">
    <label>
      {t('pe.expr.fallback')}
      <input class="input mono" aria-label="{name}: {t('pe.expr.fallback')}" bind:value={fallback}
        placeholder="'—'" />
    </label>
    <button class="link" onclick={fillNull} disabled={!fallback.trim() || !expression.trim()}>
      {t('pe.expr.fillNull')}
    </button>
    <label>
      {t('pe.expr.condition')}
      <input class="input mono" aria-label="{name}: {t('pe.expr.condition')}" bind:value={condition}
        placeholder="amount > 0" />
    </label>
    <button class="link" onclick={branch} disabled={!condition.trim() || !fallback.trim() || !expression.trim()}>
      {t('pe.expr.branch')}
    </button>
    <span class="note">{t('pe.expr.ruleHint')}</span>
  </div>
</details>

<style>
  details { margin-top: 4px; font-size: .8125rem; }
  summary { cursor: pointer; color: var(--accent); }
  .rules { display: flex; flex-direction: column; gap: 4px; padding-top: 4px; }
  label { display: flex; flex-direction: column; gap: 2px; }
  .link { border: 0; padding: 0; background: none; color: var(--accent); text-align: left; cursor: pointer; }
  .link:disabled { color: var(--muted); cursor: default; }
  .note { color: var(--muted); }
</style>
