import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ThemeProvider, ThemeToggle } from "./theme-provider";
import "../../../packages/theme/src/tokens.css";
import "./styles.css";
import { reportClientError } from "../../../packages/contracts/src/errors";

window.addEventListener("error", event => {
  reportClientError("Uncaught browser error", event.error ?? event.message);
});
window.addEventListener("unhandledrejection", event => {
  reportClientError("Unhandled browser promise rejection", event.reason);
});
ReactDOM.createRoot(document.getElementById("root")!).render(<React.StrictMode><ThemeProvider><App /><ThemeToggle /></ThemeProvider></React.StrictMode>);