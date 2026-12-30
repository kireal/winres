(() => {
  "use strict";
  const byId = id => document.getElementById(id);
  const status = byId("status"), scale = byId("scale");
  const mode = byId("mode");
  let mirror = false;
  let image = byId("image");
  const clock = document.createElement("span");
  const field = byId("link"), notice = byId("notice"), unlock = byId("unlock");
  const valid = s => /^[a-f0-9]{64}$/.test(s);
  let key = "";
  let active, timer, current;

  function release() {
    image.hidden = scale.hidden = mode.hidden = true;
    inspector.clear();
    image.removeAttribute("src");
    if (current) URL.revokeObjectURL(current);
    current = undefined;
  }
  function message(state, title, detail, locked = false) {
    release();
    status.className = "";
    status.textContent = state;
    byId("title").textContent = title;
    byId("message").textContent = detail;
    unlock.hidden = !locked;
    notice.hidden = false;
  }
  function lock(detail) {
    key = "";
    message("Locked", "Connect to WinRes", detail, true);
  }
  function signIn(candidate) {
    suspend();
    key = candidate;
    image.classList.remove("full");
    scale.textContent = "Full size";
    mirror = false;
    message("Connecting", "Waiting for WinRes", "Keep the WinRes window open on your PC.");
    refresh();
  }
  function readAddress() {
    const candidate = location.hash.slice(1);
    if (location.hash) history.replaceState(null, "", "/");
    if (valid(candidate)) signIn(candidate);
    else {
      suspend();
      lock("Copy the private link from WinRes settings and paste it below.");
    }
  }
  function connect() {
    const value = field.value.trim();
    field.value = "";
    try {
      const url = new URL(value);
      if (url.origin === location.origin && !url.username && !url.password && !url.search && url.pathname === "/" && valid(url.hash.slice(1))) {
        signIn(url.hash.slice(1));
        return;
      }
    } catch {}
    lock("Paste the entire private link for this address from WinRes settings.");
  }
  function live(response, received, paused = false) {
    mode.hidden = false;
    notice.hidden = true;
    mode.textContent = mirror ? "Explore" : "Mirror";
    mode.title = mirror ? "Browse charts on this device" : "See the exact WinRes window";
    status.className = paused ? "paused" : "live";
    clock.textContent = " · " + new Date().toLocaleTimeString();
    status.replaceChildren(paused ? "Paused" : "Live", clock);
    const after = Number(response.headers.get("X-WinRes-After-Ms")) || 1000;
    return Math.max(100, Math.ceil(Math.min(5000, after) - (performance.now() - received)));
  }
  async function refresh() {
    if (!key || document.hidden || active) return;
    let delay = 1200;
    const request = new AbortController();
    active = request;
    const timeout = setTimeout(() => request.abort(), 8000);
    try {
      const headers = {"X-WinRes-Key": key};
      const revision = document.documentElement.dataset.revision;
      if (!mirror && revision) headers["X-WinRes-Theme"] = revision;
      const response = await fetch(mirror ? "/frame" : "/inspect", {
        headers, signal: request.signal,
        cache: "no-store", mode: "same-origin", redirect: "error"
      });
      if (active !== request) return;
      const type = response.headers.get("Content-Type")?.split(";",1)[0].trim().toLowerCase();
      if (response.status === 403) {
        lock("The private link is no longer valid. Copy a new one from WinRes settings.");
      } else if (response.status === 204) {
        message("Private", "Viewing paused", "WinRes is showing a private view. The dashboard will return when it closes.");
      } else if (!mirror && response.status === 200 && type === "application/json") {
        const received = performance.now();
        const sample = await response.json();
        if (active !== request) return;
        inspector.update(sample);
        delay = live(response, received, sample.paused);
      } else if (mirror && response.status === 200 && type === "image/png") {
        const received = performance.now();
        const blob = await response.blob();
        if (active !== request) return;
        // WebKit can paint a blank frame during a src change. Leave the
        // previous image and scroll position intact until decoding finishes.
        const url = URL.createObjectURL(blob);
        const next = new Image();
        next.src = url;
        try {
          await next.decode();
          if (active !== request) return;
          next.id = image.id;
          next.alt = image.alt;
          next.className = image.className;
          next.draggable = false;
          image.replaceWith(next);
          image = next;
          if (current) URL.revokeObjectURL(current);
          current = url;
        } finally {
          if (current !== url) URL.revokeObjectURL(url);
        }
        scale.hidden = false;
        delay = live(response, received);
      } else {
        if (mirror) {
          message("Waiting", "Waiting for an image", "Bring WinRes forward or choose Explore to see the dashboard.");
          mode.hidden = false;
          mode.textContent = "Explore";
        } else {
          message("Waiting", "Waiting for readings", "Keep WinRes open on your PC.");
        }
      }
    } catch {
      if (active === request) {
        message("Offline", "Reconnecting", "Check the connection and make sure the viewer is enabled on your PC.");
        delay = 3000;
      }
    } finally {
      clearTimeout(timeout);
      if (active === request) {
        active = undefined;
        if (key && !document.hidden) timer = setTimeout(refresh, delay);
      }
    }
  }

  function suspend() {
    clearTimeout(timer);
    active?.abort();
    active = undefined;
    field.value = "";
    if (key) message("Paused", "Waiting for WinRes", "Reconnecting to the window on your PC.");
  }
  byId("connect").onclick = connect;
  field.onkeydown = e => { if (e.key === "Enter") connect(); };
  mode.onclick = () => {
    if (!key) return;
    suspend();
    mirror = !mirror;
    image.classList.remove("full");
    scale.textContent = "Full size";
    notice.parentElement.scrollTo(0,0);
    byId("title").textContent = mirror ? "Opening the WinRes window" : "Loading graphs";
    refresh();
  };
  scale.onclick = () => {
    scale.textContent = image.classList.toggle("full") ? "Fit window" : "Full size";
  };
  document.addEventListener("visibilitychange", () => document.hidden ? suspend() : refresh());
  addEventListener("pagehide", suspend);
  addEventListener("pageshow", e => { if (e.persisted) refresh(); });
  // Opening a fresh private link in this tab can change only its fragment.
  addEventListener("hashchange", readAddress);
  readAddress();
})();
