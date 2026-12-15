import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { Overlay } from "./components/Overlay";
import "./styles.css";

// The same bundle serves the main window and the game overlay (index.html#overlay).
const isOverlay = window.location.hash === "#overlay";

createRoot(document.getElementById("root")!).render(<StrictMode>{isOverlay ? <Overlay /> : <App />}</StrictMode>);
