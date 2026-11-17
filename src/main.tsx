import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./components/error-boundary";
import "./index.css";
import "./styles/styles.css";

// No StrictMode: it double-invokes effects/renders and slows cold start in both
// dev and (if left on) production. Prefer single mount for PTZ desktop UX.
ReactDOM.createRoot(document.getElementById("root")!).render(
  <ErrorBoundary>
    <App />
  </ErrorBoundary>,
);
