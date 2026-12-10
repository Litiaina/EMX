<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import FileText from '@lucide/svelte/icons/file-text';
  import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import Upload from '@lucide/svelte/icons/upload';
  import type { AuditPage, DeploymentConfig } from '../../api/domain';
  import { requestConfirmation } from '../../confirmation';
  import { DEFAULT_BRANDING } from '../../util/branding';
  import { APPEARANCE_PRESETS, DEFAULT_APPEARANCE, primaryForeground, appearancePalettes, cornerSizes, textSize, workspaceFont, workspaceFonts } from '../../util/appearance';
  import { loadAudit, loadDeployment, saveDeployment, uploadDeploymentLogo } from '../../api/workspace';
  import { apiJson } from '../../api/client';

  let { section = 'deployment' }: { section?: 'deployment' | 'audit' } = $props();

  let config = $state<DeploymentConfig | null>(null); let configRevision = $state(0);
  let audit = $state<AuditPage | null>(null); let auditPage = $state(1); let auditUser = $state(''); let auditAction = $state(''); let auditResult = $state('all');
  let alive = true;
  let storage = $state<{owners: number; pools: number; writable_pools: number}>();
  let storageError = $state('');
  let storageLoading = $state(false);
  let loading = $state(true); let busy = $state(''); let error = $state(''); let notice = $state('');
  let logoFile = $state<File | null>(null); let logoProgress = $state(0);
  const auditDay = $derived((audit?.data || []).filter((entry) => { const value = entry.created_at > 10_000_000_000 ? entry.created_at : entry.created_at * 1000; return value >= Date.now() - 86_400_000; }).length);
  const auditFailed = $derived((audit?.data || []).filter((entry) => !entry.success).length);
  const auditActors = $derived(new Set((audit?.data || []).map((entry) => entry.actor_uid).filter(Boolean)).size);

  onMount(() => {
    if (section === 'audit') void filterAudit();
    else { void loadIdentity(); void loadStorage(); }
  });
  onDestroy(() => { alive = false; });
  async function loadStorage() {
    if (storageLoading) return;
    storageLoading = true;
    try {
      const result = await apiJson<{owners: number; pools: number; writable_pools: number}>(
        '/mx/v1/admin/storage-status', { cache: 'no-store', timeoutMs: 5000, maxAttempts: 1 },
      );
      if (alive) { storage = result; storageError = ''; }
    } catch {
      if (alive) storageError = 'Could not confirm N1 storage status.';
    } finally { storageLoading = false; }
  }
  async function loadIdentity() {
    loading = true;
    try {
      const deployment = await loadDeployment();
      if (!alive) return;
      config = deployment.config;
      configRevision = deployment.revision;
      error = '';
    } catch (reason) { if (alive) fail(reason); }
    finally { if (alive) loading = false; }
  }
  function fail(reason: unknown) { error = reason instanceof Error ? reason.message : 'The operation failed.'; notice = ''; }
  function success(value: string) { notice = value; error = ''; }
  async function saveIdentity(event: SubmitEvent) { event.preventDefault(); if (!config) return; if (!config.navigation.show_dashboard && !config.navigation.show_records) return fail(new Error('At least Dashboard or Records must remain visible.')); busy = 'deployment'; try { const result = await saveDeployment(config); configRevision = result.revision; success('Deployment identity saved. Reloaded clients receive it through live sync.'); } catch (reason) { fail(reason); } finally { busy = ''; } }
  async function uploadLogo() { if (!logoFile || !config) return; busy = 'logo'; logoProgress = 0; try { const result = await uploadDeploymentLogo(logoFile, (loaded,total) => logoProgress = total ? Math.round(loaded / total * 100) : 0); config = result.config; logoFile = null; success('Logo uploaded to N1 and published across EMX.'); } catch (reason) { fail(reason); } finally { busy = ''; } }
  async function filterAudit(event?: SubmitEvent) {
    event?.preventDefault();
    busy = 'audit'; error = '';
    try {
      const result = await loadAudit(auditPage, auditUser, auditAction, auditResult);
      if (alive) audit = result;
    } catch (reason) { if (alive) fail(reason); }
    finally { if (alive) { busy = ''; loading = false; } }
  }
  async function pageAudit(page: number) { auditPage = page; await filterAudit(); }
  function when(value: number | null) { if (!value) return '—'; return new Date(value > 10_000_000_000 ? value : value * 1000).toLocaleString(); }
  function actionLabel(action: string) {
    const labels: Record<string, string> = {
      'record.create': 'Created record', 'record.update': 'Updated record', 'record.delete': 'Deleted record',
      'attachment.upload': 'Uploaded attachment', 'attachment.delete': 'Deleted attachment', 'attachment.preview': 'Previewed attachment', 'attachment.download': 'Downloaded attachment',
      'account.list': 'Viewed accounts', 'account.create': 'Created account', 'account.modify': 'Changed account', 'account.delete': 'Deleted account',
      'account.self.modify': 'Changed own account', 'account.self.delete': 'Deleted own account', 'account.self.profile': 'Updated own profile', 'account.self.password': 'Changed own password',
      'account.self.2fa.enroll': 'Changed own 2FA enrollment', 'account.self.2fa.disable': 'Disabled own 2FA', 'account.self.recovery-codes.regenerate': 'Regenerated recovery codes',
      'account.admin.password-reset': 'Reset account password', 'account.admin.security-reset': 'Reset account authenticator',
      'database.query': 'Ran database query', 'audit.view': 'Viewed audit log',
      'backup.create': 'Created database backup', 'backup.verify': 'Verified database backup', 'backup.download': 'Downloaded database backup',
      'module.delete': 'Deleted module',
      'schema.field.create': 'Created record field', 'schema.field.update': 'Changed record field', 'schema.order.update': 'Reordered record fields',
      'dashboard.config.update': 'Published dashboard', 'storage.layout.update': 'Changed N1 storage layout', 'deployment.config.update': 'Changed deployment identity'
    };
    return labels[action] || action.replace(/[._-]+/g, ' ').replace(/\b\w/g, (letter) => letter.toUpperCase());
  }
  async function restoreDefaults() {
    if (!config || !await requestConfirmation({ title: 'Restore EMX identity defaults?', description: 'Only this form will be reset. Nothing changes for users until you save the deployment identity.', confirmLabel: 'Restore defaults', tone: 'primary' })) return;
    config = {
      branding: { ...DEFAULT_BRANDING },
      appearance: { ...DEFAULT_APPEARANCE },
      terminology: { record_singular: 'Record', record_plural: 'Records', dashboard_label: 'Dashboard', administration_label: 'Administration' },
      navigation: { show_dashboard: true, show_records: true, show_quick_actions: true, default_workspace: 'dashboard' },
      collaboration: { message_page_size: 256 }
    };
    success('Standard EMX settings restored in the editor. Save identity to publish them.');
  }
  function applyPreset() {
    if (!config) return;
    const selected = APPEARANCE_PRESETS[config.appearance.preset];
    if (selected) [config.appearance.primary_color, config.appearance.sidebar_color] = selected;
  }
