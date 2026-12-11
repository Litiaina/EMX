<script lang="ts">
  import { tick } from 'svelte';
  import Ellipsis from '@lucide/svelte/icons/ellipsis';
  import Bell from '@lucide/svelte/icons/bell';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import LogOut from '@lucide/svelte/icons/log-out';
  import PanelLeftOpen from '@lucide/svelte/icons/panel-left-open';
  import PanelLeftClose from '@lucide/svelte/icons/panel-left-close';
  import MoonStar from '@lucide/svelte/icons/moon-star';
  import Settings from '@lucide/svelte/icons/settings';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Search from '@lucide/svelte/icons/search';
  import UserRound from '@lucide/svelte/icons/user-round';
  import NotificationCenter from './NotificationCenter.svelte';

  let {
    productName,
    viewTitle,
    live,
    navigationOpen,
    notificationRevision,
    unreadNotifications,
    onToggleNavigation,
    onSearch,
    onRefresh,
    onOpenSettings,
    onToggleTheme,
    onOpenAccount,
    onSignOut,
    onUnread,
    onOpenNotification
  }: {
    productName: string;
    viewTitle: string;
    live: boolean;
    navigationOpen: boolean;
    notificationRevision: number;
    unreadNotifications: number;
    onToggleNavigation: () => void;
    onSearch: () => void;
    onRefresh: () => void;
    onOpenSettings: () => void;
    onToggleTheme: () => void;
    onOpenAccount: () => void;
    onSignOut: () => void;
    onUnread: (count: number) => void;
    onOpenNotification: (item: import('../api/domain').MxNotification) => void;
  } = $props();

  let notificationsOpen = $state(false);
  let moreOpen = $state(false);
  let moreButton: HTMLButtonElement;
  let moreMenu = $state<HTMLDivElement>();
  let notificationAnchor = $state<HTMLDivElement>();
  let notificationButton: HTMLButtonElement;
  const navigationLabel = $derived(navigationOpen ? 'Collapse navigation' : 'Open navigation');
  const searchShortcut = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘ K' : 'Ctrl K';

  function dismissNotifications(event: PointerEvent) {
    if (moreOpen && event.target instanceof Element && !event.target.closest('.topbar-more')) moreOpen=false;
    if (!notificationsOpen || !(event.target instanceof Node) || notificationAnchor?.contains(event.target)) return;
    notificationsOpen = false;
  }
  function notificationKeydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.key !== 'Escape') return;
    if(moreOpen&&event.key==='Escape'){event.preventDefault();moreOpen=false;moreButton?.focus();return;}
    if (notificationsOpen && !notificationButton.closest('[inert]')) { event.preventDefault(); closeNotifications(); }
  }
  function closeNotifications() {
    notificationsOpen = false;
    notificationButton.focus();
  }
  async function toggleMore(){moreOpen=!moreOpen;if(moreOpen){await tick();moreMenu?.querySelector<HTMLButtonElement>('button')?.focus();}}
  function moreKeydown(event:KeyboardEvent){
    if(event.key==='Tab'){moreOpen=false;return;}
    if(!['ArrowDown','ArrowUp','Home','End'].includes(event.key))return;
    event.preventDefault();const items=[...moreMenu?.querySelectorAll<HTMLButtonElement>('button')||[]];const index=items.indexOf(document.activeElement as HTMLButtonElement);
    items[event.key==='Home'?0:event.key==='End'?items.length-1:(index+(event.key==='ArrowUp'?-1:1)+items.length)%items.length]?.focus();
  }
  function moreAction(action:()=>void){moreOpen=false;moreButton?.focus();action();}
</script>

<svelte:window onpointerdown={dismissNotifications} onkeydown={notificationKeydown} />

