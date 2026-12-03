// Starts the web viewer (a file of its own: the site's Content-Security-Policy allows no inline scripts).
import init from "/livereplay_web.js";
init({ module_or_path: "/livereplay_web_bg.wasm" }).then(() => document.getElementById("loading").remove());

// Some browsers (DuckDuckGo) scroll the page while a finger moves on the viewer despite the
// canvas's touch-action: none. While a finger is on the viewer the page can't scroll at all
// (class "lock"; the scroll position stays), and the touches aren't the browser's.
const canvas = document.getElementById("livereplay");
const root = document.documentElement;
const keepTouch = (e) => {
  root.classList.add("lock");
  if (e.cancelable) e.preventDefault();
};
const release = (e) => { if (e.touches.length === 0) root.classList.remove("lock"); };
canvas.addEventListener("touchstart", keepTouch, { passive: false });
canvas.addEventListener("touchmove", keepTouch, { passive: false });
canvas.addEventListener("touchend", release);
canvas.addEventListener("touchcancel", release);