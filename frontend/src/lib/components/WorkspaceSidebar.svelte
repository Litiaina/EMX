<script lang="ts">
  import { tabIndicator } from '../util/tabIndicator';
  import { focusDialog } from '../util/focusDialog';
  import Download from '@lucide/svelte/icons/download';
  import FileText from '@lucide/svelte/icons/file-text';
  import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
  import MessagesSquare from '@lucide/svelte/icons/messages-square';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import PanelLeftClose from '@lucide/svelte/icons/panel-left-close';
  import Settings2 from '@lucide/svelte/icons/settings-2';
  import LogOut from '@lucide/svelte/icons/log-out';
  import Search from '@lucide/svelte/icons/search';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import Blocks from '@lucide/svelte/icons/blocks';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import type { DeploymentConfig, ModuleDefinition } from '../api/domain';
  import type { Session } from '../api/types';
  import ModuleIcon from './ModuleIcon.svelte';
  import ProfileAvatar from './ProfileAvatar.svelte';
  import ModuleBrowser from './ModuleBrowser.svelte';
  import { matchingModules, orderedModules } from '../util/moduleNavigation';

  type View = 'search' | 'dashboard' | 'records' | 'collaboration' | 'drive' | 'files' | 'admin' | 'account';

  let {
    deployment,
    session,
    modules,
    moduleListStatus,
    view,
    selectedModuleUid,
    selectedModule,
    live,
    filesAvailable = false,
    open,
    mobile,
    onToggle,
    onRetryModules,
    onOpenSettings,
    onSignOut,
    onNavigate,
    onNavigateModule,
    onExport
  }: {
    deployment: DeploymentConfig;
    session: Session;
    modules: ModuleDefinition[];
    moduleListStatus: 'loading' | 'ready' | 'error';
    view: View;
    selectedModuleUid: string;
    selectedModule: ModuleDefinition | null;
    live: boolean;
    filesAvailable?: boolean;
    open: boolean;
    mobile: boolean;
    onToggle: () => void;
    onRetryModules: () => void;
    onOpenSettings: () => void;
    onSignOut: () => void;
    onNavigate: (view: View) => void;
    onNavigateModule: (uid: string) => void;
    onExport: () => void;
  } = $props();

  let moduleBrowserOpen = $state(false), modulesExpanded = $state(false), moduleQuery = $state('');
  const availableModules = $derived(orderedModules(modules));
  const shortcutMatches = $derived(matchingModules(availableModules, moduleQuery));
  const shortcuts = $derived(shortcutMatches.slice(0, 12));

  function chooseModule(uid: string) { moduleBrowserOpen = false; onNavigateModule(uid); }

  function initials(name: string) {
    return name.split(/\s+/).map((part) => part[0]).join('').slice(0, 2).toUpperCase();
  }
</script>

