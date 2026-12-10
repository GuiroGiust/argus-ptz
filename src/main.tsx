import ReactDOM from "react-dom/client";
import App from "./App";
import { PopoutApp } from "./components/popout/popout-app";
import { ErrorBoundary } from "./components/error-boundary";
import { isPopoutView } from "./lib/popout-view";
import "./index.css";
import "./styles/styles.css";

// No StrictMode: it double-invokes effects/renders and slows cold start in both
// dev and (if left on) production. Prefer single mount for PTZ desktop UX.
const Root = isPopoutView(window.location.search) ? PopoutApp : App;
ReactDOM.createRoot(document.getElementById("root")!).render(
  <ErrorBoundary>
    <Root />
  </ErrorBoundary>,
);
