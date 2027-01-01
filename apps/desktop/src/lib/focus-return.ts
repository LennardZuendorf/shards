/**
 * Where focus goes when a dialog or sheet closes (the shared primitives use this). Most overlays
 * are opened from state so we remember focus before the opening render.
 */
import { createContext, useContext, useState, type FocusEvent } from "react";

const OVERLAY = '[role="dialog"], [role="alertdialog"]';
/** Open overlay element → the candidates it will restore to, for overlays opened from inside it. */
const origins = new WeakMap<Element, HTMLElement[]>();

/** `el` first, then what to use once `el` is gone: its menu's trigger, or its overlay's own origin. */
function candidates(el: Element | null): HTMLElement[] {
  if (!(el instanceof HTMLElement) || el === document.body) return [];
  const menu = el.closest('[role="menu"]');
  if (menu) {
    // A context menu names no trigger (no aria-labelledby): take the open one.
    const opener =
      document.getElementById(menu.getAttribute("aria-labelledby") ?? "") ??
      document.querySelector('[data-slot="context-menu-trigger"][data-popup-open]');
    return candidates(opener);
  }
  const overlay = el.closest(OVERLAY);
  return [el, ...((overlay && origins.get(overlay)) || [])];
}

/** Call in the overlay's root: reads the focused element in the render that opens it, before any `autoFocus`. */
export function useFocusOrigin(open: boolean | undefined): HTMLElement[] {
  const [state, setState] = useState<{ open: boolean; origin: HTMLElement[] }>({ open: false, origin: [] });
  if (!!open !== state.open) {
    setState({ open: !!open, origin: open ? candidates(document.activeElement) : state.origin });
  }
  return state.origin;
}

export const FocusOriginContext = createContext<HTMLElement[]>([]);

/** Handlers for the overlay's content element. A caller that prevents the close event keeps control. */
export function useFocusReturn(onCloseAutoFocus?: (e: Event) => void) {
  const origin = useContext(FocusOriginContext);
  return {
    onFocusCapture: (e: FocusEvent) => void origins.set(e.currentTarget, origin),
    onCloseAutoFocus: (e: Event) => {
      onCloseAutoFocus?.(e);
      if (e.defaultPrevented) return;
      const live = origin.filter((el) => el.isConnected);
      if (!live.length) return;
      // Focus already moved into another overlay (palette → Quick add): leave it there.
      // Otherwise take the first candidate that accepts it: a disabled or hidden one does not.
      const kept =
        !!document.activeElement?.closest('[role="dialog"][data-open], [role="alertdialog"][data-open]') ||
        live.some((el) => {
          el.focus({ preventScroll: true });
          return document.activeElement === el;
        });
      if (kept) e.preventDefault();
    },
  };
}


/** Adapt the app's cancellable restoration callback to the Base UI finalFocus contract. */
export function useOverlayReturn(onCloseAutoFocus?: (event: Event) => void) {
  const handlers = useFocusReturn(onCloseAutoFocus);
  return {
    onFocusCapture: handlers.onFocusCapture,
    finalFocus: () => {
      // Wait until the popup is gone and the underlying document is no longer inert.
      queueMicrotask(() => handlers.onCloseAutoFocus(new Event("restorefocus", { cancelable: true })));
      return false;
    },
  };
}
