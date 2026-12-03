/** Keep keyboard focus in the topmost modal and return it to the opener. */
export function focusDialog(node: HTMLElement, enabled = true) {
  let previous: HTMLElement | null = null;
  let active = false;
  const controls = () => [...node.querySelectorAll<HTMLElement>('button:not([disabled]),a[href],input:not([disabled]):not([type="hidden"]),select:not([disabled]),textarea:not([disabled]),[tabindex="0"]')].filter((item) => item.tabIndex >= 0 && item.getClientRects().length && getComputedStyle(item).visibility === 'visible' && !item.closest('[inert]'));
  function update(next: boolean) {
    if (active === next) return;
    active = next;
    if (active) {
      previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      queueMicrotask(() => {
        if (!active || !node.isConnected || node.closest('[inert]')) return;
        const items = controls();
        (node.querySelector<HTMLElement>('[data-dialog-initial-focus]') || items.find(item => item.matches('input:not([readonly])')) || items[0] || node).focus();
      });
    } else {
      if (previous?.isConnected && !previous.closest('[inert]') && (node.contains(document.activeElement) || document.activeElement === document.body)) previous.focus();
      previous = null;
    }
  }
  const handler = (event: KeyboardEvent) => {
    if (!active || event.defaultPrevented || event.key !== 'Tab' || !node.contains(document.activeElement)) return;
    const items = controls(); const first = items[0]; const last = items.at(-1);
    if (!first) { event.preventDefault(); node.focus(); }
    else if (document.activeElement === node) { event.preventDefault(); (event.shiftKey ? last : first)?.focus(); }
    else if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
    else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
  };
  node.addEventListener('keydown', handler);
  update(enabled);
  return { update, destroy() { node.removeEventListener('keydown', handler); update(false); } };
}