<header class="workspace-topbar">
  <button id="workspace-navigation-trigger" class="topbar-tool navigation-trigger" type="button" title={navigationLabel} aria-label={navigationLabel} aria-expanded={navigationOpen} aria-controls="workspace-navigation" onclick={onToggleNavigation}>
    {#if navigationOpen}<PanelLeftClose size={18} aria-hidden="true"/>{:else}<PanelLeftOpen size={18} aria-hidden="true"/>{/if}
  </button>
  <div class="topbar-inner">
  <div class="topbar-context">
    <div class="workspace-identity"><span>{productName}</span><ChevronRight size={14} class="breadcrumb-separator" aria-hidden="true"/><strong title={viewTitle}>{viewTitle}</strong></div>
  </div>
  <button class="workspace-search-command" type="button" title="Search across EMX" aria-label="Open workspace search" aria-keyshortcuts="Control+K Meta+K" onclick={onSearch}>
    <Search size={17} aria-hidden="true"/><span>Search workspace</span><kbd aria-hidden="true">{searchShortcut}</kbd>
  </button>
  <div class="desktop-actions">
    <span class:online={live} class="topbar-live" title={live ? 'Live sync connected' : 'Reconnecting'}><i></i><span>{live ? 'Live' : 'Reconnecting'}</span></span>
    <button class="topbar-tool refresh-button secondary-tool" type="button" title="Refresh current workspace" aria-label="Refresh current workspace" onclick={onRefresh}><RefreshCw size={17} /></button>
    <div class="notification-anchor" bind:this={notificationAnchor}>
      <button bind:this={notificationButton} class="topbar-tool notification-button" type="button" title="Notifications" aria-label={`Notifications${unreadNotifications ? `, ${unreadNotifications} unread` : ''}`} aria-expanded={notificationsOpen} onclick={() => notificationsOpen = !notificationsOpen}>
        <Bell size={17} />{#if unreadNotifications}<span>{unreadNotifications > 99 ? '99+' : unreadNotifications}</span>{/if}
      </button>
      {#if notificationsOpen}<NotificationCenter revision={notificationRevision} onUnread={onUnread} onOpen={onOpenNotification} onClose={closeNotifications} />{/if}
    </div>
    <div class="topbar-more"><button bind:this={moreButton} class="topbar-tool" type="button" title="More workspace actions" aria-label="More workspace actions" aria-haspopup="menu" aria-expanded={moreOpen} onclick={()=>void toggleMore()}><Ellipsis size={19}/></button>
      {#if moreOpen}<div bind:this={moreMenu} class="topbar-more-menu" role="menu" aria-label="Workspace actions" tabindex="-1" onkeydown={moreKeydown}><button type="button" role="menuitem" onclick={()=>moreAction(onRefresh)}><RefreshCw size={17}/>Refresh workspace</button><button type="button" role="menuitem" onclick={()=>moreAction(onOpenSettings)}><Settings size={17}/>Personal settings</button><button type="button" role="menuitem" onclick={()=>moreAction(onToggleTheme)}><MoonStar size={17}/>Change theme</button><button type="button" role="menuitem" onclick={()=>moreAction(onOpenAccount)}><UserRound size={17}/>My account</button><button type="button" role="menuitem" onclick={()=>moreAction(onSignOut)}><LogOut size={17}/>Sign out</button></div>{/if}
    </div>
  </div>
  </div>
</header>

<style>
  .topbar-inner { container: topbar / inline-size; }
  .workspace-search-command {
    display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: .58rem;
    width: clamp(11rem, 25vw, 23rem); justify-self: center; min-width: 0; min-height: 2.25rem;
    padding: .25rem .46rem .25rem .65rem; border: 1px solid var(--line);
    border-radius: var(--control-radius); background: var(--surface-2); color: var(--muted);
    font-size: .83rem; text-align: start; transition: border-color var(--motion-fast), background var(--motion-fast);
  }
  .workspace-search-command:hover { border-color: var(--line-strong); background: var(--surface); color: var(--text); }
  .workspace-search-command span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .workspace-search-command kbd { padding: .05rem .28rem; border: 1px solid var(--line); border-radius: .24rem; background: var(--surface); font: inherit; font-size: .69rem; white-space: nowrap; }
  .topbar-more { position: relative; }
  .topbar-more-menu { position: absolute; right: 0; top: calc(100% + .5rem); z-index: 100; width: min(16rem, calc(100vw - 1rem)); padding: .35rem; border: 1px solid var(--line); border-radius: var(--card-radius); background: var(--surface-raised); box-shadow: var(--shadow-popover); }
  .topbar-more-menu button { display: flex; align-items: center; gap: .65rem; width: 100%; padding: .55rem .65rem; min-height: 2.3rem; font: inherit; font-size: .86rem; text-align: left; color: var(--text); border: 0; border-radius: var(--control-radius); background: transparent; cursor: pointer; }
  .topbar-more-menu button:hover, .topbar-more-menu button:focus-visible { background: var(--surface-2); }
  .topbar-more-menu button :global(svg) { flex: none; }
  @container topbar (max-width: 33rem) {
    .secondary-tool, .topbar-live, .workspace-identity > span, .workspace-identity :global(.breadcrumb-separator),
    .workspace-search-command > span, .workspace-search-command kbd { display: none; }
    .workspace-search-command { grid-template-columns: 1fr; place-items: center; width: clamp(36px, 8vw, 2.25rem); min-height: 36px; padding: 0; }
    .desktop-actions { flex: none; }
  }
</style>
