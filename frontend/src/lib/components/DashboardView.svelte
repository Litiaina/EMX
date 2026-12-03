<script lang="ts">
  import { onMount, onDestroy, untrack, type Snippet } from 'svelte';
  import type { ActionRateRow, DashboardWidget, ModuleDefinition, PresenceResponse, UserPerformanceRow } from '../api/domain';
  import { actionRate, exportReport, loadDashboardConfig, loadModules, loadPresence, userPerformance } from '../api/workspace';
  import { tabIndicator, tabPanel } from '../util/tabIndicator';
  import ChartNoAxesCombined from '@lucide/svelte/icons/chart-no-axes-combined';
  import ReportChart from './ReportChart.svelte';

  let { isAdmin, revision = 0, dashboardLabel = 'Dashboard', recordSingular = 'Record', recordPlural = 'Records', showInbox=false, inbox, inboxCount=0 }: { isAdmin: boolean; revision?: number; dashboardLabel?: string; recordSingular?: string; recordPlural?: string; showInbox?:boolean; inbox?:Snippet; inboxCount?:number } = $props();
  let widgets = $state<DashboardWidget[]>([]);
  let modules = $state<ModuleDefinition[]>([]); let exportModuleUid = $state('mx-default-records');
  let widgetRows = $state<Record<string, ActionRateRow[]>>({});
  let widgetErrors = $state<Record<string, string>>({});
  let performance = $state<UserPerformanceRow[]>([]);
  let presence = $state<PresenceResponse | null>(null);
  let showPerformance = $state(false);
  let period = $state('30d'); let dateFrom = $state(''); let dateTo = $state('');
  let loading = $state(true); let error = $state(''); let lastRevision = $state(untrack(() => revision));
  let moduleListResolved = $state(false);
  let moduleListError = $state(false);
  let reportsLoaded = $state(false);
  let loadedPeriod = $state('');
  let exportError = $state('');
  let refreshId = 0;
  const hasReports = $derived(widgets.length > 0 || showPerformance);
  const allRows = $derived(widgets.flatMap((widget) => widgetRows[widget.uid] || []));
  const reportTotal = $derived(allRows.reduce((sum, row) => sum + row.total, 0));
  const reportAnswered = $derived(widgets.reduce((sum, widget) => sum + totalAnswer(widget, widgetRows[widget.uid] || []), 0));

  onMount(() => { setPeriodDates(); void refresh(); });
  onDestroy(() => { refreshId++; });
  $effect(() => { if (revision !== lastRevision && !loading) { lastRevision = revision; void refresh(); } });

  function localDate(date: Date) { const year = date.getFullYear(); const month = String(date.getMonth() + 1).padStart(2, '0'); const day = String(date.getDate()).padStart(2, '0'); return `${year}-${month}-${day}`; }
  function setPeriodDates() {
    const now = new Date(); const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()); const from = new Date(today);
    if (period === 'all') { dateFrom = ''; dateTo = ''; return; }
    if (period === 'today') from.setDate(today.getDate());
    else if (period === '7d') from.setDate(today.getDate() - 6);
    else if (period === '30d') from.setDate(today.getDate() - 29);
    else if (period === '90d') from.setDate(today.getDate() - 89);
    else if (period === 'month') from.setDate(1);
    else if (period === 'year') { from.setMonth(0); from.setDate(1); }
    else return;
    dateFrom = localDate(from); dateTo = localDate(today);
  }
  async function changePeriod() { setPeriodDates(); if (period !== 'custom') await refresh(); }
  function periodLabel() { return ({ all: 'All records', today: 'Today', '7d': 'Last 7 days', '30d': 'Last 30 days', '90d': 'Last 90 days', month: 'This month', year: 'This year', custom: 'Custom range' } as Record<string, string>)[period] || 'Selected period'; }

  async function refresh() {
    const id = ++refreshId;
    const from = dateFrom;
    const to = dateTo;
    const rangeLabel = periodLabel();
    loading = true; error = '';
    try {
      const [config, moduleData, currentPresence] = await Promise.allSettled([loadDashboardConfig(), loadModules(), loadPresence()]);
      if (id !== refreshId) return;
      if (currentPresence.status === 'fulfilled') presence = currentPresence.value;
      moduleListError = moduleData.status === 'rejected';
      if (moduleData.status === 'rejected') throw moduleData.reason;
      moduleListResolved = true;
      modules = moduleData.value.modules.filter((module) => module.active);
      if (!modules.some((module) => module.uid === exportModuleUid)) exportModuleUid = modules[0]?.uid || 'mx-default-records';
      const readableModules = new Set(modules.map((module) => module.uid));
      widgets = widgets.filter(widget => readableModules.has(widget.module_uid || 'mx-default-records'));
      if (config.status === 'rejected') throw config.reason;
      const { widgets: configuredWidgets, show_user_performance } = config.value.config;
      const nextWidgets = (Array.isArray(configuredWidgets) ? configuredWidgets : []).filter((widget) => readableModules.has(widget.module_uid || 'mx-default-records'));
      const nextShowPerformance = show_user_performance === true && isAdmin;
      const [reports, activity] = await Promise.all([
        Promise.allSettled(nextWidgets.map(widget => actionRate(widget, from, to))),
        nextShowPerformance ? userPerformance(from, to).then(result => result.rows, () => null) : []
      ]);
      if (id !== refreshId) return;
      widgets = nextWidgets;
      showPerformance = nextShowPerformance;
      widgetRows = {};
      widgetErrors = {};
      reports.forEach((report, index) => {
        const uid = widgets[index].uid;
        if (report.status === 'fulfilled') widgetRows[uid] = report.value.rows;
        else widgetErrors[uid] = report.reason instanceof Error ? report.reason.message : 'This measure could not be loaded.';
      });
      performance = activity || [];
      loadedPeriod = rangeLabel;
      reportsLoaded = true;
      if (activity === null) error = 'User activity could not be loaded. Refresh data to try again.';
    } catch (reason) {
      if (id === refreshId) error = reason instanceof Error ? reason.message : 'Dashboard data could not be loaded.';
    } finally { if (id === refreshId) loading = false; }
  }
  async function downloadReport(kind: string, widget?: DashboardWidget) {
    exportError = '';
    try {
      await exportReport(kind, widget, kind === 'records' || kind === 'attachments' ? '' : dateFrom, kind === 'records' || kind === 'attachments' ? '' : dateTo, exportModuleUid);
    } catch (reason) {
      exportError = reason instanceof Error ? reason.message : 'The CSV could not be downloaded.';
    }
  }

  function total(rows: ActionRateRow[], key: 'total' | 'actioned' | 'pending') { return rows.reduce((sum, row) => sum + row[key], 0); }
  function focusesPending(widget: DashboardWidget) { return widget.result_focus === 'pending' || widget.chart_value === 'pending'; }
  function answerValue(widget: DashboardWidget, row: ActionRateRow) { return focusesPending(widget) ? row.pending : row.actioned; }
  function otherValue(widget: DashboardWidget, row: ActionRateRow) { return focusesPending(widget) ? row.actioned : row.pending; }
  function answerRate(widget: DashboardWidget, row: ActionRateRow) { return row.total ? answerValue(widget, row) * 100 / row.total : 0; }
  function totalAnswer(widget: DashboardWidget, rows: ActionRateRow[]) { return rows.reduce((sum, row) => sum + answerValue(widget, row), 0); }
  function metricValue(widget: DashboardWidget, rows: ActionRateRow[]) { return totalAnswer(widget, rows); }
  function resultLabel(widget: DashboardWidget) {
    if (widget.kind === 'attachment_presence') return focusesPending(widget) ? 'without the configured attachment' : 'with the configured attachment';
    return focusesPending(widget) ? 'not meeting the configured rule' : 'meeting the configured rule';
  }
  function time(value: number | null) { return value ? new Date(value).toLocaleString() : 'No audited activity in this period'; }
