<script lang="ts">
  import { onMount } from 'svelte';
  import { fileBrowserSettings, saveFileBrowserSettings, saveFileBrowserGrant, type BrowserSettings, type BrowserGrant } from '../../api/fileBrowser';
  import { loadUsers } from '../../api/workspace';
  let { onChanged }: { onChanged: () => void } = $props();
  let settings = $state<BrowserSettings | null>(null), error = $state(''), busy = $state(false), loading = $state(true);
  let savedPolicy=$state(''),notice=$state('');
  const policyDirty=$derived(settings!==null && JSON.stringify(settings.policy)!==savedPolicy);
  let people = $state<{uid:string;name:string;email:string}[]>([]), person = $state(''), search = $state('');
  let grant = $state<BrowserGrant>({can_browse: true, can_export: false, scope: 'own'});
  const matches = $derived(people.filter(p => `${p.name} ${p.email}`.toLowerCase().includes(search.toLowerCase())).slice(0, 30));
  onMount(() => { void refresh(); });
  async function refresh() {
    loading = true; error = '';
    try { const [s, users] = await Promise.all([fileBrowserSettings(), loadUsers()]); settings = s;savedPolicy=JSON.stringify(s.policy);people = users.filter(u=>u.access_level!==0); }
    catch(e) { error = e instanceof Error ? e.message : 'Could not load file access settings.'; }
    finally { loading = false; }
  }
  async function save() {
    if (!settings || busy) return; busy = true; error = '';notice='';
    try { settings = await saveFileBrowserSettings(settings.policy);savedPolicy=JSON.stringify(settings.policy);notice='Workspace policy saved.';onChanged(); }
    catch(e) { error = e instanceof Error ? e.message : 'Access settings were not saved.'; }
    finally { busy = false; }
  }
  async function setGrant(uid: string, value: BrowserGrant | null) {
    if (!settings || busy || policyDirty) return; busy = true; error = '';notice='';
    try { await saveFileBrowserGrant(uid, settings.policy.revision, value); settings = await fileBrowserSettings();savedPolicy=JSON.stringify(settings.policy);notice=value?'Account override saved.':'Account now uses role defaults.';onChanged(); }
    catch(e) { error = e instanceof Error ? e.message : 'Account access was not saved.'; }
    finally { busy = false; }
  }
  function role(level: number, exportRole: boolean, checked: boolean) {
    if (!settings) return;
    const key = exportRole ? 'export_levels' : 'browse_levels';
    settings.policy[key] = checked ? [...new Set([...settings.policy[key], level])] : settings.policy[key].filter(v => v !== level);
    if (checked && exportRole) settings.policy.browse_levels = [...new Set([...settings.policy.browse_levels, level])];
    if (!checked && !exportRole) settings.policy.export_levels = settings.policy.export_levels.filter(v => v !== level);
  }
