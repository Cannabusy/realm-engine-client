import { createRoot } from "react-dom/client";
import { Component, type ReactNode, type ErrorInfo } from "react";
import App from "./App";
import "./index.css";

// Global error handler — catch JS errors that crash React
window.onerror = (msg, src, line, col, err) => {
  document.body.style.background = "#1a0000";
  document.body.style.color = "#ff4444";
  document.body.style.padding = "20px";
  document.body.style.fontFamily = "monospace";
  document.body.innerHTML = `<h2>JS Error</h2><pre>${msg}\n${src}:${line}:${col}\n${err?.stack ?? ""}</pre>`;
};
window.onunhandledrejection = (e) => {
  console.error("[unhandled rejection]", e.reason);
};

class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("[ErrorBoundary]", error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      return (
        <div style={{ background: "#1a0000", color: "#ff4444", padding: 20, fontFamily: "monospace", height: "100vh", overflow: "auto" }}>
          <h2>React Render Error</h2>
          <pre>{this.state.error.message}</pre>
          <pre>{this.state.error.stack}</pre>
        </div>
      );
    }
    return this.props.children;
  }
}

createRoot(document.getElementById("root")!).render(
  <ErrorBoundary>
    <App />
  </ErrorBoundary>
);
