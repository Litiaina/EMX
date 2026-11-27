<script lang="ts">
  import { tick } from 'svelte';
  import Expand from '@lucide/svelte/icons/maximize-2';
  import Minus from '@lucide/svelte/icons/minus';
  import Plus from '@lucide/svelte/icons/plus';
  import type { PlanArea, PlanPoint } from '../api/moduleViews';
  import { reduceMotion } from '../util/tabIndicator';

  let { url, areas, selected = '', matches = new Set<string>(), draft = null, onArea, onPoint, onImageError }:
    { url: string; areas: PlanArea[]; selected?: string; matches?: Set<string>; draft?: PlanPoint[] | null;
      onArea: (uid: string) => void; onPoint?: (point: PlanPoint) => void; onImageError: () => void } = $props();
  let viewport: HTMLDivElement;
  let overlay: SVGSVGElement;
  let zoom = $state(100);
  let aspect = $state(1.6);
  let width = $state(0);
  let height = $state(0);
  const fit = $derived(Math.max(0,Math.min(width-24,(height-24)*aspect)));
  let drag: {x:number;y:number;left:number;top:number;moving:boolean}|null = null;
  let dragged = false;
  function beginPan(event:PointerEvent) {
    dragged = false;
    if (event.pointerType !== 'mouse' || event.button !== 0 || zoom===100 || draft) return;
    drag={x:event.clientX,y:event.clientY,left:viewport.scrollLeft,top:viewport.scrollTop,moving:false};
  }
  function movePan(event:PointerEvent) {
    if(!drag)return;
    const x=event.clientX-drag.x,y=event.clientY-drag.y;
    if(!drag.moving&&Math.hypot(x,y)<5)return;
    if(!drag.moving)viewport.setPointerCapture(event.pointerId);
    drag.moving=true;dragged=true;
    viewport.scrollLeft=drag.left-x;viewport.scrollTop=drag.top-y;
  }
  function imageLoaded(image:HTMLImageElement) {
    if(image.naturalHeight)aspect=image.naturalWidth/image.naturalHeight;
    if(selected)void center(selected);
  }
  const pointList = (points: PlanPoint[]) => points.map(([x, y]) => `${x},${y}`).join(' ');

  $effect(() => {
    const id = selected;
    if (id) void center(id);
  });

  async function center(id: string) {
    await tick();
    const area = overlay?.querySelector(`[data-area="${CSS.escape(id)}"]`);
    if (!viewport || !area) return;
    const outer = viewport.getBoundingClientRect();
    const inner = area.getBoundingClientRect();
    viewport.scrollTo({
      left: viewport.scrollLeft + inner.left + inner.width / 2 - outer.left - outer.width / 2,
      top: viewport.scrollTop + inner.top + inner.height / 2 - outer.top - outer.height / 2,
      behavior: reduceMotion() ? 'instant' : 'smooth',
    });
  }

  function changeZoom(delta: number) {
    zoom = Math.min(500, Math.max(100, zoom + delta));
    if (selected) void center(selected);
  }
  function mark(event: MouseEvent) {
    if (!onPoint || !overlay) return;
    const rect = overlay.getBoundingClientRect();
    const normalize = (value: number, dimension: number) => Math.round(Math.max(0, Math.min(10_000, value / dimension * 10_000)));
    onPoint([normalize(event.clientX - rect.left, rect.width), normalize(event.clientY - rect.top, rect.height)]);
  }
</script>