</script>
<section class="panel files-access-admin" aria-labelledby="files-access-title">
  <header>
    <h2 id="files-access-title">Files access</h2>
    <p>Set who can browse the Files workspace, download files, and export ZIP archives. Each file still uses its source permissions.</p>
  </header>
  {#if error}<p class="notice error" role="alert">{error} <button class="button" onclick={() => void refresh()} disabled={busy}>Reload settings</button></p>{/if}
  {#if notice}<p class="notice success" role="status">{notice}</p>{/if}
  {#if loading}<p role="status">Loading access settings…</p>{:else if settings}
    <form onsubmit={e => { e.preventDefault(); void save(); }}>
      <fieldset disabled={busy}><legend>Workspace policy</legend>
        <label class="check"><input type="checkbox" bind:checked={settings.policy.enabled}/>Enable the Files workspace</label>
        <label>Default visibility for permitted users<select bind:value={settings.policy.scope}><option value="own">Own files only</option><option value="accessible">Own and authorized shared files</option></select></label>
        <p class="muted">“Own” means record creator, Drive owner, message sender or personal asset owner. Administrators see files allowed by their source permissions, including conversations they belong to.</p>
        <div class="table-wrap"><table><caption>Default access by account role</caption><thead><tr><th>Role</th><th>Browse / download</th><th>Export ZIP</th></tr></thead><tbody>
        {#each [[1,'Manager'],[2,'Editor'],[3,'Viewer']] as [level,label]}<tr><th scope="row">{label}</th><td><input type="checkbox" aria-label={`${label}: browse files`} checked={settings.policy.browse_levels.includes(Number(level))} onchange={e => role(Number(level),false,e.currentTarget.checked)}/></td><td><input type="checkbox" aria-label={`${label}: export files`} checked={settings.policy.export_levels.includes(Number(level))} onchange={e => role(Number(level),true,e.currentTarget.checked)}/></td></tr>{/each}
        </tbody></table></div>
        <button class="button primary" type="submit">{busy ? 'Saving…' : 'Save workspace policy'}</button>
      </fieldset>
    </form>
    {#if policyDirty}<p class="muted">Save the workspace policy before changing account overrides.</p>{/if}
    <fieldset disabled={busy||policyDirty}><legend>Individual account overrides</legend><p class="muted">An override replaces the role defaults. Disabling browse explicitly blocks this workspace for that account. Removing an override restores the defaults.</p>
      <label>Find an account<input type="search" bind:value={search} placeholder="Name or email"/></label>
      <label>Account<select bind:value={person}><option value="">Select an account</option>{#each matches as p (p.uid)}<option value={p.uid}>{p.name} · {p.email}</option>{/each}</select></label>
      <div class="grant-options"><label class="check"><input type="checkbox" bind:checked={grant.can_browse} onchange={() => { if(!grant.can_browse)grant.can_export=false; }}/>Browse / download</label><label class="check"><input type="checkbox" bind:checked={grant.can_export} disabled={!grant.can_browse}/>Export ZIP</label><label>Visibility<select bind:value={grant.scope}><option value="own">Own files</option><option value="accessible">Authorized shared files too</option></select></label><button class="button" disabled={!person} onclick={() => void setGrant(person,grant)}>Save account override</button></div>
      {#each settings.grants as g (g.user_uid)}<div class="override"><div><strong>{g.name}</strong><small>{g.email} · {g.can_browse ? g.scope === 'own' ? 'Own files' : 'Authorized shared files' : 'Blocked'}{g.can_export ? ' · ZIP export' : ''}</small></div><button class="button" onclick={() => void setGrant(g.user_uid,null)}>Use role defaults</button></div>{/each}
    </fieldset>
  {/if}
</section>

<style>
  .files-access-admin { max-width: 58rem; min-width: 0; }
  header { margin-bottom: 1.2rem; }
  h2 { font-size: var(--section-title, 1.16rem); margin: 0 0 .35rem; }
  header p, .muted, small { color: var(--muted); font-size: .88rem; line-height: 1.5; }
  header p { margin: 0; }
  .notice { margin: .7rem 0; }
  fieldset { border: 1px solid var(--line); border-radius: var(--card-radius); margin: 1rem 0 0; padding: .85rem; min-width: 0; }
  legend { font-weight: 650; padding: 0 .35rem; }
  label { display: grid; gap: .35rem; margin: .65rem 0; }
  label.check { display: flex; align-items: center; gap: .55rem; }
  input[type='checkbox'] { flex: none; }
  select, input[type='search'] { width: 100%; max-width: 30rem; min-width: 0; }
  .table-wrap { margin: .8rem 0; overflow-x: auto; }
  table { min-width: 20rem; }
  caption { text-align: start; padding: .55rem .65rem; font-weight: 600; }
  th, td { vertical-align: middle; }
  .override { display: flex; align-items: center; justify-content: space-between; gap: .65rem; padding: .65rem 0; border-bottom: 1px solid var(--line); }
  .override small { display: block; margin-top: .2rem; overflow-wrap: anywhere; }
  .grant-options { display: flex; align-items: end; gap: .75rem; flex-wrap: wrap; }
  @media (max-width: 550px) { .override { align-items: start; flex-direction: column; } }
</style>
