<script lang="ts">
  import { onMount, onDestroy, untrack } from 'svelte';
  import Folder from '@lucide/svelte/icons/folder';
  import File from '@lucide/svelte/icons/file';
  import Search from '@lucide/svelte/icons/search';
  import Download from '@lucide/svelte/icons/download';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Settings from '@lucide/svelte/icons/settings';
  import X from '@lucide/svelte/icons/x';
  import { browseFiles, fileBrowserAccess, browserFileTicket, fileSourceLink, type BrowserFile, type BrowserEntry, type BrowserAccess } from '../api/fileBrowser';
  import FilesAccessDialog from './FilesAccessDialog.svelte';
  let { isAdmin = false, revision = 0, onAccessChanged = () => {} }: {isAdmin?:boolean;revision?:number;onAccessChanged?:()=>void} = $props();
  let access = $state<BrowserAccess | null>(null), entries = $state<BrowserEntry[]>([]), prefix = $state(''), source = $state(''), search = $state(''), query = $state(''), history = $state(false);
  let cursor = $state(''), pages = $state<string[]>([]), next = $state<string | null>(null), selection = $state<string[]>([]);
  let busy = $state(false), transfer = $state(false), error = $state(''), notice = $state(''), settings = $state(false);
  let preview = $state<BrowserFile | null>(null), previewUrl = $state(''), previewError = $state('');
  let previewDialog = $state<HTMLDialogElement>(null!);
  let controller: AbortController | null = null, disposed = false, generation = 0, previewGeneration = 0;
  const crumbs = $derived(prefix.split('/').filter(Boolean));
  const files = $derived(entries.flatMap(e => e.kind === 'file' ? [e.file] : []));
  const allSelected = $derived(files.length>0 && files.every(f => selection.includes(f.id)));
  onMount(() => { void load(); });
  onDestroy(() => {disposed=true;generation++;previewGeneration++;controller?.abort();});
  let observedRevision = untrack(() => revision);
  $effect(() => {if(revision!==observedRevision){observedRevision=revision;void load();}});
  $effect(() => {if(preview && previewDialog && !previewDialog.open)previewDialog.showModal();});
  async function load() {
    controller?.abort();controller=new AbortController();const g=++generation;busy=true;error='';selection=[];entries=[];
    try {
      const a=await fileBrowserAccess(controller.signal);if(disposed||g!==generation)return;access=a;
      if(!a.can_browse){next=null;return;}
      const result=await browseFiles({prefix,q:query,source,history,cursor:cursor||undefined},controller.signal);
      if(disposed||g!==generation)return;access={...a,can_export:result.can_export,scope:result.scope};entries=result.entries;next=result.next_cursor;
    } catch(e) {if(!disposed&&g===generation&&!controller?.signal.aborted){error=e instanceof Error?e.message:'Files could not be loaded.';next=null;}}
    finally {if(!disposed&&g===generation)busy=false;}
  }
  function reset(path = prefix) {prefix=path;cursor='';pages=[];next=null;notice='';void load();}
  function toggle(id:string,checked:boolean){selection=checked?[...new Set([...selection,id])]:selection.filter(v=>v!==id);}
  function formatBytes(n:number){if(n<1024)return `${n} B`;const unit=Math.min(4,Math.floor(Math.log(n)/Math.log(1024)));return `${(n/1024**unit).toLocaleString(undefined,{maximumFractionDigits:1})} ${['B','KiB','MiB','GiB','TiB'][unit]}`;}
  async function download(ids:string[],archive=false){
    if(transfer)return;transfer=true;error='';notice='Requesting an authorized download…';
    try {
      const ticket=await browserFileTicket(ids,archive);if(disposed)return;
      const a=document.createElement('a');a.href=ticket.url;a.download=archive?'mx-origin-files.zip':'';a.referrerPolicy='no-referrer';a.click();
      notice=archive?'Archive preparation has started in the browser download manager. It completes only after every selected file is read. Check the browser for completion or errors.':'Download handed to the browser. Check its download manager for completion or errors.';
    }catch(e){notice='';error=e instanceof Error?e.message:'The download could not be started.';}
    finally{if(!disposed)transfer=false;}
  }
  async function openPreview(file:BrowserFile){
    const g=++previewGeneration;preview=file;previewUrl='';previewError='';
    try{const ticket=await browserFileTicket([file.id]);if(!disposed&&g===previewGeneration)previewUrl=ticket.url+'?preview=true';}
    catch(e){if(!disposed&&g===previewGeneration)previewError=e instanceof Error?e.message:'Preview unavailable.';}
  }
  function closePreview(){previewGeneration++;preview=null;previewUrl='';previewError='';}
  function previous(){cursor=pages.at(-1)||'';pages=pages.slice(0,-1);void load();}
  function forward(){if(!next)return;pages=[...pages,cursor];cursor=next;void load();}
