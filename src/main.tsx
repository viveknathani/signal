import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import MenuBar from "./MenuBar";

const isMenuBar = isTauri() && getCurrentWebviewWindow().label === "menu-bar";
if (isMenuBar) {
  document.documentElement.classList.add("menu-bar-window");
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {isMenuBar ? <MenuBar /> : <App />}
  </React.StrictMode>,
);
