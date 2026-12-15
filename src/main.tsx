import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { Overlay } from "./components/Overlay";
import "./styles.css";
import { followSystemTheme } from "./theme";

// The same bundle serves the main window and the game overlay (index.html#overlay).
const isOverlay = window.location.hash === "#overlay";

const render = () =>
  createRoot(document.getElementById("root")!).render(<StrictMode>{isOverlay ? <Overlay /> : <App />}</StrictMode>);

if (isOverlay) {
  render();
} else {
  // Apply the Windows theme before the first paint so the window doesn't flash.
  followSystemTheme().finally(render);
}
