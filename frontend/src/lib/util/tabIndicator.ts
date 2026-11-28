import type { Action } from 'svelte/action';

const isSelected = ':is([aria-current]:not([aria-current="false"]), [aria-pressed="true"])';

export function reduceMotion() {
  return document.documentElement.dataset.reducedMotion === 'true' ||
    matchMedia('(prefers-reduced-motion: reduce)').matches;
}

// Keep the marker in the scrollable track's coordinates, even on wrapped rows.
export const tabIndicator: Action<HTMLElement> = (track) => {
  let frame = 0;

  function place() {
    frame = 0;
    const selected = track.querySelector<HTMLElement>(`:scope > ${isSelected}`);
    if (!selected || !selected.offsetWidth) {
      delete track.dataset.tabMarker;
      return;
    }

    track.style.setProperty('--tab-marker-x', `${selected.offsetLeft}px`);
    track.style.setProperty('--tab-marker-y', `${selected.offsetTop}px`);
    track.style.setProperty('--tab-marker-width', `${selected.offsetWidth}px`);
    track.style.setProperty('--tab-marker-height', `${selected.offsetHeight}px`);
    track.dataset.tabMarker = '';
  }

  function schedule() {
    if (!frame) frame = requestAnimationFrame(place);
  }

  const sizes = new ResizeObserver(schedule);
  function observeTabs() {
    sizes.disconnect();
    sizes.observe(track);
    for (const child of track.children) sizes.observe(child);
  }

  const changes = new MutationObserver((entries) => {
    if (entries.some(entry => entry.type === 'childList' && entry.target === track)) observeTabs();
    schedule();
  });
  changes.observe(track, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-current', 'aria-pressed'] });
  place();
  observeTabs();

  return {
    destroy() {
      cancelAnimationFrame(frame);
      changes.disconnect();
      sizes.disconnect();
    }
  };
};

type TabPosition = number | { index: number; key: string; childSelector: string };

export const tabPanel: Action<HTMLElement, TabPosition> = (container, position) => {
  let current = position;
  let frame = 0;
  let animation: Animation | undefined;

  return {
    update(next) {
      const before = typeof current === 'number' ? current : current.key;
      const after = typeof next === 'number' ? next : next.key;
      if (after === before) return;
      const beforeIndex = typeof current === 'number' ? current : current.index;
      const afterIndex = typeof next === 'number' ? next : next.index;
      const direction = afterIndex >= beforeIndex ? 1 : -1;
      current = next;
      cancelAnimationFrame(frame);
      animation?.cancel();
      if (reduceMotion()) return;

      frame = requestAnimationFrame(() => {
        if (reduceMotion()) return;
        const panel = typeof next === 'number' ? container : container.querySelector(next.childSelector);
        if (!panel) return;
        panel.setAttribute('data-motion-panel', '');
        // Screen-sized panels have little inline gutter on phones. Vertical
        // motion keeps their controls within the viewport during navigation.
        const movement = matchMedia('(max-width: 820px)').matches ? 'translateY' : 'translateX';
        animation = panel.animate([
          { transform: `${movement}(${direction * 10}px)`, opacity: .72 },
          { transform: 'none', opacity: 1 }
        ], { duration: 240, easing: 'cubic-bezier(.22,.75,.24,1)' });
      });
    },
    destroy() {
      cancelAnimationFrame(frame);
      animation?.cancel();
    }
  };
};
