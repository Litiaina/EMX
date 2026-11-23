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
  import UploadLimitsSettings from './admin/UploadLimitsSettings.svelte';
  let { session, revision = 0, refreshRevision = 0, administrationLabel = 'Administration', dashboardLabel = 'Dashboard', onFilesAccessChanged = () => {} }: { session: Session; revision?: number; refreshRevision?: number; administrationLabel?: string; dashboardLabel?: string; onFilesAccessChanged?: () => void } = $props();
  let tab = $state<'accounts' | 'files-access' | 'schema' | 'dashboard' | 'trash' | 'deployment' | 'backups' | 'updates' | 'audit'>('accounts');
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
  // A live reconnect is not permission to discard a form. Read-only lists may
  // reload in the background; editor panels remount only on explicit Refresh.
  const panelRevision = $derived(tab === 'audit' || tab === 'trash' ? revision : refreshRevision);
  onMount(() => {
    const route = new URLSearchParams(location.hash.split('?')[1] || '');
    if (route.has('module')) { tab = 'schema'; return; }
    if (route.get('section') === 'files-access') { tab = 'files-access'; return; }
    const stored = localStorage.getItem('mx_admin_tab');
    switch (stored) {
      case 'operations': tab = 'deployment'; break;
      case 'accounts': case 'files-access': case 'schema': case 'dashboard':
      case 'trash': case 'deployment': case 'backups': case 'updates': case 'audit':
        tab = stored;
    }
  });
  function setTab(next: typeof tab) { tab = next; localStorage.setItem('mx_admin_tab', next); }
  onMount(()=>{const open=()=>setTab('updates');window.addEventListener('mx:open-updates',open);return()=>window.removeEventListener('mx:open-updates',open);});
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
    {#if tab === 'updates'}<UpdatesAdmin {revision} />{:else}
      {#key panelRevision}
        {#if tab === 'accounts'}<AccountsAdmin {session} />{:else if tab === 'files-access'}<FilesAccessAdmin onChanged={onFilesAccessChanged} />{:else if tab === 'schema'}<SchemaAdmin {session} />{:else if tab === 'dashboard'}<DashboardAdmin />{:else if tab === 'trash'}<TrashAdmin />{:else}<OperationsAdmin section={tab} />{/if}
      {/key}
    {/if}
  </div>
</section>