<aside id="workspace-navigation" class:open class="sidebar" aria-label="Workspace navigation" inert={mobile && !open} use:focusDialog={mobile && open} tabindex="-1">
  <header class="sidebar-account">
    <button class:active={view === 'account'} class="profile-button" type="button" title="My account" onclick={() => onNavigate('account')}>
      <span><ProfileAvatar userUid={session.uid} name={session.name} updatedAt={session.profile_photo_updated_at} /></span>
      <div><strong>{session.name}</strong><small>{session.email}</small></div>
    </button>
    <button class="sidebar-toggle" type="button" aria-label={mobile ? 'Close navigation' : 'Collapse navigation'} aria-controls="workspace-navigation" aria-expanded={open} data-dialog-initial-focus onclick={onToggle}>
      <PanelLeftClose size={17}/>
    </button>
  </header>

  <div class="sidebar-links">
  <nav class="main-nav tab-track" use:tabIndicator aria-label="Main navigation">
    {#if deployment.navigation.show_dashboard}
      <button class:active={view === 'dashboard'} aria-current={view === 'dashboard' ? 'page' : undefined} title={deployment.terminology.dashboard_label} onclick={() => onNavigate('dashboard')}>
        <span><LayoutDashboard size={18} /></span><b>{deployment.terminology.dashboard_label}</b>
      </button>
    {/if}
    <button class:active={view === 'search'} aria-current={view === 'search' ? 'page' : undefined} type="button" title="Search workspace" aria-label="Search workspace" onclick={() => onNavigate('search')}>
      <span><Search size={18}/></span><b>Search</b>
    </button>
    {#if availableModules.length || deployment.navigation.show_records}
      <button class:active={view === 'records'} class:expanded-trigger={open} title="Modules" aria-label="Modules" aria-current={view==='records'?'location':undefined} aria-expanded={open ? modulesExpanded : undefined} aria-haspopup={!open ? 'dialog' : undefined} aria-controls={open && modulesExpanded ? 'workspace-module-shortcuts' : undefined} onclick={() => { if (open) modulesExpanded = !modulesExpanded; else moduleBrowserOpen = true; }}>
        <span><Blocks size={18} /></span><b>Modules</b>{#if open}{#if modulesExpanded}<ChevronDown size={15}/>{:else}<ChevronRight size={15}/>{/if}{/if}
      </button>
      {#if open && modulesExpanded}
        <section id="workspace-module-shortcuts" class="module-shortcuts" aria-label="Module shortcuts">
          <button type="button" class="browse-modules" onclick={() => moduleBrowserOpen = true}><span><Search size={16}/></span><b>Browse all modules{moduleListStatus === 'ready' ? ` (${availableModules.length})` : ''}</b></button>
          {#if availableModules.length}<input type="search" aria-label="Filter module shortcuts" placeholder="Find a module…" bind:value={moduleQuery}/>{/if}
          <div class="module-shortcut-list">
            {#each shortcuts as module (module.uid)}<button class:active={view === 'records' && selectedModuleUid === module.uid} title={module.name} onclick={() => chooseModule(module.uid)}><span style={`color:${module.color}`}><ModuleIcon name={module.icon} size={17}/></span><b>{module.name}</b></button>{/each}
          </div>
          {#if !shortcutMatches.length}<p>{moduleListStatus === 'loading' ? 'Loading modules…' : moduleListStatus === 'error' ? 'Could not load modules.' : availableModules.length ? 'No matching modules.' : 'No modules available yet.'}</p>{:else if shortcutMatches.length > shortcuts.length}<p>Showing {shortcuts.length} of {shortcutMatches.length}. Browse all to see more.</p>{/if}
        </section>
      {/if}
    {/if}
    <button class:active={view === 'collaboration'} aria-current={view === 'collaboration' ? 'page' : undefined} title="Collaboration" onclick={() => onNavigate('collaboration')}>
      <span><MessagesSquare size={18} /></span><b>Collaboration</b>
    </button>
    {#if filesAvailable || session.access_level===0}<button class:active={view==='files'} aria-current={view==='files' ? 'page' : undefined} title="Files" onclick={()=>onNavigate('files')}><span><FolderOpen size={18}/></span><b>Files</b></button>{/if}
    <button class:active={view === 'drive'} aria-current={view === 'drive' ? 'page' : undefined} title="EMX Drive" onclick={() => onNavigate('drive')}><span><HardDrive size={18} /></span><b>EMX Drive</b></button>
    {#if session.access_level === 0}
      <button class:active={view === 'admin'} aria-current={view === 'admin' ? 'page' : undefined} title={deployment.terminology.administration_label} onclick={() => onNavigate('admin')}>
        <span><ShieldCheck size={18} /></span><b>{deployment.terminology.administration_label}</b>
      </button>
    {/if}
  </nav>

  {#if deployment.navigation.show_quick_actions}
    <section class="quick-actions">
      <span>Quick actions</span>
      {#if deployment.navigation.show_records}
        <button title={`Open ${(selectedModule?.singular_name || deployment.terminology.record_singular).toLowerCase()} workspace`} onclick={() => onNavigateModule(selectedModule?.uid || modules[0]?.uid || 'mx-default-records')}>
          <i><FileText size={16} /></i><b>Open workspace</b>
        </button>
      {/if}
      <button title="Export detailed records" onclick={onExport}>
        <i><Download size={16} /></i><b>Export records</b>
      </button>
    </section>
  {/if}

  </div>

  <footer class="sidebar-foot">
    <nav class="utility-nav" aria-label="Account actions">
      <button type="button" title="Personal settings" onclick={onOpenSettings}><Settings2 size={17}/><b>Personal settings</b></button>
      <button type="button" title="Sign out" onclick={onSignOut}><LogOut size={17}/><b>Sign out</b></button>
    </nav>
    <div class="sidebar-brand">
      {#if deployment.branding.logo_url}
        <img src={deployment.branding.logo_url} alt="" />
      {:else}
        <span class="brand-initials">{initials(deployment.branding.display_name)}</span>
      {/if}
      <strong>{deployment.branding.display_name}</strong>
      <span class="sidebar-status" class:online={live} title={live ? 'Live sync connected' : 'Reconnecting live sync'} aria-label={live ? 'Live sync connected' : 'Reconnecting live sync'}></span>
    </div>
  </footer>
</aside>

{#if moduleBrowserOpen}<ModuleBrowser modules={availableModules} status={moduleListStatus} onRetry={onRetryModules} selectedModuleUid={view === 'records' ? selectedModuleUid : ''} onChoose={chooseModule} onClose={() => moduleBrowserOpen = false}/>{/if}

<style>
  .main-nav .expanded-trigger { grid-template-columns: 1.75rem minmax(0, 1fr) 1rem; padding-right: .6rem; }
  .module-shortcuts { min-width: 0; border-left: 1px solid var(--line); margin: .3rem .35rem .55rem 1.05rem; padding-left: .5rem; }
  .module-shortcuts input { width: 100%; min-width: 0; font-size: .82rem; margin: .3rem 0; }
  .module-shortcut-list { max-height: 32dvh; min-height: 0; overflow: auto; }
  .module-shortcuts p { font-size: .77rem; line-height: 1.4; color: var(--muted); margin: .45rem .25rem; }
</style>