</script>

<div class={`operations-section operations-section-${section}`}>
{#if notice}<div class="notice success">{notice}</div>{/if}{#if error}<div class="notice error">{error}</div>{/if}
{#if section === 'deployment'}
<section class="panel section-panel" aria-label="N1 storage">
  <div class="panel-heading">
    <div>
      <h2>N1 storage</h2>
      {#if storageError}<p class="muted" role="status">{storageError}</p>
      {:else if storage}
        <p class="muted">{storage.owners} enrolled {storage.owners === 1 ? 'owner' : 'owners'} · {storage.writable_pools} of {storage.pools} pools accepting new files</p>
        {#if storage.writable_pools === 0}<p class="muted">File uploads require an active, verified pool. Ask the operator to check the N1 connection and pool configuration.</p>{/if}
      {:else}<p class="muted" role="status">Checking N1 placement…</p>{/if}
    </div>
    <button class="button" type="button" disabled={storageLoading} onclick={() => void loadStorage()}>Check status</button>
  </div>
</section>
{#if loading}<p class="muted" role="status">Loading deployment settings…</p>
{:else if !config}<button class="button" type="button" onclick={() => void loadIdentity()}>Retry loading settings</button>
{:else}
  <form class="panel deployment-form" onsubmit={saveIdentity}>
    <div class="panel-heading"><div><h2>Deployment identity</h2><p class="muted">Branding, appearance, terminology, and navigation · revision {configRevision}</p></div><div class="inline-actions"><button class="button" type="button" onclick={restoreDefaults}>Restore EMX defaults</button><button class="button primary" disabled={busy === 'deployment'}>Save identity</button></div></div>
    <div class="settings-grid">
      <div class="settings-column">
        <fieldset><legend>Branding</legend><label>Display name<input bind:value={config.branding.display_name} /></label><label>Subtitle<input bind:value={config.branding.subtitle} /></label><label>Organization<input bind:value={config.branding.organization_name} /></label><label>Logo URL<input bind:value={config.branding.logo_url} /></label></fieldset>
        <fieldset><legend>Terminology</legend><label>Record singular<input bind:value={config.terminology.record_singular} /></label><label>Record plural<input bind:value={config.terminology.record_plural} /></label><label>Dashboard label<input bind:value={config.terminology.dashboard_label} /></label><label>Administration label<input bind:value={config.terminology.administration_label} /></label></fieldset>
        <fieldset><legend>Navigation</legend><label class="checkbox"><input type="checkbox" bind:checked={config.navigation.show_dashboard} /> Show dashboard</label><label class="checkbox"><input type="checkbox" bind:checked={config.navigation.show_records} /> Show records</label><label class="checkbox"><input type="checkbox" bind:checked={config.navigation.show_quick_actions} /> Show quick actions</label><label>Default workspace<select bind:value={config.navigation.default_workspace}><option value="dashboard">Dashboard</option><option value="records">Records</option></select></label></fieldset>
      </div>
      <div class="settings-column">
        <fieldset>
          <legend>Workspace appearance</legend>
          <label>Palette<select bind:value={config.appearance.preset} onchange={applyPreset}>
            {#each appearancePalettes as palette}<option value={palette.key}>{palette.label}</option>{/each}
            {#if config.appearance.preset==='sage'}<option value="sage">Saved Sage palette</option>{/if}
            <option value="custom">Custom</option>
          </select></label>
          <div class="appearance-pair">
            <label>Primary color<input bind:value={config.appearance.primary_color} type="color" disabled={config.appearance.preset!=='custom'} /></label>
            <label>Sidebar color<input bind:value={config.appearance.sidebar_color} type="color" disabled={config.appearance.preset!=='custom'} /></label>
          </div>
          <label>Default theme<select bind:value={config.appearance.default_theme}><option value="light">Light</option><option value="dark">Dark</option><option value="system">System</option></select></label>
          <div class="appearance-pair">
            <label>Default interface font<select value={config.appearance.font_family || 'system'} onchange={event=>{if(config)config.appearance.font_family=event.currentTarget.value;}}>
              {#each workspaceFonts as font}<option value={font.value}>{font.label}</option>{/each}
            </select></label>
            <label>Default text size<input type="number" min="10" max="32" required bind:value={config.appearance.font_size_px} /></label>
          </div>
          <label>Corner style<select bind:value={config.appearance.radius}>{#each Object.keys(cornerSizes) as shape}<option value={shape}>{shape[0].toUpperCase()+shape.slice(1)}</option>{/each}</select></label>
          <label>Density<select bind:value={config.appearance.density}><option value="compact">Compact</option><option value="normal">Normal</option><option value="comfortable">Comfortable</option></select></label>
          <label>Content width<select bind:value={config.appearance.content_width}><option value="standard">Standard</option><option value="wide">Wide</option><option value="full">Full width</option></select></label>
          <p class="muted">These defaults apply to accounts that inherit them. Fonts use the browser’s installed typefaces.</p>
        </fieldset>
        <fieldset><legend>Collaboration</legend><label>Messages per page<input bind:value={config.collaboration.message_page_size} type="number" min="32" max="512" step="32" /></label><p class="muted">EMX loads this many recent messages, then automatically fetches older pages as people scroll upward. Default: 256.</p></fieldset>
      </div>
    </div>
    <section class="identity-preview" style:--preview-primary={config.appearance.primary_color} style:--preview-sidebar={config.appearance.sidebar_color} style:font-family={workspaceFont(config.appearance.font_family).stack} style:--preview-typography={`${textSize(config.appearance.font_size_px)/16}rem`} style:border-radius={cornerSizes[config.appearance.radius]}><aside><div class="preview-logo">{#if config.branding.logo_url}<img src={config.branding.logo_url} alt="" />{:else}{config.branding.display_name.slice(0, 2).toUpperCase()}{/if}</div><strong>{config.branding.display_name || 'EMX'}</strong><small>{config.branding.subtitle || 'Information system'}</small>{#if config.branding.organization_name}<small>{config.branding.organization_name}</small>{/if}<nav>{#if config.navigation.show_dashboard}<span class="active"><LayoutDashboard size={13} />{config.terminology.dashboard_label || 'Dashboard'}</span>{/if}{#if config.navigation.show_records}<span><FileText size={13} />{config.terminology.record_plural || 'Records'}</span>{/if}<span><ShieldCheck size={13} />{config.terminology.administration_label || 'Administration'}</span></nav></aside><main><small>Live preview</small><h3>{config.terminology.dashboard_label || 'Dashboard'}</h3><p class="identity-font-sample">{config.terminology.record_singular || 'Record'} · Details and status</p><span class="identity-sample-action" style:color={primaryForeground(config.appearance.primary_color)}>New {config.terminology.record_singular.toLowerCase() || 'record'}</span></main></section>
  </form>

<section class="panel section-panel"><div class="panel-heading"><div><h2>System logo</h2><p class="muted">Upload PNG, JPEG, WebP, or GIF. EMX stores it in N1 and uses the same asset on sign-in, navigation, and browser metadata.</p></div>{#if config?.branding.logo_url}<img class="branding-logo-preview" src={config.branding.logo_url} alt="Current system logo" />{/if}</div><div class="logo-upload-row"><label class="file-picker"><span class="file-picker-icon"><Upload size={19} /></span><span class="file-picker-copy"><strong>{logoFile?.name || 'Choose a logo image'}</strong><small>Maximum 5 MiB</small></span><input type="file" accept="image/png,image/jpeg,image/webp,image/gif" onchange={(event) => logoFile = event.currentTarget.files?.[0] || null} /></label><button class="button primary" onclick={uploadLogo} disabled={!logoFile || busy === 'logo'}>{busy === 'logo' ? `Uploading ${logoProgress}%…` : 'Upload to N1'}</button></div></section>

{/if}
{:else}
{#if loading}
  <p class="muted" role="status">Loading audit log…</p>
{:else}
<section class="panel section-panel"><div class="panel-heading"><div><h2>Audit log</h2><p class="muted">{audit?.total || 0} security and data event{audit?.total === 1 ? '' : 's'}.</p></div></div><div class="audit-summary"><div><span>Loaded events</span><strong>{audit?.data.length || 0}</strong></div><div><span>Within 24 hours</span><strong>{auditDay}</strong></div><div><span>Failed in this page</span><strong>{auditFailed}</strong></div><div><span>Actors in this page</span><strong>{auditActors}</strong></div></div><form class="audit-filters" onsubmit={(event) => { auditPage = 1; void filterAudit(event); }}><input bind:value={auditUser} placeholder="User, email, or UID" /><input bind:value={auditAction} placeholder="Action, route, or target" /><select bind:value={auditResult}><option value="all">All results</option><option value="success">Successful</option><option value="failed">Failed</option></select><button class="button">Filter</button></form><div class="table-wrap"><table><thead><tr><th>Time</th><th>Actor</th><th>Action</th><th>Target</th><th>Result</th></tr></thead><tbody>{#if !(audit?.data.length)}<tr><td colspan="5">{error ? 'Audit events are unavailable.' : 'No audit events match these filters.'}</td></tr>{/if}{#each audit?.data || [] as row}<tr><td>{when(row.created_at)}</td><td><strong>{row.actor_name}</strong><small class="block">{row.actor_email}</small></td><td><strong>{actionLabel(row.action)}</strong><small class="block">{row.method} {row.path} · {row.action}</small></td><td>{row.target_uid || '—'}</td><td><span class:success-text={row.success} class:error-text={!row.success}>{row.status_code} · {row.success ? 'success' : 'failed'}</span></td></tr>{/each}</tbody></table></div><div class="pagination"><button class="button" disabled={(audit?.page || 1) <= 1} onclick={() => pageAudit((audit?.page || 1) - 1)}>Previous</button><span>Page {audit?.total_pages ? audit.page : 0} of {audit?.total_pages || 0}</span><button class="button" disabled={!audit?.has_next} onclick={() => pageAudit((audit?.page || 1) + 1)}>Next</button></div></section>
{/if}
{/if}
</div>

<style>
  .appearance-pair { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:.6rem; }
  .identity-font-sample { font-size:var(--preview-typography); }
  .identity-sample-action { justify-self:start; padding:.35rem .6rem; border-radius:var(--control-radius); background:var(--preview-primary); }
  @media (max-width:480px) { .appearance-pair { grid-template-columns:minmax(0,1fr); } }
  /* Deployment only: independent stacks prevent Appearance's height from
     creating blank space between Branding and Terminology. Do not restyle Drive. */
  .deployment-form { container: deployment-settings / inline-size; }
  .settings-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); align-items: start; gap: 1rem; }
  .settings-column { min-width: 0; display: grid; align-content: start; gap: 1rem; }
  .settings-grid fieldset { min-width: 0; display: grid; align-content: start; gap: .75rem; }
  .settings-grid label { min-width: 0; align-self: start; font-size: calc(.75rem * var(--font-scale)); font-weight: 600; }
  .settings-grid input:not([type='checkbox']), .settings-grid select {
    width: 100%; min-width: 0;
    height: max(calc(2.375rem * var(--interface-factor)), calc(.8125rem * var(--font-scale) * 1.4 + 1rem * var(--interface-factor) + 2px));
    min-height: 0;
    padding: calc(.5rem * var(--interface-factor)) calc(.65rem * var(--interface-factor));
    font-size: calc(.8125rem * var(--font-scale)); font-weight: 400; line-height: 1.4;
  }
  .settings-grid input[type='color'] { padding: .25rem; }
  .settings-grid p { margin: 0; font-size: calc(.75rem * var(--font-scale)); }
  .deployment-form > .panel-heading { flex-wrap: wrap; }
  @container deployment-settings (max-width: 48rem) {
    .settings-grid { grid-template-columns: minmax(0, 1fr); }
  }
  @media (max-width: 600px) {
    .deployment-form > .panel-heading > .inline-actions { width: 100%; }
    .deployment-form > .panel-heading > .inline-actions .button { flex: 1 1 auto; }
  }
</style>
