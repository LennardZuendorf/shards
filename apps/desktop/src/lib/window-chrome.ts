/** Keeps the native window in step with the app: title bar theme and full-screen layout. */

/** `null` leaves the window on the OS theme, so `matchMedia` keeps reporting it. */
export function windowTheme(mode: "system" | "light" | "dark"): "light" | "dark" | null {
  return mode === "system" ? null : mode;
}

/** Sets `data-fullscreen` on `root`: there are no traffic lights to clear in full screen. */
export function syncFullscreen(
  win: { isFullscreen(): Promise<boolean>; onResized(cb: () => void): Promise<() => void> },
  root: HTMLElement,
): void {
  const update = () =>
    void win
      .isFullscreen()
      .then((on) => root.toggleAttribute("data-fullscreen", on))
      .catch(() => {});
  update();
  void win.onResized(update).catch(() => {});
}
