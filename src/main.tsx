// React entry point for the Tauri/WebKitGTK build of Again.

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles/dark-menu.css";
import App from "./App";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
