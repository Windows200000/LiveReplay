// Starts the web viewer (a file of its own: the site's Content-Security-Policy allows no inline scripts).
import init from "/livereplay_web.js";
init({ module_or_path: "/livereplay_web_bg.wasm" }).then(() => document.getElementById("loading").remove());

// Some browsers (DuckDuckGo) scroll the page while a finger moves on the viewer despite the
// canvas's touch-action: none; stop that here (the viewer still gets every touch).
const canvas = document.getElementById("livereplay");
const keepTouch = (e) => { if (e.cancelable) e.preventDefault(); };
canvas.addEventListener("touchstart", keepTouch, { passive: false });
canvas.addEventListener("touchmove", keepTouch, { passive: false });
