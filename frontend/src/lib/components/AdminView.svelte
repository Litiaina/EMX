<script lang="ts">
  import { onMount } from 'svelte';
  import Archive from '@lucide/svelte/icons/archive';
  import FolderKey from '@lucide/svelte/icons/folder-key';
  import Blocks from '@lucide/svelte/icons/blocks';
  import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import ScrollText from '@lucide/svelte/icons/scroll-text';
  import ServerCog from '@lucide/svelte/icons/server-cog';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import UsersRound from '@lucide/svelte/icons/users-round';
  import type { Session } from '../api/types';
  import { tabIndicator, tabPanel } from '../util/tabIndicator';
  import AccountsAdmin from './admin/AccountsAdmin.svelte';
  import DashboardAdmin from './admin/DashboardAdmin.svelte';
  import FilesAccessAdmin from './admin/FilesAccessAdmin.svelte';
  import OperationsAdmin from './admin/OperationsAdmin.svelte';
  import SchemaAdmin from './admin/SchemaAdmin.svelte';
  import TrashAdmin from './admin/TrashAdmin.svelte';
  import UpdatesAdmin from './admin/UpdatesAdmin.svelte';
  import BackupsAdmin from './admin/BackupsAdmin.svelte';
  import UploadLimitsSettings from './admin/UploadLimitsSettings.svelte';
  let { session, revision = 0, refreshRevision = 0, administrationLabel = 'Administration', dashboardLabel = 'Dashboard', onFilesAccessChanged = () => {} }: { session: Session; revision?: number; refreshRevision?: number; administrationLabel?: string; dashboardLabel?: string; onFilesAccessChanged?: () => void } = $props();
  const tabs = $derived([
    { id: 'accounts', label: 'Accounts', icon: UsersRound },
    { id: 'files-access', label: 'Files access', icon: FolderKey },
    { id: 'schema', label: 'Modules & fields', title: 'Modules and fields', icon: Blocks },
    { id: 'dashboard', label: dashboardLabel, icon: LayoutDashboard },
    { id: 'trash', label: 'Trash', icon: Trash2 },
    { id: 'deployment', label: 'Deployment', icon: ServerCog },
    { id: 'backups', label: 'Backups', icon: Archive },
    { id: 'updates', label: 'Updates', icon: RefreshCw },
    { id: 'audit', label: 'Audit', icon: ScrollText },
  ] as const);
  let tab = $state(readTab());
  // A live reconnect is not permission to discard a form. Read-only lists may
  // reload in the background; editor panels remount only on explicit Refresh.
  const panelRevision = $derived(tab === 'audit' || tab === 'trash' ? revision : refreshRevision);
  function readTab() {
    const route = new URLSearchParams(location.hash.split('?')[1] || '');
    if (route.has('module')) return 'schema';
    let section = route.get('section');
    if (!section) {
      try { section = localStorage.getItem('mx_admin_tab'); } catch { /* Use the default when storage is unavailable. */ }
    }
    return tabs.find(item => item.id === (section === 'operations' ? 'deployment' : section))?.id ?? 'accounts';
  }
  onMount(() => {
    const syncTabFromHash = () => { if (/^#\/?admin(?:\?|$)/.test(location.hash)) tab = readTab(); };
    window.addEventListener('hashchange', syncTabFromHash);
    return () => window.removeEventListener('hashchange', syncTabFromHash);
  });
  function setTab(next: typeof tab) {
    if (next === tab) return;
    // Give the initial section a stable URL before adding a history entry.
    if (/^#\/?admin$/.test(location.hash)) history.replaceState(null, '', `#admin?section=${tab}`);
    tab = next;
    try { localStorage.setItem('mx_admin_tab', next); } catch { /* The URL still preserves navigation. */ }
    location.hash = `admin?section=${next}`;
  }
</script>

<section class="workspace-page admin-page" aria-labelledby="administration-title">
  <h1 id="administration-title">{administrationLabel}</h1>
  <nav class="admin-subnav segments tab-track" use:tabIndicator aria-label={`${administrationLabel} sections`}>
    {#each tabs as item (item.id)}
      <button type="button" aria-pressed={tab === item.id} onclick={() => setTab(item.id)} title={'title' in item ? item.title : item.label}>
        <item.icon size={15} /><span>{item.label}</span>
      </button>
    {/each}
  </nav>
  <div class="admin-content tab-panel" use:tabPanel={tabs.findIndex(item => item.id === tab)}>
    {#if tab === 'deployment'}<UploadLimitsSettings />{/if}
    {#if tab === 'updates'}<UpdatesAdmin {revision} />{:else if tab === 'backups'}<BackupsAdmin />{:else}
      {#key `${tab}:${panelRevision}`}
        {#if tab === 'accounts'}<AccountsAdmin {session} />{:else if tab === 'files-access'}<FilesAccessAdmin onChanged={onFilesAccessChanged} />{:else if tab === 'schema'}<SchemaAdmin {session} />{:else if tab === 'dashboard'}<DashboardAdmin />{:else if tab === 'trash'}<TrashAdmin />{:else}<OperationsAdmin section={tab} />{/if}
      {/key}
    {/if}
  </div>
</section>

<style>
  .admin-page > .admin-subnav {
    width: 100%;
    flex-wrap: wrap;
    gap: .125rem .25rem;
    overflow: visible;
    padding: 0 0 .125rem;
    margin-bottom: .8rem;
    border-bottom: 1px solid var(--line);
    border-radius: 0;
    background: transparent;
  }
  .admin-subnav > button {
    width: auto;
    min-width: 0;
    min-height: calc(2.4rem * var(--interface-factor));
    padding: .4rem .65rem;
    font-size: calc(.81rem * var(--font-scale));
    color: var(--muted);
  }
  .admin-subnav > button > span {
    position: static;
    width: auto;
    height: auto;
    overflow: visible;
    clip-path: none;
  }
  .admin-subnav > button[aria-pressed='true'] {
    color: var(--primary-text);
    border-color: transparent;
    background: transparent;
    box-shadow: none;
  }
  .admin-subnav:not(:global([data-tab-marker])) > button[aria-pressed='true'] {
    box-shadow: inset 0 -2px var(--primary);
  }
  .admin-subnav:global([data-tab-marker])::before {
    border: 0;
    border-radius: 0;
    background: transparent;
    box-shadow: inset 0 -2px var(--primary);
  }
</style>