<div class="plan-board">
  <div class="plan-controls" aria-label="Plan zoom">
    <button class="button small icon-label" type="button" onclick={() => { zoom = 100; if (selected) void center(selected); }}><Expand size={14}/>Fit plan</button>
    <div class="zoom-buttons">
      <button class="button small" type="button" onclick={() => changeZoom(-50)} disabled={zoom <= 100} aria-label="Zoom out"><Minus size={15}/></button>
      <span aria-live="polite">{zoom}%</span>
      <button class="button small" type="button" onclick={() => changeZoom(50)} disabled={zoom >= 500} aria-label="Zoom in"><Plus size={15}/></button>
    </div>
  </div>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (Make the scrollable plan reachable for keyboard scrolling.) -->
  <div class="plan-viewport" class:pannable={zoom>100&&!draft} bind:this={viewport} bind:clientWidth={width} bind:clientHeight={height} tabindex="0" role="region" aria-label="Scrollable plan"
    onpointerdown={beginPan} onpointermove={movePan} onpointerup={()=>drag=null} onpointercancel={()=>drag=null} onpointerleave={()=>{if(!drag?.moving)drag=null;}}>
    <div class="plan-stage">
    <div class="sheet" style:width={fit ? `${fit*zoom/100}px` : '100%'}>
      <img src={url} alt="Site blueprint" draggable="false" onload={event=>{if(event.currentTarget instanceof HTMLImageElement)imageLoaded(event.currentTarget);}} onerror={onImageError} />
      <svg aria-label="Marked areas" role="group" viewBox="0 0 10000 10000" preserveAspectRatio="none" bind:this={overlay}>
        {#each areas as area (area.location_uid)}
          <polygon
            data-area={area.location_uid}
            points={pointList(area.points)}
            class:selected={selected === area.location_uid}
            class:match={matches.has(area.location_uid)}
            aria-label={area.label}
            role="button" tabindex="-1"
            onclick={() => { if(!dragged)onArea(area.location_uid); }}
            onkeydown={event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); onArea(area.location_uid); } }}
          ><title>{area.label}</title></polygon>
        {/each}
        {#if draft?.length}
          <polyline points={pointList(draft)} />
          {#each draft as [x,y], i (i)}
            <path d={`M ${x-55},${y} h 110 M ${x},${y-55} v 110`} />
          {/each}
        {/if}
      </svg>
      {#if draft}
        <button class="draw-surface" type="button" aria-label="Place a corner on the plan" tabindex="-1" onclick={mark}></button>
      {/if}
    </div>
    </div>
  </div>
</div>

<style>
  .plan-board { min-width:0; border:1px solid var(--line); border-radius:var(--card-radius); overflow:hidden; }
  .plan-controls { display:flex; align-items:center; gap:.45rem; flex-wrap:wrap; padding:.5rem .65rem; background:var(--surface); justify-content:space-between; border-bottom:1px solid var(--line); }
  .plan-controls span { color:var(--muted); font-size:.85rem; font-variant-numeric:tabular-nums; }
  .zoom-buttons { display:flex;align-items:center;gap:.5rem; }
  .zoom-buttons span { min-width:3.25rem;text-align:center; }
  .plan-viewport { height:clamp(19rem,53dvh,42rem); overflow:auto; background:var(--surface-2); }
  .plan-viewport.pannable { cursor:grab; }
  .plan-stage { display:grid;place-items:center;box-sizing:border-box;padding:12px;width:max-content;min-width:100%;min-height:100%; }
  .sheet { position:relative;line-height:0;box-shadow:0 1px 8px #11182722;user-select:none; }
  img { display:block; width:100%; height:auto; }
  svg,.draw-surface { position:absolute; inset:0; width:100%; height:100%; }
  polygon { fill:rgb(30 117 190 / .035); stroke:#527a95; stroke-width:1; vector-effect:non-scaling-stroke; cursor:pointer; }
  polygon:hover,polygon.match { fill:rgb(43 145 218 / .35); stroke:#17608e; stroke-width:2; }
  polygon.selected { fill:rgb(65 142 219 / .28); stroke:#163a54; stroke-width:3; }
  polyline,path { fill:none; stroke:#ab290c; stroke-width:3; vector-effect:non-scaling-stroke; pointer-events:none; }
  .draw-surface { background:none; border:0; cursor:crosshair; }
</style>
