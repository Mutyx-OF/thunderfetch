import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import { applyTheme, loadTheme } from "./lib/theme";

// Paint the saved theme before the first frame so the window never flashes
// the default palette.
applyTheme(loadTheme());

const target = document.getElementById("app");
if (!target) {
  throw new Error("missing #app mount point");
}

export default mount(App, { target });
