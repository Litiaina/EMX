<script lang="ts">
  import { onMount, onDestroy, untrack, type Snippet } from 'svelte';
  import type { ActionRateRow, DashboardWidget, ModuleDefinition, PresenceResponse, UserPerformanceRow } from '../api/domain';
  import { actionRate, exportReport, loadDashboardConfig, loadModules, loadPresence, userPerformance } from '../api/workspace';
  import { tabIndicator, tabPanel } from '../util/tabIndicator';
  import ChartNoAxesCombined from '@lucide/svelte/icons/chart-no-axes-combined';
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right';
  import Blocks from '@lucide/svelte/icons/blocks';
  import Download from '@lucide/svelte/icons/download';
  import Inbox from '@lucide/svelte/icons/inbox';
  import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import UsersRound from '@lucide/svelte/icons/users-round';
  import { orderedModules } from '../util/moduleNavigation';
  import ModuleIcon from './ModuleIcon.svelte';
  import ReportChart from './ReportChart.svelte';

  let { isAdmin, revision = 0, dashboardLabel = 'Dashboard', recordPlural = 'Records', showInbox = false, inbox, inboxCount = 0, onBrowseModules }: {
    isAdmin: boolean; revision?: number; dashboardLabel?: string; recordPlural?: string;
    showInbox?: boolean; inbox?: Snippet; inboxCount?: number; onBrowseModules: () => void;
  } = $props();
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
  const moduleShortcuts = $derived(orderedModules(modules).slice(0, 5));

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
    {#if showReportActions}
      <button class="button icon-only report-tool" type="button" title="Refresh data" aria-label="Refresh data" onclick={refresh} disabled={loading}><RefreshCw size={16} aria-hidden="true"/></button>
    {/if}
  </div>
{/snippet}

<section class="workspace-page dashboard-page" aria-labelledby="dashboard-title">
  <header class="dashboard-hero">
    <div class="dashboard-title"><span class="dashboard-mark"><LayoutDashboard size={22} aria-hidden="true"/></span><h1 id="dashboard-title">{dashboardLabel}</h1></div>
    {#if !showInbox}
      <div class="dashboard-totals">
        <button type="button" class="dashboard-total" aria-label="Browse modules" onclick={onBrowseModules}>
          <Blocks size={18} aria-hidden="true"/><span><small>Available modules</small><strong>{moduleListResolved ? modules.length.toLocaleString() : '—'}</strong></span><ArrowUpRight size={15} class="total-arrow" aria-hidden="true"/>
        </button>
        {#if inbox}
          <a class="dashboard-total" href="#dashboard?inbox=1">
            <Inbox size={18} aria-hidden="true"/><span><small>Unread in my inbox</small><strong>{inboxCount.toLocaleString()}</strong></span><ArrowUpRight size={15} class="total-arrow" aria-hidden="true"/>
          </a>
        {/if}
        <div class="dashboard-total">
          <UsersRound size={18} aria-hidden="true"/><span><small>Online now</small><strong>{presence?.online.toLocaleString() ?? '—'}</strong></span>
        </div>
      </div>
    {/if}
  </header>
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

  <div class="dashboard-overview">
  {#if exportError}<div class="notice error dashboard-alert" role="alert">{exportError}</div>{/if}
  <section class="dashboard-reports" aria-labelledby="dashboard-reports-title" aria-busy={loading}>
  <header class="dashboard-reports-heading">
    <div><h2 id="dashboard-reports-title">Reports</h2>{#if loading && reportsLoaded}<small role="status">Refreshing…</small>{/if}</div>
    {#if hasReports}{@render periodControls(true)}{/if}
  </header>
  {#if error}<div class="notice error" role="alert">{error}</div>{/if}
  {#if error && reportsLoaded && !hasReports}<button class="button dashboard-retry" type="button" onclick={refresh}>Retry loading dashboard</button>{/if}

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
        <header>
          <div><h3>{widget.title}</h3>{#if widget.definition}<p class="report-description">{widget.definition}</p>{/if}</div>
          <button class="button icon-only report-tool" type="button" aria-label="Export CSV" title="Export CSV" disabled={!!widgetErrors[widget.uid]} onclick={() => void downloadReport('action_rate', widget)}><Download size={16} aria-hidden="true"/></button>
        </header>
        {#if !widgetErrors[widget.uid] && widget.display_mode !== 'metric'}
          <div class="report-coverage"><strong>{answered.toLocaleString()} of {measured.toLocaleString()}</strong><span>{resultLabel(widget)}</span></div>
        {/if}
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

  {#if showPerformance}<section class="panel section-panel"><div class="panel-heading"><div><h2>User performance</h2><p class="muted">Audited activity during {loadedPeriod.toLowerCase()}.</p></div></div><div class="table-wrap"><table><thead><tr><th>User</th><th>Created</th><th>Updated</th><th>Uploads</th><th>Deleted</th><th>Downloads</th><th>Successful</th><th>Failed</th><th>Records touched</th><th>Last activity</th></tr></thead><tbody>{#each performance as row}<tr><td><strong>{row.actor_name}</strong><small class="block">{row.actor_email}</small></td><td>{row.records_created}</td><td>{row.records_updated}</td><td>{row.attachments_uploaded}</td><td>{row.records_deleted}</td><td>{row.attachment_downloads}</td><td>{row.successful_actions}</td><td>{row.failed_actions}</td><td>{row.unique_records_touched}</td><td>{time(row.last_activity)}</td></tr>{/each}</tbody></table></div></section>{/if}
  </section>

  <aside class="dashboard-side" aria-label="Workspace resources">
  <section class="dashboard-resource">
    <header class="resource-heading"><h2>Modules</h2><button class="button icon-only report-tool" type="button" aria-label="Browse all modules" title="Browse all modules" onclick={onBrowseModules}><ArrowUpRight size={17} aria-hidden="true"/></button></header>
    {#if moduleShortcuts.length}
      <ul class="dashboard-modules">
        {#each moduleShortcuts as module (module.uid)}
          <li><a href={`#module/${encodeURIComponent(module.uid)}`}>
            <span class="dashboard-module-icon" style:--shortcut-color={module.color}><ModuleIcon name={module.icon} size={18}/></span>
            <span class="dashboard-module-name" title={module.name}>{module.name}</span><ArrowUpRight size={14} aria-hidden="true"/>
          </a></li>
        {/each}
      </ul>
    {:else}
      <p class="resource-message">{moduleListError ? 'Could not load modules.' : moduleListResolved ? 'No modules are available yet.' : 'Loading modules…'}</p>
    {/if}
  </section>

  <section class="dashboard-resource">
    <header class="resource-heading"><h2>Online now</h2>{#if presence}<span class="online-presence-count">{presence.online} online</span>{/if}</header>
    {#if presence?.accounts.length}
      <div class="online-presence-list">{#each presence.accounts as account}<article class="online-person"><i aria-hidden="true"></i><div><strong>{account.name}</strong><small>{account.access_name}</small></div></article>{/each}</div>
    {:else}
      <p class="online-presence-empty">{presence ? 'No accounts are online.' : loading ? 'Checking who’s online…' : 'Online status is unavailable.'}</p>
    {/if}
  </section>

  <section class="dashboard-resource dashboard-exports">
    <header class="resource-heading"><h2>Data exports</h2><Download size={17} aria-hidden="true"/></header>
    <div class="export-content">
      {#if modules.length}<label>Module<select bind:value={exportModuleUid}>{#each modules as module}<option value={module.uid}>{module.name}</option>{/each}</select></label>
      {:else}<p class="resource-message">{moduleListError ? 'Could not load modules for export.' : moduleListResolved ? 'No modules are available for export.' : 'Loading modules for export…'}</p>{/if}
      {#if isAdmin && !hasReports}{@render periodControls(false)}{/if}
      <div class="button-row">
        <button class="button" disabled={moduleListError || !modules.length} onclick={() => void downloadReport('records')}>Detailed records</button>
        <button class="button" disabled={moduleListError || !modules.length} onclick={() => void downloadReport('attachments')}>Attachments</button>
        {#if isAdmin}<button class="button" onclick={() => void downloadReport('user_performance')}>User performance</button>{/if}
      </div>
    </div>
  </section>
  </aside>
  </div>
  {/if}
  </div>
</section>

<style>
  .dashboard-page { container: dashboard / inline-size; }
  .dashboard-hero {
    display: grid; grid-template-columns: minmax(0, .92fr) minmax(0, 2fr);
    align-items: center; gap: 1rem; padding: clamp(.85rem, 2vw, 1.4rem);
    border-radius: var(--card-radius); color: #f3f7fb;
    background:
      repeating-linear-gradient(125deg, transparent 0 26px, #ffffff0b 26px 27px),
      linear-gradient(112deg, #151f2e, color-mix(in srgb, #162737 80%, var(--primary)));
    box-shadow: var(--workspace-shadow);
  }
  .dashboard-title { display: flex; align-items: center; min-width: 0; gap: .68rem; }
  .dashboard-title h1 { margin: 0; color: inherit; font-size: var(--page-title); overflow-wrap: anywhere; }
  .dashboard-mark { display: grid; place-items: center; flex: none; width: 2.65rem; height: 2.65rem; border: 1px solid #ffffff30; border-radius: var(--control-radius); background: #ffffff10; }
  .dashboard-totals { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(8.7rem, 100%), 1fr)); gap: .55rem; min-width: 0; }
  .dashboard-total {
    display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: start; gap: .42rem;
    min-width: 0; padding: .65rem; border: 1px solid #ffffff2b; border-radius: var(--control-radius);
    background: #0c172859; color: inherit; text-decoration: none; text-align: start;
  }
  .dashboard-total:is(button, a):hover { background: #ffffff18; border-color: #ffffff59; }
  .dashboard-total :global(svg) { margin-top: .09rem; color: #c6d8ed; }
  .dashboard-total span { display: grid; gap: .22rem; min-width: 0; }
  .dashboard-total small { color: #d4dfec; font-size: .75rem; line-height: 1.2; overflow-wrap: anywhere; }
  .dashboard-total strong { font-size: 1.55rem; line-height: 1.02; letter-spacing: -.045em; font-variant-numeric: tabular-nums; }

  .dashboard-overview { grid-template-columns: minmax(0, 1fr) minmax(14.5rem, 18.5rem); align-items: start; }
  .dashboard-alert { grid-column: 1 / -1; }
  .dashboard-reports { display: grid; gap: .85rem; container: reports / inline-size; }
  .dashboard-reports-heading { display: flex; align-items: end; justify-content: space-between; gap: .6rem; flex-wrap: wrap; }
  .dashboard-reports-heading h2, .resource-heading h2 { margin: 0; color: var(--text); }
  .dashboard-reports-heading h2 { font-size: 1.22rem; }
  .dashboard-reports-heading small { display: block; margin-top: .18rem; color: var(--muted); }
  .dashboard-reports-heading .filter-strip, .export-content .filter-strip { padding: 0; border: 0; }
  .filter-strip label { min-width: 0; max-width: 100%; }
  .filter-strip label :is(input,select) { max-width: 100%; }
  .report-tool { flex: none; min-width: 2.1rem; color: var(--text-2); }
  .dashboard-grid { align-items: stretch; }
  .report-card { min-width: 0; box-shadow: var(--workspace-shadow); }
  .report-card > header { align-items: start; flex-wrap: nowrap; gap: .6rem; }
  .report-card > header > div { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .report-card h3 { margin: 0; font-size: 1rem; font-weight: 690; }
  .report-description { margin: .22rem 0 0; color: var(--muted); font-size: .79rem; line-height: 1.4; }
  .report-coverage { display: flex; flex-wrap: wrap; align-items: baseline; gap: .12rem .5rem; margin-top: .6rem; color: var(--muted); font-size: .78rem; }
  .report-coverage strong { color: var(--text); font-size: 1rem; font-variant-numeric: tabular-nums; }

  .dashboard-side { display: grid; gap: .85rem; }
  .dashboard-resource { min-width: 0; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface); box-shadow: var(--workspace-shadow); }
  .resource-heading { min-height: 2.9rem; display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: .35rem; padding: .55rem .8rem; border-bottom: 1px solid var(--line); }
  .resource-heading :global(svg) { color: var(--muted); }
  .resource-heading h2 { font-size: .95rem; }
  .dashboard-modules { margin: 0; padding: .2rem .35rem .35rem; list-style: none; }
  .dashboard-modules a { min-width: 0; display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: .58rem; padding: .45rem; border-radius: var(--control-radius); color: var(--text); text-decoration: none; }
  .dashboard-modules a:hover { background: var(--surface-2); }
  .dashboard-modules a > :global(svg) { color: var(--muted); }
  .dashboard-module-icon { display: grid; place-items: center; width: 2rem; height: 2rem; border-radius: var(--control-radius); background: color-mix(in srgb, var(--shortcut-color, var(--primary)) 13%, var(--surface)); color: color-mix(in srgb, var(--shortcut-color, var(--primary)) 50%, var(--text)); }
  .dashboard-module-name { font-size: .83rem; font-weight: 620; line-height: 1.3; overflow-wrap: anywhere; }
  .resource-message { margin: 0; padding: .75rem .8rem; color: var(--muted); font-size: .83rem; }
  .online-presence-list, .online-presence-empty { margin: 0; padding: .65rem .75rem; }
  .export-content { display: grid; gap: .6rem; padding: .75rem; }
  .export-content label { display: grid; min-width: 0; }
  .export-content select { min-width: 0; width: 100%; }
  .export-content .resource-message { padding: 0; }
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
  @container dashboard (max-width: 48rem) {
    .dashboard-overview { grid-template-columns: minmax(0, 1fr); }
    .dashboard-hero { grid-template-columns: minmax(0, 1fr); }
  }
  @container reports (max-width: 37rem) {
    .dashboard-grid > .report-card { grid-column: 1 / -1; }
  }
  @container dashboard (max-width: 23rem) {
    .dashboard-totals { grid-template-columns: minmax(0, 1fr); }
    .dashboard-total { align-items: center; padding: .42rem .5rem; }
    .dashboard-total span { grid-template-columns: minmax(0, 1fr) auto; align-items: center; }
    .dashboard-total strong { font-size: 1.14rem; }
    .dashboard-reports-heading { align-items: start; flex-direction: column; }
    .dashboard-reports-heading .filter-strip { display: flex; width: 100%; align-items: end; flex-wrap: wrap; }
    .dashboard-reports-heading .filter-strip label { flex: 1 1 8rem; }
  }
</style>
