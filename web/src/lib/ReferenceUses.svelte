<script lang="ts">
import {i18n} from './i18n.svelte';import type {ReferenceUse} from './referenceData';
let {references=[]}:{references?:ReferenceUse[]}=$props();const t=i18n.t;
</script>
{#if references.length}<details class="references"><summary>{t('ref.used')} ({references.length})</summary><ul>{#each references as v}<li><strong>{v.reference} · {v.version}</strong> — {v.pipeline} / {v.step}<span>{v.scope.join(' / ')}</span><span>{t(v.complete&&v.verified?'ref.complete':'ref.incomplete')} · {i18n.number(v.rows)} {t('ref.rows')}</span><code>SHA-256: {v.sha256}</code></li>{/each}</ul></details>{/if}
<style>.references{margin:.75rem 0;max-width:100%;font-size:.85rem}.references summary{cursor:pointer}.references ul{padding-left:1.2rem}.references li{margin:.5rem 0;overflow-wrap:anywhere}.references span,.references code{display:block}.references code{white-space:normal}</style>
