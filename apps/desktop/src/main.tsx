import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import "./index.css";
import App from "./App.tsx";

// Only the macOS overlay title bar draws native window controls on top of the webview.
if (isTauri() && navigator.platform.startsWith("Mac")) {
  document.documentElement.dataset.macosTitlebar = "overlay";
}

const root = document.getElementById("root");
if (!root) throw new Error("#root missing from index.html");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
