<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import FileDown from '@lucide/svelte/icons/file-down';
  import Link2 from '@lucide/svelte/icons/link-2';
  import Send from '@lucide/svelte/icons/send';
  import Scan from '@lucide/svelte/icons/scan';
  import FileText from '@lucide/svelte/icons/file-text';
  import List from '@lucide/svelte/icons/list';
  import Maximize2 from '@lucide/svelte/icons/maximize-2';
  import MapPin from '@lucide/svelte/icons/map-pin';
  import Minus from '@lucide/svelte/icons/minus';
  import Plus from '@lucide/svelte/icons/plus';
  import X from '@lucide/svelte/icons/x';
  import { fileLinkHash, fileLinkHref } from '../api/fileLinks';
  import SendRecordDialog from './SendRecordDialog.svelte';
  import FileSearchField from './FileSearchField.svelte';
  import { attachmentSearchTerms, matchesAttachmentName } from '../util/recordAttachments';
  import {focusDialog} from '../util/focusDialog';
  import {MediaRecovery, type MediaRecoveryState} from '../util/mediaRecovery';

  let { fileName, fileKey, load, navigationItems = [], activeIndex = 0, onNavigate = (_index: number) => undefined, externalNavigation, navigationNoun = 'attachment', onStep = (_direction: -1|1) => undefined, onClose, officeActions, onDownloadOriginal, locationHref, fileReference }: {
    fileName: string;
    fileKey?: string;
    load: (signal?: AbortSignal) => Promise<{ blob?: Blob; url?: string; fileName: string; mimeType: string }>;
    navigationItems?: { key: string; name: string; detail?: string }[];
    activeIndex?: number;
    onNavigate?: (index: number) => void;
    externalNavigation?: {previous: {name:string}|null;next:{name:string}|null;position:number;total:number;busy:boolean;error?:string};
    navigationNoun?: string;
    onStep?: (direction:-1|1)=>void;
    onClose: () => void;
    officeActions?: {open?:()=>void;download:()=>void;description?:string};
    onDownloadOriginal?:()=>void|Promise<void>;
    locationHref?: string;
    fileReference?: string;
  } = $props();

  let sendOpen = $state(false);
  let copyStatus = $state('');
  let showCopyField = $state(false);
  const link = $derived(fileReference ? fileLinkHref(fileReference) : '');

  async function copyLink() {
    try {
      await navigator.clipboard.writeText(link);
      copyStatus = 'File link copied.';
      showCopyField = false;
    } catch {
      copyStatus = 'Select and copy the file link below.';
      showCopyField = true;
    }
  }

  let stage = $state<'loading' | 'ready' | 'error' | 'office'>('loading');
  let status = $state('Loading preview…');
  let error = $state('');
  let downloadingOriginal=$state(false);
  let previewUrl = $state('');
  let previewName = $state('');
  let previewMime = $state('');
  let previewText = $state('');
  let previewKind = $state<'image' | 'pdf' | 'video' | 'audio' | 'text' | 'unknown'>('unknown');
  let imageViewport = $state<HTMLDivElement>();
  let imageNaturalWidth = $state(0);
  let imageNaturalHeight = $state(0);
  let imageZoom = $state(1);
  let imageFitted = $state(true);
  let imagePanning = $state(false);
  let panPointerId = $state<number | null>(null);
  let panStartX = 0;
  let panStartY = 0;
  let panScrollLeft = 0;
  let panScrollTop = 0;
  let pdfZoom = $state<number | 'page-width'>('page-width');
  let textZoom = $state(1);
  const imageZoomLabel = $derived(`${Math.round(imageZoom * 100)}%`);
  const pdfZoomLabel = $derived(pdfZoom === 'page-width' ? 'Fit width' : `${pdfZoom}%`);
  const pdfSource = $derived(previewUrl ? `${previewUrl}#toolbar=1&navpanes=0&zoom=${pdfZoom}` : '');
  const hasNavigation = $derived(!!externalNavigation || navigationItems.length > 1);
  const showZoom = $derived(stage === 'ready' && ['image', 'pdf', 'text'].includes(previewKind));
  const downloadLabel = $derived(previewName !== fileName ? 'Download preview' : 'Download');
  const downloadOriginalLabel = $derived(downloadingOriginal ? 'Preparing download…' : 'Download original');
  const hasPicker = $derived(!externalNavigation && navigationItems.length > 1);
  let navigatorOpen = $state(false);
  let navigatorToggle = $state<HTMLButtonElement>();
  let picker = $state<HTMLElement>();
  let navigatorQuery = $state('');
  const showNavigator = $derived(hasPicker && navigatorOpen);
  const matchingAttachments = $derived.by(() => {
    const terms = attachmentSearchTerms(navigatorQuery);
    return navigationItems.map((item, index) => ({item, index})).filter(({item}) => matchesAttachmentName(item.name, terms));
  });
  let textTruncated=$state(false);
  let previewController: AbortController | undefined;
  let disposed=false;
  let mediaState=$state<MediaRecoveryState>({phase:'idle',message:'',retryable:false});
  let mediaRecovery:MediaRecovery|undefined;
  function recoverMedia(node:HTMLMediaElement){
    const recovery=new MediaRecovery(node,state=>{if(!disposed)mediaState=state;});
    mediaRecovery=recovery;
    return {destroy(){recovery.dispose();if(mediaRecovery===recovery)mediaRecovery=undefined;}};
  }

  $effect(() => {
    fileKey; fileName;
    untrack(() => {
      previewController?.abort();
      clearPreviewUrl();
      previewName = fileName;
      previewMime = ''; previewText = ''; previewKind = 'unknown';
      copyStatus = ''; showCopyField = false; error = ''; textTruncated = false;
      mediaState = {phase:'idle',message:'',retryable:false};
      imageZoom = 1; imageFitted = true; pdfZoom = 'page-width'; textZoom = 1;
      if (officeActions) stage = 'office';
      else void loadPreview();
    });
  });
  async function toggleNavigator(open: boolean) {
    navigatorOpen = open;
    await tick();
    if (open) picker?.querySelector('input')?.focus();
    else navigatorToggle?.focus();
  }

  onMount(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || sendOpen) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        if (showNavigator) void toggleNavigator(false);
        else onClose();
        return;
      }
      if (event.target instanceof Element && event.target.closest('input,textarea,select,[contenteditable="true"],video,audio')) return;
      if (hasNavigation && event.key === 'ArrowLeft' && !event.ctrlKey && !event.metaKey && !event.altKey) {
        event.preventDefault();
        step(-1);
        return;
      }
      if (hasNavigation && event.key === 'ArrowRight' && !event.ctrlKey && !event.metaKey && !event.altKey) {
        event.preventDefault();
        step(1);
        return;
      }
      if (stage !== 'ready' || event.ctrlKey || event.metaKey || event.altKey) return;
      if (event.key === '+' || event.key === '=') {
        event.preventDefault();
        if (previewKind === 'image') void setImageZoom(imageZoom + .25);
        else if (previewKind === 'pdf') changePdfZoom(25);
        else if (previewKind === 'text') changeTextZoom(.1);
      } else if (event.key === '-') {
        event.preventDefault();
        if (previewKind === 'image') void setImageZoom(imageZoom - .25);
        else if (previewKind === 'pdf') changePdfZoom(-25);
        else if (previewKind === 'text') changeTextZoom(-.1);
      } else if (event.key === '0') {
        event.preventDefault();
        if (previewKind === 'image') void fitImage();
        else if (previewKind === 'pdf') pdfZoom = 'page-width';
        else if (previewKind === 'text') textZoom = 1;
      } else if (event.key === '1' && previewKind === 'image') {
        event.preventDefault();
        void setImageZoom(1);
      }
    };
    const resized = () => { if (previewKind === 'image' && imageFitted) void fitImage(); };
    window.addEventListener('keydown', keydown);
    window.addEventListener('resize', resized);
    return () => {
      window.removeEventListener('keydown', keydown);
      window.removeEventListener('resize', resized);
    };
  });
  let ownsPreviewUrl = false;
  function clearPreviewUrl() {
    if (previewUrl && ownsPreviewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = '';
    ownsPreviewUrl = false;
  }
  onDestroy(() => {
    disposed = true;
    previewController?.abort();
    clearPreviewUrl();
  });

  function previewType(mimeType: string, name: string): typeof previewKind {
    const type = mimeType.toLowerCase(); const lowerName = name.toLowerCase();
    if (type.startsWith('image/')) return 'image';
    if (type === 'application/pdf' || lowerName.endsWith('.pdf')) return 'pdf';
    if (type.startsWith('video/')) return 'video';
    if (type.startsWith('audio/')) return 'audio';
    if (type.startsWith('text/') || /(json|xml|javascript)/.test(type) || /\.(txt|csv|json|xml|md|log|ini|conf|yaml|yml|toml|rs|js|ts|css|html)$/i.test(lowerName)) return 'text';
    return 'unknown';
  }
  async function loadPreview() {
    previewController?.abort();
    const request = previewController = new AbortController();
    stage = 'loading';
    status = /\.(docx?|xlsx?|pptx?|odt|ods|odp)$/i.test(fileName) ? 'Converting document to a browser preview…' : 'Loading preview…';
    error = '';
    textTruncated = false;
    clearPreviewUrl();
    try {
      const result = await load(request.signal);
      if(disposed || request.signal.aborted)return;
      previewName = result.fileName || fileName;
      previewMime = result.mimeType || result.blob?.type || 'application/octet-stream';
      previewKind = previewType(previewMime, previewName);
      if (result.url) {
        previewUrl = result.url;
        ownsPreviewUrl = false;
      } else if (result.blob) {
        previewUrl = URL.createObjectURL(result.blob);
        ownsPreviewUrl = true;
      } else {
        throw new Error('EMX did not return a preview resource.');
      }
      if (previewKind === 'text') {
        const maximum=256*1024;
        if(result.blob){
          const content = await result.blob.slice(0,maximum).text();
          if (request.signal.aborted) return;
          textTruncated=result.blob.size>maximum;previewText=content;
        }
        else {
          const response=await fetch(previewUrl,{headers:{Range:`bytes=0-${maximum-1}`},signal:request.signal});
          if(!response.ok)throw new Error('The text preview could not be loaded.');
          const range=response.headers.get('content-range');const total=Number(range?.split('/')[1]||response.headers.get('content-length'));
          textTruncated=total>maximum;
          const reader=response.body?.getReader();const chunks:Uint8Array[]=[];let size=0;
          if(reader)try{while(size<maximum){const next=await reader.read();if(next.done)break;const chunk=next.value.slice(0,maximum-size);chunks.push(chunk);size+=chunk.length;if(next.value.length>chunk.length)textTruncated=true;}if(size===maximum&&!total)textTruncated=true;}finally{await reader.cancel().catch(()=>undefined);}
          if (request.signal.aborted) return;
          const bytes=new Uint8Array(size);let cursor=0;for(const chunk of chunks){bytes.set(chunk,cursor);cursor+=chunk.length;}previewText=new TextDecoder().decode(bytes);
        }
      }
      if(disposed || request.signal.aborted)return;
      stage = 'ready';
    } catch (reason) {
      if (disposed || request.signal.aborted) return;
      clearPreviewUrl();
      error = reason instanceof Error ? reason.message : 'Preview failed.';
      stage = 'error';
    }
  }
  function openPreview() { if (previewUrl) window.open(previewUrl, '_blank', 'noopener,noreferrer'); }
  async function downloadOriginal(){if(!onDownloadOriginal || downloadingOriginal)return;downloadingOriginal=true;try{await onDownloadOriginal();}catch(reason){error=reason instanceof Error?reason.message:'Could not download the original.';}finally{downloadingOriginal=false;}}
  function downloadPreview() {
    if (!previewUrl) return;
    const link = document.createElement('a'); link.href = previewUrl; link.download = previewName || fileName; link.click();
  }
  function clamp(value: number, minimum: number, maximum: number) { return Math.min(maximum, Math.max(minimum, value)); }
  async function imageLoaded(event: Event) {
    const image = event.currentTarget as HTMLImageElement;
    imageNaturalWidth = image.naturalWidth;
    imageNaturalHeight = image.naturalHeight;
    await fitImage();
  }
  async function setImageZoom(next: number, fitted = false) {
    const viewport = imageViewport;
    const oldWidth = viewport?.scrollWidth || 1;
    const oldHeight = viewport?.scrollHeight || 1;
    const centerX = viewport ? (viewport.scrollLeft + viewport.clientWidth / 2) / oldWidth : .5;
    const centerY = viewport ? (viewport.scrollTop + viewport.clientHeight / 2) / oldHeight : .5;
    imageZoom = clamp(next, .1, 4);
    imageFitted = fitted;
    await tick();
    if (viewport) {
      viewport.scrollLeft = Math.max(0, centerX * viewport.scrollWidth - viewport.clientWidth / 2);
      viewport.scrollTop = Math.max(0, centerY * viewport.scrollHeight - viewport.clientHeight / 2);
    }
  }
  async function fitImage() {
    if (!imageViewport || !imageNaturalWidth || !imageNaturalHeight) return;
    const widthScale = Math.max(1, imageViewport.clientWidth - 48) / imageNaturalWidth;
    const heightScale = Math.max(1, imageViewport.clientHeight - 48) / imageNaturalHeight;
    await setImageZoom(Math.min(widthScale, heightScale, 1), true);
    imageViewport.scrollLeft = 0;
    imageViewport.scrollTop = 0;
  }
  function imageWheel(event: WheelEvent) {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    void setImageZoom(imageZoom + (event.deltaY < 0 ? .1 : -.1));
  }
  function startImagePan(event: PointerEvent) {
    if (!imageViewport || event.button !== 0) return;
    imagePanning = true;
    panPointerId = event.pointerId;
    panStartX = event.clientX;
    panStartY = event.clientY;
    panScrollLeft = imageViewport.scrollLeft;
    panScrollTop = imageViewport.scrollTop;
    imageViewport.setPointerCapture(event.pointerId);
  }
  function moveImagePan(event: PointerEvent) {
    if (!imageViewport || !imagePanning || panPointerId !== event.pointerId) return;
    imageViewport.scrollLeft = panScrollLeft - (event.clientX - panStartX);
    imageViewport.scrollTop = panScrollTop - (event.clientY - panStartY);
  }
  function stopImagePan(event: PointerEvent) {
    if (!imagePanning || panPointerId !== event.pointerId) return;
    imagePanning = false;
    panPointerId = null;
    imageViewport?.releasePointerCapture(event.pointerId);
  }
  function changePdfZoom(change: number) { pdfZoom = clamp(typeof pdfZoom === 'number' ? pdfZoom + change : 100 + change, 50, 300); }
  function changeTextZoom(change: number) { textZoom = clamp(Number((textZoom + change).toFixed(1)), .7, 2); }
  function navigate(index: number) {
    if (index < 0 || index >= navigationItems.length || index === activeIndex) return;
    onNavigate(index);
  }
  function step(direction:-1|1){if(externalNavigation){if(!externalNavigation.busy)onStep(direction);}else navigate(activeIndex+direction);}
</script>

<div class="overlay preview-overlay" role="presentation" onclick={(event) => event.target === event.currentTarget && onClose()}>
  <div class="dialog preview-dialog" use:focusDialog role="dialog" aria-modal="true" aria-labelledby="collaboration-preview-title" tabindex="-1">
    <header class="preview-head">
      <div class="preview-heading">
        <h2 id="collaboration-preview-title" title={fileName}>{fileName}</h2>
        <p class="muted preview-meta">{stage === 'office'?'Office document':stage === 'loading' ? status : previewMime}{stage === 'ready' && previewName !== fileName ? ` · generated preview: ${previewName}` : ''}</p>
      </div>
      {#if hasNavigation || showZoom || stage === 'ready' || link || locationHref}
        <div class="preview-tools">
          {#if hasNavigation}
            <div class="preview-navigation" role="toolbar" aria-label="Attachment navigation">
              <button type="button" onclick={() => step(-1)} disabled={externalNavigation ? externalNavigation.busy||!externalNavigation.previous : activeIndex<=0} aria-label={`Previous ${navigationNoun}`} title={`Previous ${navigationNoun} (Left arrow)`}><ChevronLeft size={16} /></button>
              <output aria-live="polite">{externalNavigation?.busy ? 'Loading…' : externalNavigation ? `${externalNavigation.position} of ${externalNavigation.total}` : `${activeIndex+1} of ${navigationItems.length}`}</output>
              <button type="button" onclick={() => step(1)} disabled={externalNavigation ? externalNavigation.busy||!externalNavigation.next : activeIndex>=navigationItems.length-1} aria-label={`Next ${navigationNoun}`} title={`Next ${navigationNoun} (Right arrow)`}><ChevronRight size={16} /></button>
              {#if hasPicker}<button bind:this={navigatorToggle} type="button" aria-label="Browse attachments" title="Browse attachments" aria-expanded={showNavigator} aria-controls={showNavigator ? 'preview-attachments' : undefined} onclick={() => void toggleNavigator(!showNavigator)}><List size={17}/></button>{/if}
            </div>
          {/if}
          {#if showZoom}
            <div class="preview-view-controls" role="toolbar" aria-label={`${previewKind} preview controls`}>
              {#if previewKind === 'image'}
                <button type="button" onclick={() => void setImageZoom(imageZoom - .25)} disabled={imageZoom <= .1} aria-label="Zoom out" title="Zoom out (-)"><Minus size={15} /></button>
                <output aria-label="Current zoom">{imageZoomLabel}</output>
                <button type="button" onclick={() => void setImageZoom(imageZoom + .25)} disabled={imageZoom >= 4} aria-label="Zoom in" title="Zoom in (+)"><Plus size={15} /></button>
                <i></i>
                <button class:active={imageFitted} type="button" onclick={() => void fitImage()} aria-label="Fit image to window" title="Fit to window (0)"><Maximize2 size={15} aria-hidden="true"/></button>
                <button class:active={!imageFitted && imageZoom === 1} type="button" onclick={() => void setImageZoom(1)} aria-label="View image at actual size" title="Actual size (1)"><Scan size={15} aria-hidden="true"/></button>
              {:else if previewKind === 'pdf'}
                <button type="button" onclick={() => changePdfZoom(-25)} disabled={pdfZoom === 50} aria-label="Zoom PDF out" title="Zoom out (-)"><Minus size={15} /></button>
                <button class="preview-zoom-label" type="button" onclick={() => pdfZoom = 'page-width'}
                  aria-label="Fit PDF to width" title="Fit PDF to width (0)">
                  {#if pdfZoom === 'page-width'}<Scan size={15} aria-hidden="true"/>{:else}{pdfZoomLabel}{/if}
                </button>
                <button type="button" onclick={() => changePdfZoom(25)} disabled={pdfZoom === 300} aria-label="Zoom PDF in" title="Zoom in (+)"><Plus size={15} /></button>
              {:else}
                <button type="button" onclick={() => changeTextZoom(-.1)} disabled={textZoom <= .7} aria-label="Decrease text size" title="Decrease text size (-)"><Minus size={15} /></button>
                <button class="preview-zoom-label" type="button" onclick={() => textZoom = 1} title="Reset text size (0)">{Math.round(textZoom * 100)}%</button>
                <button type="button" onclick={() => changeTextZoom(.1)} disabled={textZoom >= 2} aria-label="Increase text size" title="Increase text size (+)"><Plus size={15} /></button>
              {/if}
            </div>
          {/if}
          {#if stage === 'ready' || link || locationHref}
            <div class="preview-file-actions" role="group" aria-label="File actions">
              {#if stage === 'ready'}
                <button class="preview-tool" type="button" aria-label="Open in new tab" title="Open in new tab" onclick={openPreview}><ExternalLink size={18} aria-hidden="true"/></button>
                <button class="preview-tool" type="button" aria-label={downloadLabel} title={downloadLabel} onclick={downloadPreview}><Download size={18} aria-hidden="true"/></button>
                {#if onDownloadOriginal && previewName !== fileName}
                  <button class="preview-tool" type="button" aria-label={downloadOriginalLabel} title={downloadOriginalLabel} disabled={downloadingOriginal} onclick={() => void downloadOriginal()}><FileDown size={18} aria-hidden="true"/></button>
                {/if}
              {/if}
              {#if locationHref}<a class="preview-tool" aria-label="Go to location" title="Go to location" href={locationHref}><MapPin size={18} aria-hidden="true"/></a>{/if}
              {#if link}
                <button class="preview-tool" type="button" aria-label="Copy link" title="Copy link" onclick={() => void copyLink()}><Link2 size={18} aria-hidden="true"/></button>
                <button class="preview-tool" type="button" aria-label="Send file" title="Send file" onclick={() => sendOpen = true}><Send size={18} aria-hidden="true"/></button>
              {/if}
            </div>
          {/if}
        </div>
      {/if}
      <button class="preview-tool preview-close" type="button" aria-label="Close preview" title="Close preview" onclick={onClose}><X size={18} aria-hidden="true"/></button>
      {#if link && copyStatus}
        <div class="preview-feedback">
          <small role="status">{copyStatus}</small>
          {#if showCopyField}<input aria-label="File link" readonly value={link} onclick={event => event.currentTarget.select()} />{/if}
        </div>
      {/if}
      {#if externalNavigation?.error}<p role="alert" class="preview-navigation-error">{externalNavigation.error}</p>{/if}
      {#if stage === 'ready' && error}<p class="preview-navigation-error" role="alert">{error}</p>{/if}
      {#if textTruncated}<p role="status" class="preview-navigation-error">Showing the first 256 KiB. Download or open the file separately to read the rest.</p>{/if}
      {#if mediaState.message}<div class="preview-media-notice" role={mediaState.phase==='failed'?'alert':'status'}><span>{mediaState.message}</span>{#if mediaState.retryable}<button class="button small" type="button" disabled={mediaState.phase==='loading'} onclick={()=>mediaRecovery?.retry()}>Retry playback</button>{/if}</div>{/if}
    </header>
    <div class:with-navigator={showNavigator} class="preview-workspace">
      {#if showNavigator}
        <aside id="preview-attachments" bind:this={picker} class="preview-navigator workspace-enter" aria-label="Record attachments">
          <header>
            <div class="navigator-heading"><strong>Attachments</strong><span role="status">{matchingAttachments.length} of {navigationItems.length}</span></div>
            <FileSearchField label="Search attachments in preview" placeholder="Find an attachment" bind:value={navigatorQuery}/>
          </header>
          <div>{#each matchingAttachments as {item, index} (item.key)}
            <button class:active={index === activeIndex} type="button" aria-current={index === activeIndex ? 'true' : undefined} title={item.name} onclick={() => {
              navigate(index);
              if (matchMedia('(max-width: 680px)').matches) void toggleNavigator(false);
            }}><span><FileText size={15} /></span><span><strong>{item.name}</strong>{#if item.detail}<small>{item.detail}</small>{/if}</span><i>{index + 1}</i></button>
          {:else}<p class="navigator-empty">No attachments match.</p>{/each}</div>
        </aside>
      {/if}
      {#key `${fileKey ?? fileName}:${stage}`}
      <div class:media-preview={stage === 'ready' && ['image', 'pdf', 'video'].includes(previewKind)} class:image-preview={previewKind === 'image'} class="preview-content workspace-enter">
      {#if stage === 'loading'}<div class="ghost-document" aria-live="polite"><aside><i></i><i></i><i></i><i></i></aside><main><div class="ghost-page"><b></b><span></span><span></span><span></span><em></em><span></span><span></span></div><p><strong>{status}</strong><small>You can close this preview while the file is opening.</small></p></main></div>
      {:else if stage === 'office' && officeActions}
        <div class="preview-fallback">
          <FileText size={38}/>
          <h3>{officeActions.open?'Open in EMX Office':'Download this Office document'}</h3>
          <p class="muted">{officeActions.description || (officeActions.open?'View or edit this document in a new tab.':'Download this document to open it in your Office application.')}</p>
          <div class="preview-fallback-actions">
            {#if officeActions.open}<button class="button primary" onclick={officeActions.open}>Open in EMX Office</button>{/if}
            <button class="button" onclick={officeActions.download}>Download original</button>
          </div>
        </div>
      {:else if stage === 'error'}
        <div class="preview-fallback">
          <h3>Preview unavailable</h3>
          <p class="muted" role="alert">{error}</p>
          <div class="preview-fallback-actions">
            <button class="button primary" type="button" onclick={() => void loadPreview()}>Retry preview</button>
            {#if onDownloadOriginal}
              <button class="button" type="button" disabled={downloadingOriginal} onclick={() => void downloadOriginal()}>{downloadingOriginal ? 'Preparing download…' : 'Download original'}</button>
            {/if}
            <button class="button" type="button" onclick={onClose}>Close</button>
          </div>
        </div>
      {:else if previewKind === 'image'}
        <div class="preview-image-viewer">
          <div class:panning={imagePanning} class="preview-image-viewport" bind:this={imageViewport} role="region" aria-label="Zoomable image preview" onwheel={imageWheel} onpointerdown={startImagePan} onpointermove={moveImagePan} onpointerup={stopImagePan} onpointercancel={stopImagePan}>
            <div class="preview-image-canvas">
              <img src={previewUrl} alt={fileName} draggable={false} onload={imageLoaded} style={imageNaturalWidth ? `width:${imageNaturalWidth * imageZoom}px;height:${imageNaturalHeight * imageZoom}px` : ''} />
            </div>
          </div>
          <p class="preview-image-hint">Ctrl/⌘ + wheel to zoom · Drag to pan</p>
        </div>
      {:else if previewKind === 'pdf'}<iframe title={`Preview of ${fileName}`} src={pdfSource} referrerpolicy="no-referrer"></iframe>
      {:else if previewKind === 'video'}<video src={previewUrl} controls use:recoverMedia><track kind="captions" /></video>
      {:else if previewKind === 'audio'}<audio src={previewUrl} controls use:recoverMedia><track kind="captions" /></audio>
      {:else if previewKind === 'text'}<pre style={`font-size:${.76 * textZoom}rem`}>{previewText}</pre>
      {:else}<div class="preview-fallback"><h3>Browser preview unavailable</h3><p class="muted">This file type cannot be rendered safely in the browser. Use Download to open the original file with the appropriate application.</p></div>{/if}
      </div>
      {/key}
    </div>
  </div>
</div>
{#if sendOpen && fileReference}
  <SendRecordDialog file={{name: fileName, href: fileLinkHash(fileReference)}} onClose={() => sendOpen = false} />
{/if}

<style>
  .preview-dialog { container: preview-dialog / inline-size; }
  .preview-head {
    --preview-action-size: max(2rem, 32px);
    display: grid; grid-template-columns: minmax(0, 1fr) auto auto; align-items: center;
    gap: .45rem; min-width: 0; max-height: 55dvh; overflow: auto;
    padding: .32rem .65rem; border-bottom: 1px solid var(--line); background: var(--surface-raised);
  }
  .preview-heading { grid-column: 1; min-width: 0; }
  .preview-heading h2 { margin: 0; line-height: 1.3; }
  .preview-tools, .preview-file-actions {
    display: flex; align-items: center; justify-content: flex-end; flex-wrap: wrap; gap: .35rem; min-width: 0;
  }
  .preview-tools { grid-column: 2; gap: .4rem; }
  .preview-view-controls, .preview-navigation {
    min-height: 0; height: auto; max-width: 100%; overflow-x: auto; overflow-y: hidden;
    padding: .06rem;
  }
  .preview-view-controls button, .preview-navigation button {
    flex: none; min-inline-size: var(--preview-action-size); height: var(--preview-action-size);
  }
  .preview-navigation button[aria-expanded='true'] { color:var(--primary-text);background:var(--surface-3); }
  .preview-navigator > header { display:grid;gap:.55rem;padding:.7rem; }
  .navigator-heading { display:flex;align-items:center;justify-content:space-between;gap:.4rem; }
  .navigator-empty { margin:.5rem;color:var(--muted);font-size:.85rem; }
  @media(max-width:680px) {
    .preview-navigator { max-block-size:min(38dvh,19rem);grid-template-rows:auto minmax(0,1fr); }
    .preview-navigator > div { display:grid;overflow:auto; }
    .preview-navigator > div button { width:100%; }
  }
  .preview-tool {
    display: grid; place-items: center; flex: none;
    width: var(--preview-action-size); height: var(--preview-action-size);
    padding: 0; border: 1px solid transparent; border-radius: var(--control-radius);
    color: var(--text-2); background: transparent; cursor: pointer; text-decoration: none;
  }
  .preview-file-actions { gap: .08rem; padding: .06rem; border: 1px solid var(--line); border-radius: var(--control-radius); background: var(--surface-2); }
  .preview-tool:hover:not(:disabled), .preview-tool:focus-visible { color: var(--text); background: var(--surface-3); border-color: var(--line); }
  .preview-tool:focus-visible { outline-offset: -2px; }
  .preview-tool:disabled { opacity: .55; cursor: default; }
  .preview-close { grid-column: 3; }
  .preview-feedback, .preview-navigation-error { grid-column: 1 / -1; margin: 0; min-width: 0; overflow-wrap: anywhere; }
  .preview-feedback { display: grid; justify-items: end; gap: .35rem; color: var(--muted); }
  .preview-feedback input { width: 100%; min-width: 0; }
  @container preview-dialog (max-width: 42rem) {
    .preview-head { --preview-action-size: clamp(36px, 10vw, 40px); grid-template-columns: minmax(0, 1fr) auto; gap: .3rem; padding: .32rem .62rem; }
    .preview-close { grid-column: 2; grid-row: 1; }
    .preview-tools { grid-column: 1 / -1; }
  }
  .preview-fallback {
    display: grid;
    justify-items: center;
    gap: .75rem;
    box-sizing: border-box;
    width: min(100%, 34rem);
    padding: clamp(1rem, 4vw, 2rem);
    text-align: center;
  }
  .preview-fallback h3, .preview-fallback p { margin: 0; }
  .preview-fallback p { max-width: 42ch; line-height: 1.55; overflow-wrap: anywhere; }
  .preview-fallback-actions {
    display: flex;
    justify-content: center;
    align-items: center;
    flex-wrap: wrap;
    gap: .5rem;
    width: 100%;
    margin-top: .25rem;
  }
  .preview-fallback-actions .button { max-width: 100%; white-space: normal; text-align: center; }
  .preview-media-notice{grid-column:1/-1;display:flex;align-items:center;justify-content:space-between;gap:.75rem;flex-wrap:wrap;padding:.6rem .75rem;border:1px solid var(--line);border-radius:.5rem;font-size:.85rem;}
  .preview-media-notice span{flex:1 1 12rem;min-width:0;overflow-wrap:anywhere;}
  .preview-media-notice button{flex:none;}
</style>
