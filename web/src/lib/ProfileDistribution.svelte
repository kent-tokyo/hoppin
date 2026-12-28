<script lang="ts">
  import type { ProfileColumn } from './api';
  import { i18n } from './i18n.svelte';
  let { column:c }: {column:ProfileColumn}=$props();
  const t=i18n.t;
  const peak=$derived(Math.max(1,...c.histogram.map(b=>b.count)));
  const frequencyPeak=$derived(Math.max(1,...c.top_values.map(b=>b.count)));
  function value(n:number|null):string {return n===null?'—':new Intl.NumberFormat(i18n.locale,{maximumSignificantDigits:6}).format(n);}
</script>
<div class="distribution">
  <h3>{c.column}</h3>
  <dl>{#each [['min',c.min],['q1',c.q1],['median',c.median],['q3',c.q3],['max',c.max],['mean',c.mean],['stddev',c.stddev]] as [key,n]}<div><dt>{t(`profile.${key}`)}</dt><dd>{value(n as number|null)}</dd></div>{/each}</dl>
  {#if c.histogram.length}
    <figure><figcaption>{t('profile.histogram')} ({i18n.number(c.numeric_count)})</figcaption>
      <svg viewBox="0 0 360 110" role="img" aria-label={`${c.column}: ${t('profile.histogram')}`}>
        {#each c.histogram as bin,i}<rect x={i*360/c.histogram.length+2} y={100-bin.count/peak*95} width={360/c.histogram.length-4} height={bin.count/peak*95}><title>{value(bin.lower)} – {value(bin.upper)}: {bin.count}</title></rect>{/each}
        <path d="M 0 101 H 360" />
      </svg><div class="ends"><span>{value(c.min)}</span><span>{value(c.max)}</span></div>
    </figure>
    <details><summary>{t('profile.binCounts')}</summary><div class="scroll"><table><thead><tr><th>{t('profile.lower')}</th><th>{t('profile.upper')}</th><th>{t('profile.count')}</th></tr></thead><tbody>{#each c.histogram as bin}<tr><td>{value(bin.lower)}</td><td>{value(bin.upper)}</td><td>{bin.count}</td></tr>{/each}</tbody></table></div></details>
  {/if}
  <h4>{t('profile.frequencies')}</h4>
  <ul>{#each c.top_values as f}<li><span class="text">{f.value}{f.truncated?'…':''}</span><span class="bar" style:width={`${f.count/frequencyPeak*100}%`}></span><span>{i18n.number(f.count)}</span></li>{/each}</ul>
  <p>{t('profile.other')}: {i18n.number(c.other_count)} · NULL: {i18n.number(c.null_count)} · {t('profile.distinct')}: {i18n.number(c.distinct_count)}</p>
  <p>{t('profile.approximate')}</p>
</div>
<style>
  h3{font-size:1rem}h4{font-size:.875rem;margin-bottom:.5rem}dl{display:flex;flex-wrap:wrap;gap:1rem}dt{color:var(--muted);font-size:.75rem}dd{margin:0;font-size:.875rem;font-variant-numeric:tabular-nums}figure{margin:1rem 0}figcaption,summary,p{font-size:.8125rem;color:var(--muted)}svg{width:100%;height:auto;max-height:160px}rect{fill:var(--accent,#3c9b85)}path{stroke:var(--muted)}.ends{display:flex;justify-content:space-between;font-size:.75rem}.scroll{overflow-x:auto}table{width:100%;font-size:.8125rem;border-collapse:collapse}td,th{text-align:left;padding:.3rem;border-bottom:1px solid var(--line)}ul{list-style:none;padding:0;display:grid;gap:.4rem}li{display:grid;grid-template-columns:minmax(80px,1fr) minmax(20px,1fr) auto;gap:.75rem;align-items:center;font-size:.8125rem}.text{overflow-wrap:anywhere}.bar{height:8px;background:var(--accent,#3c9b85);border-radius:3px;min-width:1px}
</style>
