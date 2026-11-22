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
  <nav class="admin-subnav segments" aria-label={`${administrationLabel} sections`}><button aria-pressed={tab === 'accounts'} onclick={() => setTab('accounts')} title="Accounts"><UsersRound size={15} /><span>Accounts</span></button><button aria-pressed={tab === 'files-access'} onclick={() => setTab('files-access')}><FolderKey size={15}/><span>Files access</span></button><button aria-pressed={tab === 'schema'} onclick={() => setTab('schema')} title="Modules and fields"><Blocks size={15} /><span>Modules & fields</span></button><button aria-pressed={tab === 'dashboard'} onclick={() => setTab('dashboard')} title={dashboardLabel}><LayoutDashboard size={15} /><span>{dashboardLabel}</span></button><button aria-pressed={tab === 'trash'} onclick={() => setTab('trash')} title="Trash"><Trash2 size={15} /><span>Trash</span></button><button aria-pressed={tab === 'deployment'} onclick={() => setTab('deployment')} title="Deployment"><ServerCog size={15} /><span>Deployment</span></button><button aria-pressed={tab === 'backups'} onclick={() => setTab('backups')} title="Backups"><Archive size={15} /><span>Backups</span></button><button aria-pressed={tab === 'updates'} onclick={() => setTab('updates')} title="Updates"><RefreshCw size={15} /><span>Updates</span></button><button aria-pressed={tab === 'audit'} onclick={() => setTab('audit')} title="Audit"><ScrollText size={15} /><span>Audit</span></button></nav>
  <div class="admin-content">
    {#if tab === 'deployment'}<UploadLimitsSettings />{/if}
    {#if tab === 'updates'}<UpdatesAdmin {revision} />{:else}
      {#key panelRevision}
        {#if tab === 'accounts'}<AccountsAdmin {session} />{:else if tab === 'files-access'}<FilesAccessAdmin onChanged={onFilesAccessChanged} />{:else if tab === 'schema'}<SchemaAdmin {session} />{:else if tab === 'dashboard'}<DashboardAdmin />{:else if tab === 'trash'}<TrashAdmin />{:else}<OperationsAdmin section={tab} />{/if}
      {/key}
    {/if}
  </div>
</section>
