<script lang="ts">
  import { onDestroy } from 'svelte';
  import { i18n } from './i18n.svelte';
  import PathInput from './PathInput.svelte';
  const labels = {
    en: ['Rejected rows','Run directory','Pipeline path','Parameters (JSON object with string values)','Open','Paths refer to the server. Up to eight sessions are held in memory; idle sessions expire after at least 30 minutes. Credentials are retained in memory.','Step','Column','Reason contains','Status','All','Unresolved','Resolved','Filter','Previous','Next','Import corrections JSON','Validate','Replay validated rows','Close','Validation errors','Output preview (first 100 rows)','Only valid corrections are replayed.','Replay continues on the server if you leave this page.','Completed','Processed','Succeeded','Failed','Edited rows','No rows','Error','Original value is NULL','JSON must be an array of {id, set: {column: string}} with unique positive IDs.','Running','Clear corrections', 'The session is no longer available. Reopen it and validate the saved edits again. The previous replay outcome is unknown; committed corrections remain protected.'],
    ja: ['拒否行の復旧','実行ディレクトリ','パイプライン定義のパス','パラメーター（値を文字列とする JSON オブジェクト）','開く','パスはサーバー上のものです。セッションは最大8件で、30分以上操作がないと削除されます。認証情報はサーバーのメモリに保持されます。','ステップ','列','理由に含む文字','状態','すべて','未処理','処理済み','絞り込む','前へ','次へ','修正 JSON を読み込む','修正内容を検証','検証済みの行を再投入','閉じる','検証エラー','出力プレビュー（先頭100行）','検証に成功した修正だけを再投入します。','画面を離れても再投入はサーバーで続きます。','完了','処理済み','成功','失敗','修正行数','該当する行はありません','エラー','元の値は NULL','JSON は重複のない正の ID を使う {id, set: {列名: 文字列}} の配列にしてください。','実行中','修正をクリア', 'セッションが見つかりません。再度開き、保持した修正を検証してください。前回の実行結果は不明ですが、確定済みの修正は重複防止されます。'],
    'zh-Hans': ['拒绝行恢复','运行目录','管道定义路径','参数（值为字符串的 JSON 对象）','打开','路径位于服务器上。最多保留8个会话，空闲至少30分钟后删除。凭据保存在服务器内存中。','步骤','列','原因包含','状态','全部','未处理','已处理','筛选','上一页','下一页','导入修正 JSON','验证修正','重新投入已验证的行','关闭','验证错误','输出预览（前100行）','仅重新投入验证成功的修正。','离开页面后服务器仍会继续执行。','完成','已处理','成功','失败','已修改行数','没有匹配的行','错误','原值为 NULL','JSON 必须是使用不重复正 ID 的 {id, set: {列: 字符串}} 数组。','执行中','清除修改', '会话已不存在。请重新打开并验证保留的修改。上次执行结果未知，已提交的修正仍受重复防护。'],
    'zh-Hant': ['拒絕列復原','執行目錄','管線定義路徑','參數（值為字串的 JSON 物件）','開啟','路徑位於伺服器上。最多保留8個工作階段，閒置至少30分鐘後刪除。憑證保存在伺服器記憶體中。','步驟','欄','原因包含','狀態','全部','未處理','已處理','篩選','上一頁','下一頁','匯入修正 JSON','驗證修正','重新投入已驗證的列','關閉','驗證錯誤','輸出預覽（前100列）','只重新投入驗證成功的修正。','離開頁面後伺服器仍會繼續執行。','完成','已處理','成功','失敗','已修改列數','沒有符合的列','錯誤','原值為 NULL','JSON 必須是使用不重複正 ID 的 {id, set: {欄: 字串}} 陣列。','執行中','清除修改', '工作階段已不存在。請重新開啟並驗證保留的修改。上次執行結果未知，已提交的修正仍受重複防護。'],
    ko: ['거부 행 복구','실행 디렉터리','파이프라인 정의 경로','매개변수 (값이 문자열인 JSON 객체)','열기','경로는 서버 기준입니다. 세션은 최대 8개이며 30분 이상 유휴 상태면 삭제됩니다. 인증 정보는 서버 메모리에 보관됩니다.','단계','열','이유에 포함','상태','전체','미처리','처리됨','필터','이전','다음','수정 JSON 가져오기','수정 검증','검증된 행 재투입','닫기','검증 오류','출력 미리보기 (처음 100행)','검증된 수정만 재투입합니다.','페이지를 떠나도 서버에서 실행이 계속됩니다.','완료','처리됨','성공','실패','수정된 행','일치하는 행이 없습니다','오류','원래 값은 NULL','JSON은 중복되지 않는 양의 ID를 가진 {id, set: {열: 문자열}} 배열이어야 합니다.','실행 중','수정 지우기', '세션을 찾을 수 없습니다. 다시 열고 보존된 수정을 검증하세요. 이전 실행 결과는 알 수 없지만 확정된 수정은 중복 방지됩니다.']
  };
  const t = (n: number) => (labels[i18n.locale as keyof typeof labels] ?? labels.en)[n];
  type Field = {name: string; type: string; value: string | null};
  type Item = {id: number; step: string; reason: string; fields: Field[]};
  type Validation = {stage_id: string; valid: number; errors: {id: number; error: string}[]; preview: {id: number; fields: Field[]}[]};
  type Job = {running: boolean; total: number; processed: number; succeeded: number; failed: number; error: string | null; errors: {id: number; error: string}[]};
  let runDir = $state(''), pipeline = $state(''), params = $state('{}'), session = $state('');
  let items = $state<Item[]>([]), total = $state(0), next = $state(0), cursor = $state(0), history = $state<number[]>([]);
  let step = $state(''), column = $state(''), reason = $state(''), status = $state('');
  let edits = $state<Record<number, Record<string, string>>>({});
  let validation = $state<Validation | null>(null), job = $state<Job | null>(null), error = $state(''), busy = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined, destroyed = false;
  const base = () => `/api/recovery/sessions/${encodeURIComponent(session)}`;
  class HttpError extends Error { status: number; constructor(status: number, message: string) { super(message); this.status = status; } }
  async function api(path: string, method = 'GET', data?: unknown) {
    const response = await fetch(path, {method, ...(data === undefined ? {} : {headers: {'Content-Type':'application/json'}, body: JSON.stringify(data)})});
    if (!response.ok) throw new HttpError(response.status, await response.text());
    return response.status === 204 ? null : response.json();
  }
  function showError(e: unknown) {
    if (session && e instanceof HttpError && e.status === 404) {
      session = ''; job = null; validation = null; clearTimeout(timer); error = t(35);
    } else error = String(e);
  }
  async function open() {
    busy = true; error = '';
    try { const parsed: unknown = JSON.parse(params);
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed) || Object.values(parsed).some(v => typeof v !== 'string')) throw new Error(t(32));
      const result = await api('/api/recovery/sessions', 'POST', {run_dir: runDir, pipeline, params: Object.entries(parsed)});
      session = result.id; total = result.total; await page(0);
    } catch (e) { showError(e); } finally { busy = false; }
  }
  async function page(after: number) {
    error = '';
    try { const q = new URLSearchParams({after: String(after), limit:'100'});
      for (const [k,v] of Object.entries({step,column,reason,status})) if (v) q.set(k,v);
      const result = await api(`${base()}?${q}`); items = result.items; next = result.next_after; total = result.total; cursor = after;
    } catch(e) { showError(e); }
  }
  function setEdit(id: number, name: string, value: string) { edits = {...edits, [id]: {...edits[id], [name]: value}}; validation = null; }
  async function importFile(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    try { const file = input.files?.[0]; if (!file) return; const data: unknown = JSON.parse(await file.text());
      if (!Array.isArray(data)) throw new Error(t(32)); const seen = new Set<number>(); const result = {...edits};
      for (const row of data) {
        if (!row || !Number.isSafeInteger(row.id) || row.id < 1 || seen.has(row.id) || !row.set || typeof row.set !== 'object' || Array.isArray(row.set) || !Object.keys(row.set).length || Object.values(row.set).some(v => typeof v !== 'string')) throw new Error(t(32));
        seen.add(row.id); result[row.id] = {...result[row.id], ...row.set};
      }
      edits = result; validation = null; error = '';
    } catch(e) { showError(e); } finally { input.value = ''; }
  }
  async function validate() {
    busy = true; error = ''; validation = null;
    try { const corrections = Object.entries(edits).map(([id, changes]) => ({id:Number(id), changes:Object.entries(changes)})); validation = await api(`${base()}/validate`, 'POST', {corrections}); }
    catch(e) { showError(e); } finally { busy = false; }
  }
  async function poll() {
    try { job = (await api(`${base()}/status`)).job; error = ''; } catch(e) {
      showError(e);
    }
    if (!destroyed && session && (job?.running || !job)) timer = setTimeout(poll, 1000);
  }
  async function execute() {
    if (!validation) return; busy = true; error = '';
    try { await api(`${base()}/execute`, 'POST', {stage_id: validation.stage_id}); validation = null; job = null; await poll(); }
    catch(e) { showError(e); } finally { busy = false; }
  }
  async function close() {
    busy = true; error = '';
    try { await api(base(), 'DELETE'); session = ''; items = []; edits = {}; validation = null; job = null; history = []; }
    catch(e) { showError(e); } finally { busy = false; }
  }
  onDestroy(() => { destroyed = true; clearTimeout(timer); if (session && !job?.running) void fetch(base(), {method:'DELETE'}); });
