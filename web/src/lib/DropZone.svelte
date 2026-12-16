<script lang="ts">
  import { onMount } from 'svelte';
  import { FileUp, Info } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { listenForDrops } from './drop';

  let { onchoose, notice = '' }: { onchoose: (f: File) => void; notice?: string } = $props();

  const t = i18n.t;
  let over = $state(false);
  let input: HTMLInputElement;

  // What each legacy encoding is used for, with a word in that script.
  const SPECIMENS = [
    { enc: 'Shift_JIS (CP932)', lang: 'ja', word: '売上明細表' },
    { enc: 'EUC-JP', lang: 'ja', word: '受注一覧' },
    { enc: 'GBK / GB18030', lang: 'zh-Hans', word: '销售明细表' },
    { enc: 'Big5', lang: 'zh-Hant', word: '銷售明細表' },
    { enc: 'EUC-KR (CP949)', lang: 'ko', word: '매출 명세서' },
    { enc: 'UTF-8 / UTF-16', lang: 'en', word: 'Unicode' },
  ];

  onMount(() => listenForDrops(onchoose, (v) => (over = v)));
</script>

<section class="zone" class:over aria-labelledby="drop-title">
  <div class="copy">
    <h1 id="drop-title">{t('drop.title')}</h1>
    <p class="body">{t('drop.body')}</p>
    <div class="actions">
      <button class="btn primary" onclick={() => input.click()}>
        <FileUp size={18} strokeWidth={1.5} />
        {t('drop.choose')}
      </button>
      <span class="hint mono">.csv .tsv .txt .gz</span>
    </div>
    {#if notice}
      <p class="notice" role="status"><Info size={16} strokeWidth={1.5} />{notice}</p>
    {/if}
    <input
      bind:this={input}
      class="visually-hidden"
      type="file"
      accept=".csv,.tsv,.txt,.gz,.xlsx,.xls,text/csv,text/tab-separated-values,text/plain"
      onchange={(e) => {
        const f = (e.currentTarget as HTMLInputElement).files?.[0];
        if (f) onchoose(f);
        (e.currentTarget as HTMLInputElement).value = '';
      }}
    />
  </div>

  <figure class="specimen" aria-label={t('drop.encodings')}>
    <figcaption>{t('drop.encodings')}</figcaption>
    <table>
      <tbody>
        {#each SPECIMENS as s (s.enc)}
          <tr>
            <th scope="row" class="mono">{s.enc}</th>
            <td lang={s.lang}>{s.word}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </figure>

  <div class="release" aria-hidden={!over}>
    <span>{t('drop.release')}</span>
  </div>
</section>

<style>
  .zone {
    position: relative;
    flex: 1;
    min-height: 480px;
    display: grid;
    grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr);
    align-items: center;
    gap: 64px;
    padding: 64px;
    border-radius: var(--r-panel);
    border: 1px solid var(--line);
    background: var(--card);
    box-shadow: var(--shadow-sm);
  }

  .copy {
    max-width: 36rem;
  }

  h1 {
    font-size: 32px;
    line-height: 1.25;
    font-weight: 600;
  }

  .body {
    margin-top: 16px;
    color: var(--text-2);
    font-size: 16px;
    line-height: 1.7;
  }

  .actions {
    margin-top: 32px;
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .hint {
    color: var(--muted);
    font-size: 12px;
  }

  .notice {
    margin-top: 24px;
    display: flex;
    gap: 8px;
    align-items: flex-start;
    color: var(--caution);
  }
  .notice :global(svg) {
    flex: none;
    margin-top: 4px;
  }

  /* A ruled form, like the business sheets these files come from. */
  .specimen {
    margin: 0;
    justify-self: end;
    width: 100%;
    max-width: 440px;
    border-radius: var(--r-card);
    border: 1px solid var(--line-strong);
    background: var(--bg);
    padding: 20px 24px 12px;
  }

  figcaption {
    color: var(--muted);
    font-size: 13px;
    padding-bottom: 8px;
    border-bottom: 2px solid var(--line-strong);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    height: 44px;
    border-bottom: 1px solid var(--line);
    text-align: left;
    font-weight: 400;
  }

  tr:last-child th,
  tr:last-child td {
    border-bottom: 0;
  }

  th {
    font-size: 13px;
    color: var(--text-2);
    padding-right: 16px;
    white-space: nowrap;
  }

  td {
    font-size: 18px;
    text-align: right;
  }

  .release {
    position: absolute;
    inset: 8px;
    border-radius: calc(var(--r-panel) - 8px);
    border: 1.5px dashed var(--accent);
    background: color-mix(in srgb, var(--card) 88%, transparent);
    display: grid;
    place-items: center;
    color: var(--accent);
    font-size: 18px;
    font-weight: 500;
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--fast) var(--ease);
  }
  .over .release {
    opacity: 1;
  }

  @media (max-width: 960px) {
    .zone {
      grid-template-columns: 1fr;
      padding: 32px 24px;
      gap: 40px;
      align-items: start;
    }
    .specimen {
      justify-self: stretch;
      max-width: none;
    }
    h1 {
      font-size: 26px;
    }
  }
</style>
