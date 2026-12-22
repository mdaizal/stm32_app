import "./style.css";
import { startApp } from "./app";
import { tauriBackend } from "./backend";

startApp(document.querySelector<HTMLElement>("#app")!, tauriBackend, import.meta.env.PROD);