</script>
<section class="panel recovery">
  <h1>{t(0)}</h1><p>{t(5)}</p>
  {#if error}<p role="alert" class="error">{t(30)}: {error}</p>{/if}
  {#if !session}
    <PathInput label={t(1)} bind:value={runDir} folders />
    <PathInput label={t(2)} bind:value={pipeline} />
    <label>{t(3)} <textarea class="input mono" bind:value={params} rows="3"></textarea></label><button class="btn primary" onclick={open} disabled={busy || !runDir || !pipeline}>{t(4)}</button>
  {:else}
    <div class="filters"><label>{t(6)} <input class="input" bind:value={step} /></label><label>{t(7)} <input class="input" bind:value={column} /></label><label>{t(8)} <input class="input" bind:value={reason} /></label>
      <label>{t(9)} <select class="select" bind:value={status}><option value="">{t(10)}</option><option value="unresolved">{t(11)}</option><option value="resolved">{t(12)}</option></select></label>
      <button class="btn" onclick={() => {history = []; void page(0);}}>{t(13)}</button></div>
    <p>{cursor}–{next} / {total} · {t(28)}: {Object.keys(edits).length}</p>
    {#each items as item (item.id)}<article><h3>#{item.id} · {item.step}</h3><p>{item.reason}</p>
      {#each item.fields as field (field.name)}<label>{field.name} ({field.type}) {#if field.value === null}<small>{t(31)}</small>{/if}
        <input class="input" value={edits[item.id]?.[field.name] ?? field.value ?? ''} disabled={busy || job?.running} oninput={(e) => setEdit(item.id, field.name, e.currentTarget.value)} /></label>{/each}
    </article>{:else}<p>{t(29)}</p>{/each}
    <div class="actions"><button class="btn" disabled={!history.length} onclick={() => {const previous = history[history.length-1]; history = history.slice(0,-1); void page(previous);}}>{t(14)}</button>
      <button class="btn" disabled={next >= total} onclick={() => {history = [...history,cursor]; void page(next);}}>{t(15)}</button></div>
    <div class="actions"><label>{t(16)} <input type="file" accept="application/json,.json" disabled={busy || job?.running} onchange={importFile} /></label>
      <button class="btn" disabled={busy || job?.running || !Object.keys(edits).length} onclick={() => {edits = {}; validation = null;}}>{t(34)}</button>
      <button class="btn" disabled={busy || job?.running || !Object.keys(edits).length} onclick={validate}>{t(17)}</button></div>
    {#if validation}<h2>{t(20)}: {validation.errors.length}</h2>{#each validation.errors as entry}<p>#{entry.id}: {entry.error}</p>{/each}
      <h2>{t(21)} — {validation.valid}</h2><p>{t(22)}</p>{#each validation.preview as row}<p>#{row.id}: {row.fields.map(f => `${f.name}=${f.value ?? 'NULL'}`).join(', ')}</p>{/each}
      <button class="btn primary" disabled={busy || validation.valid === 0 || job?.running} onclick={execute}>{t(18)}</button>{/if}
    {#if job}<h2>{job.running ? t(33) : t(24)}</h2><p>{t(23)}</p><p>{t(25)}: {job.processed}/{job.total} · {t(26)}: {job.succeeded} · {t(27)}: {job.failed}</p>
      {#if job.error}<p role="alert">{job.error}</p>{/if}{#each job.errors as entry}<p>#{entry.id}: {entry.error}</p>{/each}{/if}
    <button class="btn" disabled={busy || job?.running} onclick={close}>{t(19)}</button>
  {/if}
</section>
<style>
  .recovery { display: grid; gap: 10px; justify-items: start; }
  .filters, .actions, article { justify-self: stretch; }
  label { display: grid; gap: 6px; font-weight: 600; max-width: 100%; }
  textarea.input { width: 34rem; max-width: 100%; height: auto; padding: 8px 12px; }
  article { display: grid; gap: 8px; border: 1px solid var(--line); border-radius: var(--r-card); padding: 12px 16px; }
  article input { width: 100%; font-weight: 400; }
  .filters, .actions { display: flex; flex-wrap: wrap; gap: 10px; align-items: end; }
  .error { color: var(--negative); white-space: pre-wrap; }
</style>
