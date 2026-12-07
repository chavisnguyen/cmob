import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App.tsx";
import { LabGate } from "./components/terminal/lab/LabGate.tsx";

// A deploy replaces the hashed chunks; a tab opened before it would white-screen on its next lazy
// import. Reload once to pick up the new build (the flag stops a loop if the chunk is truly gone).
window.addEventListener("vite:preloadError", (event) => {
  if (sessionStorage.getItem("cmob_chunk_reload")) return;
  sessionStorage.setItem("cmob_chunk_reload", "1");
  event.preventDefault();
  window.location.reload();
});
window.addEventListener("load", () => sessionStorage.removeItem("cmob_chunk_reload"));

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <LabGate>
      <App />
    </LabGate>
  </StrictMode>,
);
