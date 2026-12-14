// NeoOS 9 website: the clock, tabs, copy buttons, window boxes and the
// latest Installer release.

const REPO = "arc360alt/NeoOS9";
const ASSET = "neoos9-installer-linux-x86_64";

// ---- the menu bar clock ----
const clock = document.getElementById("clock");
function tick() {
  clock.textContent = new Date().toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}
tick();
setInterval(tick, 10000);

// ---- tabs ----
const tabs = [...document.querySelectorAll('[role="tab"]')];
function select(tab) {
  for (const t of tabs) {
    const on = t === tab;
    t.setAttribute("aria-selected", on);
    t.tabIndex = on ? 0 : -1;
    document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
  }
}
for (const t of tabs) {
  t.addEventListener("click", () => select(t));
  t.addEventListener("keydown", (e) => {
    const i = tabs.indexOf(t);
    const next = e.key === "ArrowRight" ? tabs[(i + 1) % tabs.length] : e.key === "ArrowLeft" ? tabs[(i - 1 + tabs.length) % tabs.length] : null;
    if (next) {
      select(next);
      next.focus();
    }
  });
}

// ---- copy buttons ----
for (const b of document.querySelectorAll("[data-copy]")) {
  b.addEventListener("click", async () => {
    const text = document.getElementById(b.dataset.copy).textContent;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const r = document.createRange();
      r.selectNodeContents(document.getElementById(b.dataset.copy));
      getSelection().removeAllRanges();
      getSelection().addRange(r);
      document.execCommand("copy");
    }
    b.textContent = "Copied";
    b.classList.add("copied");
    setTimeout(() => {
      b.textContent = "Copy";
      b.classList.remove("copied");
    }, 1500);
  });
}

// ---- window boxes: close hides, collapse shades; menus bring them back ----
for (const w of document.querySelectorAll(".win")) {
  w.querySelector(".closebox").addEventListener("click", () => (w.hidden = true));
  w.querySelector(".shadebox").addEventListener("click", () => w.classList.toggle("shaded"));
  w.querySelector(".titlebar").addEventListener("dblclick", (e) => {
    if (e.target.closest("button")) return;
    w.classList.toggle("shaded");
  });
}
for (const a of document.querySelectorAll("[data-open]")) {
  a.addEventListener("click", () => {
    const w = document.getElementById(a.dataset.open);
    w.hidden = false;
    w.classList.remove("shaded");
  });
}

// ---- the latest Installer release ----
const release = document.getElementById("release");
const download = document.getElementById("download");
function size(bytes) {
  return bytes > 1e6 ? (bytes / 1e6).toFixed(1) + " MB" : Math.round(bytes / 1e3) + " KB";
}
fetch(`https://api.github.com/repos/${REPO}/releases/latest`, { headers: { Accept: "application/vnd.github+json" } })
  .then((r) => {
    if (r.status === 404) throw new Error("none");
    if (!r.ok) throw new Error("unavailable");
    return r.json();
  })
  .then((rel) => {
    const asset = (rel.assets || []).find((a) => a.name === ASSET);
    if (!asset) throw new Error("none");
    download.href = asset.browser_download_url;
    const version = (rel.tag_name || "").replace(/^installer-/, "");
    const date = new Date(rel.published_at).toLocaleDateString([], { year: "numeric", month: "short", day: "numeric" });
    release.textContent = `Version ${version} · ${date} · ${size(asset.size)} · Linux x86_64`;
  })
  .catch((e) => {
    if (e.message === "none") {
      download.classList.add("disabled");
      download.setAttribute("aria-disabled", "true");
      release.textContent = "The Installer hasn't been released yet. Use Advanced Install for now.";
    }
    // Otherwise (offline, rate-limited) the plain latest-release link still works.
  });