</script>

{#snippet periodControls(showReportActions: boolean)}
  <div class="filter-strip">
    <label>Reporting period
      <select bind:value={period} onchange={changePeriod}>
        <option value="all">All records</option><option value="today">Today</option>
        <option value="7d">Last 7 days</option><option value="30d">Last 30 days</option>
        <option value="90d">Last 90 days</option><option value="month">This month</option>
        <option value="year">This year</option><option value="custom">Custom range</option>
      </select>
    </label>
    {#if period === 'custom'}
      <label>From<input type="date" bind:value={dateFrom} /></label>
      <label>To<input type="date" bind:value={dateTo} /></label>
      {#if showReportActions}<button class="button primary" onclick={refresh}>Apply range</button>{/if}
    {/if}
    {#if period !== '30d'}<button class="button" onclick={() => { period = '30d'; void changePeriod(); }}>Reset</button>{/if}
    {#if showReportActions}<button class="button" onclick={refresh} disabled={loading}>Refresh data</button>{/if}
  </div>
{/snippet}

<section class="workspace-page dashboard-page" aria-labelledby="dashboard-title">
  <header class="dashboard-hero"><h1 id="dashboard-title">{dashboardLabel}</h1></header>
  {#if inbox}
    <nav class="dashboard-sections section-tabs tab-track" use:tabIndicator aria-label="Dashboard sections">
      <a aria-current={!showInbox?'page':undefined} href="#dashboard">Overview</a>
      <a aria-current={showInbox?'page':undefined} href="#dashboard?inbox=1">
        My inbox
        {#if inboxCount}
          <span class="unread-count" aria-hidden="true">{inboxCount > 99 ? '99+' : inboxCount}</span>
          <span class="sr-only">{inboxCount.toLocaleString()} unread</span>
        {/if}
      </a>
    </nav>
  {/if}
  <div class="tab-panel" use:tabPanel={showInbox?1:0}>
  {#if showInbox&&inbox}
    {@render inbox()}
  {:else}

  <div class="dashboard-overview" aria-busy={loading}>
  {#if hasReports}{@render periodControls(true)}{/if}
  {#if error}<div class="notice error" role="alert">{error}</div>{/if}
  {#if loading && reportsLoaded}<p class="muted" role="status">Refreshing dashboard…</p>{/if}
  {#if error && reportsLoaded && !hasReports}<button class="button dashboard-retry" type="button" onclick={refresh}>Retry loading dashboard</button>{/if}
  {#if exportError}<div class="notice error" role="alert">{exportError}</div>{/if}

  {#if widgets.length && !Object.keys(widgetErrors).length}<div class="report-summary"><div><span>Measures</span><strong>{widgets.length}</strong></div><div><span>Groups across measures</span><strong>{allRows.length}</strong></div><div><span>{recordPlural} across measures</span><strong>{reportTotal.toLocaleString()}</strong></div><div><span>Matches across measures</span><strong>{reportAnswered.toLocaleString()}</strong></div></div>{/if}

  {#if loading && !reportsLoaded}
    <div class="panel loading-card" role="status"><div class="loader"></div><span>Loading dashboard…</span></div>
  {:else if error && !reportsLoaded}
    <button class="button dashboard-retry" type="button" onclick={refresh}>Retry loading dashboard</button>
  {:else if !hasReports}
    <section class="dashboard-report-setup" aria-labelledby="dashboard-report-setup-title">
      <span class="dashboard-report-icon"><ChartNoAxesCombined size={22} aria-hidden="true" /></span>
      <div>
        <h2 id="dashboard-report-setup-title">No reports yet</h2>
        <p>{isAdmin ? 'Add a report to track counts, activity, or progress from your modules.' : 'Reports will appear here when they are available for your modules.'}</p>
      </div>
      {#if isAdmin}<a class="button primary" href="#admin?section=dashboard">Configure reports</a>{/if}
    </section>
  {:else if widgets.length}
    <div class="dashboard-grid">{#each widgets as widget}
      {@const rows = widgetRows[widget.uid] || []}
      {@const measured = total(rows, 'total')}
      {@const answered = totalAnswer(widget, rows)}
      <article class:metric-card={widget.display_mode === 'metric'} class:wide-report={['table','line'].includes(widget.display_mode)} class="panel report-card">
        <header><div><h2>{widget.title}</h2>{#if !widgetErrors[widget.uid]}<p class="muted report-subtitle">{answered.toLocaleString()} {resultLabel(widget)} out of {measured.toLocaleString()} measured · {measured ? (answered / measured * 100).toFixed(1) : '0.0'}%</p>{/if}</div><button class="button small" disabled={!!widgetErrors[widget.uid]} onclick={() => void downloadReport('action_rate', widget)}>Export CSV</button></header>
        {#if widget.definition}<p class="definition top-definition">{widget.definition}</p>{/if}
        {#if widgetErrors[widget.uid]}<p class="notice error" role="alert">{widgetErrors[widget.uid]}</p>
        {:else if widget.display_mode === 'metric'}
          <div class="metric-layout"><div><strong class="metric-value">{metricValue(widget, rows).toLocaleString()}</strong><p class="muted">{recordPlural.toLowerCase()} {resultLabel(widget)}</p></div><div class="metric-rate"><strong>{measured ? (answered / measured * 100).toFixed(1) : '0.0'}%</strong><small>{Math.max(0, measured - answered).toLocaleString()} other {recordPlural.toLowerCase()}</small></div></div>
        {:else if ['bar', 'line', 'pie', 'donut'].includes(widget.display_mode)}
          <ReportChart {rows} {widget} {recordPlural} />
        {:else if widget.display_mode === 'progress'}
          <div class="progress-list">{#each rows as row}<div><div class="progress-meta"><strong>{row.group || 'Unspecified'}</strong><span>{answerValue(widget, row).toLocaleString()} / {row.total.toLocaleString()} {resultLabel(widget)} · {answerRate(widget, row).toFixed(1)}%</span></div><div class="progress-track"><i style={`width:${Math.max(0, Math.min(100, answerRate(widget, row)))}%`}></i></div></div>{/each}</div>
        {:else}
          <div class="table-wrap compact-table"><table><thead><tr><th>Group</th><th>Total</th><th>Selected result</th><th>Other records</th><th>Share</th></tr></thead><tbody>{#if !rows.length}<tr><td colspan="5">No records are available in this period.</td></tr>{/if}{#each rows as row}<tr><td><strong>{row.group || 'Unspecified'}</strong></td><td>{row.total.toLocaleString()}</td><td>{answerValue(widget, row).toLocaleString()}</td><td>{otherValue(widget, row).toLocaleString()}</td><td>{answerRate(widget, row).toFixed(1)}%</td></tr>{/each}</tbody></table></div>
        {/if}
      </article>
    {/each}</div>
  {/if}

  <div class="dashboard-utilities">
  <section class="panel online-presence-card">
    <div class="panel-heading"><h2>Online now</h2>{#if presence}<span class="online-presence-count">{presence.online} online</span>{/if}</div>
    {#if presence?.accounts.length}
      <div class="online-presence-list">{#each presence.accounts as account}<article class="online-person"><i aria-hidden="true"></i><div><strong>{account.name}</strong><small>{account.access_name}</small></div></article>{/each}</div>
    {:else}
      <p class="online-presence-empty">{presence ? 'No accounts are online.' : loading ? 'Checking who’s online…' : 'Online status is unavailable.'}</p>
    {/if}
  </section>

  <section class="panel section-panel dashboard-exports">
    <div class="panel-heading">
      <div><h2>Data exports</h2><p class="muted">{moduleListError ? 'Could not refresh modules for export.' : !moduleListResolved ? 'Loading modules for export…' : modules.length ? 'Download CSV files for the selected module.' : isAdmin ? 'Create a module before exporting records or attachments.' : 'Your account has no modules available for export.'}</p></div>
      {#if modules.length}<label>Module<select bind:value={exportModuleUid}>{#each modules as module}<option value={module.uid}>{module.name}</option>{/each}</select></label>{/if}
    </div>
    {#if isAdmin && !hasReports}{@render periodControls(false)}{/if}
    <div class="button-row">
      <button class="button" disabled={moduleListError || !modules.length} onclick={() => void downloadReport('records')}>Detailed records</button>
      <button class="button" disabled={moduleListError || !modules.length} onclick={() => void downloadReport('attachments')}>Attachments</button>
      {#if isAdmin}<button class="button" onclick={() => void downloadReport('user_performance')}>User performance</button>{/if}
    </div>
  </section>
  </div>

  {#if showPerformance}<section class="panel section-panel"><div class="panel-heading"><div><h2>User performance</h2><p class="muted">Audited activity during {loadedPeriod.toLowerCase()}.</p></div></div><div class="table-wrap"><table><thead><tr><th>User</th><th>Created</th><th>Updated</th><th>Uploads</th><th>Deleted</th><th>Downloads</th><th>Successful</th><th>Failed</th><th>Records touched</th><th>Last activity</th></tr></thead><tbody>{#each performance as row}<tr><td><strong>{row.actor_name}</strong><small class="block">{row.actor_email}</small></td><td>{row.records_created}</td><td>{row.records_updated}</td><td>{row.attachments_uploaded}</td><td>{row.records_deleted}</td><td>{row.attachment_downloads}</td><td>{row.successful_actions}</td><td>{row.failed_actions}</td><td>{row.unique_records_touched}</td><td>{time(row.last_activity)}</td></tr>{/each}</tbody></table></div></section>{/if}
  </div>
  {/if}
  </div>
</section>

<style>
  .dashboard-grid {align-items:stretch}
  .report-card {min-width:0}
  .report-card > header {gap:.6rem;flex-wrap:wrap}
  .report-card > header > div {flex:1 1 12rem;min-width:0;overflow-wrap:anywhere}
  .dashboard-sections {
    margin-bottom: 0;
    border-bottom: 1px solid var(--line);
  }
  .unread-count {
    display: inline-grid;
    place-items: center;
    min-width: 1.4em;
    padding: .16em .4em;
    border-radius: 999px;
    background: var(--surface-3);
    color: var(--text);
    font-size: .78em;
    font-variant-numeric: tabular-nums;
    line-height: 1.2;
  }
</style>
