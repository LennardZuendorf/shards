import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./index.css";
import App from "./App.tsx";
import { installContextMenuGuard } from "./lib/context-menu";
import { startUnsavedSync } from "./lib/unsaved";
import { syncFullscreen } from "./lib/window-chrome";

// Only the macOS overlay title bar draws native window controls on top of the webview.
if (isTauri() && navigator.platform.startsWith("Mac")) {
  document.documentElement.dataset.macosTitlebar = "overlay";
  syncFullscreen(getCurrentWindow(), document.documentElement);
}

if (isTauri()) installContextMenuGuard();

// The first call also resets the shell's flag after a webview reload.
if (isTauri()) startUnsavedSync((dirty) => void invoke("shards_set_unsaved", { dirty }).catch(() => {}));

const root = document.getElementById("root");
if (!root) throw new Error("#root missing from index.html");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