</script>
<section class="files-workspace" aria-labelledby="workspace-files-title">
  <header class="files-heading"><div><h1 id="workspace-files-title">Files</h1><p>Find files across records, Drive, conversations and workspace assets.</p></div><div class="toolbar">
    {#if isAdmin}<button class="button" onclick={() => settings=true}><Settings size={16}/>Access settings</button>{/if}
    <button class="button" onclick={() => void load()} disabled={busy}><RefreshCw size={16}/>Refresh</button>
  </div></header>
  {#if error}<div class="error-banner" role="alert">{error}<button class="button" onclick={() => {cursor='';pages=[];void load();}}>Retry from first page</button></div>{/if}
  {#if notice}<p class="notice" role="status">{notice}</p>{/if}
  {#if access && !access.can_browse}
    <div class="empty"><Folder size={32}/><h2>Files access is not enabled for this account</h2><p>{isAdmin?'Enable this workspace in Access settings, then choose the roles and accounts that may use it.':'Ask an administrator to enable the Files workspace for your account.'}</p></div>
  {:else if access?.can_browse}
    <div class="files-layout"><aside aria-label="File sources"><span class="aside-label">Sources</span>{#each [['','All sources'],['records','Records'],['drive','Drive'],['collaboration','Collaboration'],['assets','Workspace assets']] as [value,label]}<button class:active={source===value} onclick={() => {source=value;reset('');}}>{label}</button>{/each}<div class="scope"><strong>{access.scope==='own'?'Own files only':'Authorized shared files'}</strong><p>Source permissions still apply. Edit, move or delete files in their original workspace.</p></div></aside>
      <div class="files-content">
        <form class="search-bar" onsubmit={e=>{e.preventDefault();query=search.trim();reset();}}><label><Search size={17}/><input type="search" aria-label="Search files and folders" placeholder="Search file names and locations…" bind:value={search}/></label><button class="button" type="submit" disabled={busy}>Search</button><label class="history"><input type="checkbox" bind:checked={history} onchange={() => reset()}/>Include Drive history</label></form>
        <div class="navigation-row"><nav class="breadcrumbs" aria-label="File folders"><button onclick={() => reset('')}>All files</button>{#each crumbs as crumb,i}<span aria-hidden="true">/</span><button title={crumb} onclick={() => reset(crumbs.slice(0,i+1).join('/')+'/')}>{crumb}</button>{/each}</nav><span class="muted">{selection.length?`${selection.length} selected`:`${entries.length} entries on this page`}</span></div>
        {#if access.can_export}<div class="selection-bar"><button class="button" disabled={!selection.length||transfer||busy} onclick={() => void download(selection,true)}><Download size={16}/>Export selected as ZIP</button><span class="muted">Up to 100 files / 8 GiB per archive. Individual downloads have no archive-size cap.</span></div>{/if}
        <div class="files-table" aria-busy={busy}><table><caption class="sr-only">Files and folders you are authorized to access</caption><thead><tr><th class="select-column"><input type="checkbox" aria-label="Select all files on this page" checked={allSelected} disabled={!files.length||busy} onchange={e=>selection=e.currentTarget.checked?files.map(f=>f.id):[]}/></th><th>Name / location</th><th>Source</th><th>Size</th><th>Added</th><th>Actions</th></tr></thead><tbody>
        {#each entries as entry (entry.kind==='folder'?entry.prefix:entry.file.id)}
          {#if entry.kind==='folder'}<tr><td></td><td><button class="file-name" onclick={() => reset(entry.prefix)}><Folder size={20}/><strong>{entry.name}</strong></button></td><td class="muted">Folder</td><td>—</td><td>—</td><td><button class="button" onclick={() => reset(entry.prefix)}>Open</button></td></tr>
          {:else}{@const f=entry.file}<tr><td><input type="checkbox" aria-label={`Select ${f.file_name}`} checked={selection.includes(f.id)} onchange={e=>toggle(f.id,e.currentTarget.checked)}/></td><td><button class="file-name" onclick={() => void openPreview(f)}><File size={20}/><strong>{f.file_name}</strong></button><small class="file-location">{f.folder}{!f.current_version?' · Historical version':''}</small></td><td><span class="source-badge">{f.source}</span></td><td class="nowrap">{formatBytes(f.size)}</td><td class="nowrap"><time datetime={new Date(f.created_at).toISOString()}>{new Date(f.created_at).toLocaleDateString()}</time></td><td><div class="row-actions"><button class="button" disabled={transfer} aria-label={`Download ${f.file_name}`} onclick={()=>void download([f.id])}><Download size={15}/></button>{#if fileSourceLink(f)}<a class="button" href={fileSourceLink(f)}>Open source</a>{/if}</div></td></tr>{/if}
        {:else}<tr><td colspan="6" class="table-empty">{busy?'Loading authorized files…':query?'No matching files in this location.':'No visible files in this location.'}</td></tr>{/each}
        </tbody></table></div>
        <footer class="files-footer"><span class="muted">Page {pages.length+1} · Current published files{history?' and retained Drive versions':''}. Unfinished uploads and deleted source records are not shown.</span><div class="toolbar"><button class="button" disabled={!pages.length||busy} onclick={previous}>Previous</button><button class="button" disabled={!next||busy} onclick={forward}>Next</button></div></footer>
      </div></div>
  {:else if busy}<p role="status">Checking file access…</p>{/if}
</section>
{#if settings}<FilesAccessDialog onClose={()=>settings=false} onChanged={()=>{onAccessChanged();reset('');}}/>{/if}
{#if preview}<dialog class="file-preview" bind:this={previewDialog} onclose={closePreview} onclick={e=>{if(e.target===previewDialog){const r=previewDialog.getBoundingClientRect();if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)previewDialog.close();}}} aria-labelledby="browser-preview-title"><header><div><h2 id="browser-preview-title">{preview.file_name}</h2><small>{formatBytes(preview.size)} · {preview.mime_type}</small></div><div class="toolbar"><button class="button" onclick={()=>preview&&void download([preview.id])}><Download size={16}/>Download</button><button class="button" aria-label="Close file preview" onclick={()=>previewDialog.close()}><X size={18}/></button></div></header>
  {#if previewError}<p class="error-banner" role="alert">{previewError}</p>{:else if !previewUrl}<p role="status">Preparing authorized preview…</p>{:else if preview.mime_type.startsWith('image/')}<img class="image-preview" src={previewUrl} alt={preview.file_name} onerror={()=>previewError='The image could not be opened. Download the original or retry from Files.'}/>{:else if preview.mime_type.startsWith('video/')}<video controls src={previewUrl} onerror={()=>previewError='Video preview failed. Download the original or reopen to refresh access.'}><track kind="captions"/></video>{:else if preview.mime_type.startsWith('audio/')}<audio controls src={previewUrl} onerror={()=>previewError='Audio preview failed. Download the original or reopen to refresh access.'}></audio>{:else if /\.(pdf|docx?|odt|rtf|xlsx?|ods|pptx?|odp|txt|csv)$/i.test(preview.file_name)}<iframe title={`Preview: ${preview.file_name}`} sandbox="" src={previewUrl}></iframe>{:else}<p>This format has no embedded preview. Use Download to open it in its associated application.</p>{/if}
  <p class="muted">Read-only preview. Escape or click outside to close. Editing stays in the original workspace.</p></dialog>{/if}
<style>
 .files-workspace{padding:1rem;min-width:0;}.files-heading{display:flex;align-items:center;justify-content:space-between;gap:1rem;margin-bottom:1rem;}.files-heading h1{font-size:1.25rem;margin:0 0 .3rem;font-weight:650;}.files-heading p{margin:0;color:var(--muted);line-height:1.5;}.toolbar,.row-actions{display:flex;gap:.5rem;align-items:center;flex-wrap:wrap;}.files-layout{display:grid;grid-template-columns:12rem minmax(0,1fr);border:1px solid var(--line);border-radius:.5rem;overflow:hidden;background:var(--surface);}.files-layout>aside{border-right:1px solid var(--line);padding:.75rem;background:var(--surface-soft,var(--surface));}.aside-label{display:block;text-transform:uppercase;font-size:.75rem;font-weight:600;letter-spacing:.07em;color:var(--muted);padding:.5rem;}.files-layout>aside>button{display:block;text-align:left;width:100%;border:0;border-radius:.35rem;padding:.65rem .6rem;background:transparent;color:var(--text);font:inherit;cursor:pointer;}.files-layout>aside>button:hover,.files-layout>aside>button.active{background:color-mix(in srgb,var(--primary) 12%,transparent);color:var(--primary);}.scope{margin-top:1.5rem;padding:.5rem;font-size:.85rem;line-height:1.5;}.scope p{color:var(--muted);}.files-content{min-width:0;}.search-bar{display:flex;align-items:center;flex-wrap:wrap;gap:.6rem;padding:.75rem;border-bottom:1px solid var(--line);}.search-bar>label:first-child{display:flex;align-items:center;gap:.5rem;flex:1;min-width:12rem;}.search-bar input[type=search]{width:100%;min-width:0;}.history{display:flex;align-items:center;gap:.4rem;font-size:.85rem;}.navigation-row{display:flex;align-items:center;justify-content:space-between;gap:1rem;padding:.75rem;}.breadcrumbs{display:flex;gap:.5rem;align-items:center;flex-wrap:wrap;min-width:0;}.breadcrumbs button{color:var(--primary);border:0;background:transparent;font:inherit;text-align:left;overflow-wrap:anywhere;cursor:pointer;padding:.15rem;}.selection-bar{display:flex;align-items:center;gap:.75rem;flex-wrap:wrap;padding:0 .75rem .75rem;}.muted{color:var(--muted);font-size:.85rem;line-height:1.5;}.files-table{overflow:auto;border-block:1px solid var(--line);min-height:12rem;max-height:calc(100dvh - 22rem);}.files-table table{width:100%;border-collapse:collapse;font-size:.9rem;}.files-table th{position:sticky;top:0;text-align:left;background:var(--surface);z-index:1;color:var(--muted);font-weight:600;}.files-table th,.files-table td{padding:.7rem .65rem;border-bottom:1px solid var(--line);vertical-align:middle;}.files-table tbody tr:hover{background:color-mix(in srgb,var(--primary) 4%,transparent);}.select-column{width:2rem;}.file-name{display:flex;align-items:center;gap:.6rem;font:inherit;color:var(--text);background:transparent;border:0;padding:.15rem 0;text-align:left;cursor:pointer;}.file-name strong{overflow-wrap:anywhere;min-width:8rem;font-weight:550;}.file-name :global(svg){flex-shrink:0;color:var(--muted);}.file-location{display:block;color:var(--muted);margin-top:.25rem;max-width:38rem;overflow-wrap:anywhere;line-height:1.5;font-size:.8rem;}.source-badge{padding:.15rem .4rem;border:1px solid var(--line);border-radius:.3rem;font-size:.8rem;}.nowrap{white-space:nowrap;}.table-empty{text-align:center;padding:3rem!important;color:var(--muted);}.files-footer{display:flex;align-items:center;justify-content:space-between;gap:1rem;padding:.75rem;}.empty{padding:3rem 1rem;text-align:center;max-width:40rem;margin:auto;}.empty p{line-height:1.6;color:var(--muted);}.notice{padding:.75rem;border:1px solid var(--line);border-radius:.4rem;line-height:1.5;}.file-preview{width:min(78rem,calc(100vw - 2rem));max-height:90dvh;overflow:auto;box-sizing:border-box;background:var(--surface);color:var(--text);border:1px solid var(--line);border-radius:.6rem;padding:1rem;}.file-preview::backdrop{background:#0009;}.file-preview header{display:flex;align-items:start;justify-content:space-between;gap:1rem;}.file-preview h2{font-size:1.1rem;overflow-wrap:anywhere;margin:0 0 .3rem;}.file-preview iframe{width:100%;height:65dvh;border:1px solid var(--line);margin-top:1rem;background:white;}.file-preview video,.image-preview{display:block;max-width:100%;max-height:65dvh;margin:1rem auto;object-fit:contain;}.file-preview audio{width:100%;margin:2rem 0;}.sr-only{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0,0,0,0);}@media(max-width:800px){.files-layout{grid-template-columns:1fr;}.files-layout>aside{display:flex;flex-wrap:wrap;gap:.25rem;border-right:0;border-bottom:1px solid var(--line);}.files-layout>aside>button{width:auto;padding:.45rem;}.aside-label,.scope{display:none;}.files-heading,.files-footer{align-items:start;flex-direction:column;}.files-table{max-height:60dvh;}}
</style>
