import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ThemeProvider, ThemeToggle } from "./theme-provider";
import "../../../packages/theme/src/tokens.css";
import "./styles.css";
ReactDOM.createRoot(document.getElementById("root")!).render(<React.StrictMode><ThemeProvider><App /><ThemeToggle /></ThemeProvider></React.StrictMode>);