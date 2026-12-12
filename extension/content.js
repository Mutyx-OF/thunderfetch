/**
 * In-page Turbofetch button.
 *
 * On YouTube watch pages it sits next to Subscribe. On any other page with a
 * <video> element it floats in the corner. Clicking it opens a quality menu,
 * then sends the page and the chosen quality to the desktop app.
 */

(() => {
  const QUALITIES = [
    ["best", "Best available"],
    ["1080", "1080p"],
    ["720", "720p"],
    ["480", "480p"],
    ["360", "360p"],
    ["audio", "Audio only"],
  ];
  const BUTTON_ID = "turbofetch-inline-button";
  const FLOAT_ID = "turbofetch-floating-button";
  const MENU_ID = "turbofetch-quality-menu";

  let menu = null;
  let menuAnchor = null;
  let lastUrl = location.href;
  let timer = null;
  let watchSince = 0;

  const isYouTube = () => /(^|\.)youtube\.com$/.test(location.hostname);

  function pageUrl() {
    if (isYouTube()) {
      const id = new URLSearchParams(location.search).get("v");
      if (id) return `https://www.youtube.com/watch?v=${id}`;
    }
    return location.href;
  }

  function capture(quality) {
    return new Promise((resolve) => {
      chrome.runtime.sendMessage(
        {
          type: "capture",
          url: pageUrl(),
          referrer: location.href,
          quality,
        },
        (response) => {
          const error = chrome.runtime.lastError;
          if (error) {
            resolve({ accepted: false, error: error.message });
            return;
          }
          resolve(response || { accepted: false, error: "No reply from Turbofetch." });
        },
      );
    });
  }

  function toast(text, ok) {
    const pill = document.createElement("div");
    pill.textContent = text;
    pill.style.cssText = [
      "position:fixed",
      "left:50%",
      "bottom:28px",
      "transform:translateX(-50%)",
      "z-index:2147483002",
      "max-width:80vw",
      "display:flex",
      "align-items:center",
      "gap:8px",
      "padding:10px 14px",
      "border-radius:10px",
      "font:12px -apple-system,'Segoe UI',sans-serif",
      "color:#e6ebf2",
      `border:1px solid ${ok ? "rgba(16,185,129,.4)" : "rgba(239,68,68,.4)"}`,
      "background:rgba(22,25,30,.97)",
      "box-shadow:0 14px 38px rgba(0,0,0,.6)",
    ].join(";");
    document.documentElement.appendChild(pill);
    setTimeout(() => pill.remove(), 4200);
  }

  function closeMenu() {
    if (menu) menu.remove();
    if (menuAnchor) menuAnchor.dataset.turbofetchOpen = "";
    menu = null;
    menuAnchor = null;
    document.removeEventListener("click", onOutside, true);
    document.removeEventListener("keydown", onKey, true);
  }

  function onOutside(event) {
    if (!menu) return;
    if (menu.contains(event.target) || menuAnchor?.contains(event.target)) return;
    closeMenu();
  }

  function onKey(event) {
    if (event.key === "Escape") closeMenu();
  }

  async function pick(quality) {
    closeMenu();
    const response = await capture(quality);
    if (response.accepted) {
      toast("Sent. Confirm in Turbofetch.", true);
    } else {
      toast(response.error || "Turbofetch did not accept this page.", false);
    }
  }

  function openMenu(anchor) {
    if (menu) {
      closeMenu();
      return;
    }
    const rect = anchor.getBoundingClientRect();
    const width = 190;
    const left = Math.max(8, Math.min(rect.left, innerWidth - width - 8));
    const top = Math.min(rect.bottom + 6, innerHeight - 250);

    menu = document.createElement("div");
    menu.id = MENU_ID;
    menu.style.cssText = [
      "position:fixed",
      `top:${Math.max(8, top)}px`,
      `left:${left}px`,
      `width:${width}px`,
      "z-index:2147483001",
      "padding:6px",
      "border-radius:12px",
      "border:1px solid rgba(255,255,255,.12)",
      "background:#1b2027",
      "box-shadow:0 20px 48px rgba(0,0,0,.65)",
      "font:12px -apple-system,'Segoe UI',sans-serif",
      "color:#e6ebf2",
    ].join(";");

    const title = document.createElement("div");
    title.textContent = "Download quality";
    title.style.cssText =
      "padding:6px 9px 8px;font:9px 'SFMono-Regular',Menlo,monospace;letter-spacing:.12em;text-transform:uppercase;color:#5d6672;";
    menu.appendChild(title);

    for (const [value, label] of QUALITIES) {
      const item = document.createElement("button");
      item.type = "button";
      item.textContent = label;
      item.style.cssText =
        "display:block;width:100%;padding:8px 9px;border:0;border-radius:8px;background:transparent;color:#e6ebf2;font:12px -apple-system,'Segoe UI',sans-serif;text-align:left;cursor:pointer;";
      item.addEventListener("mouseenter", () => {
        item.style.background = "rgba(255,255,255,.07)";
      });
      item.addEventListener("mouseleave", () => {
        item.style.background = "transparent";
      });
      item.addEventListener("click", (event) => {
        event.stopPropagation();
        void pick(value);
      });
      menu.appendChild(item);
    }

    document.documentElement.appendChild(menu);
    menuAnchor = anchor;
    anchor.dataset.turbofetchOpen = "1";
    setTimeout(() => {
      document.addEventListener("click", onOutside, true);
      document.addEventListener("keydown", onKey, true);
    }, 0);
  }

  function ensureYouTubeButton() {
    if (!isYouTube() || !location.pathname.startsWith("/watch")) return false;
    // YouTube re-renders the button row often. Place our button as a sibling
    // of the row, not inside it, so a re-render cannot remove it.
    const row = document.querySelector("#top-level-buttons-computed");
    const host = row?.parentElement;
    if (!row || !host) return false;

    let button = document.getElementById(BUTTON_ID);
    if (!button) {
      button = document.createElement("button");
      button.id = BUTTON_ID;
      button.type = "button";
      button.textContent = "⬇ Download";
      button.title = "Download with Turbofetch";
      button.style.cssText = [
        "height:36px",
        "margin-left:8px",
        "padding:0 16px",
        "border-radius:18px",
        "border:1px solid rgba(34,211,238,.45)",
        "background:rgba(34,211,238,.12)",
        "color:#7debf9",
        "font:500 14px Roboto,Arial,sans-serif",
        "cursor:pointer",
        "display:inline-flex",
        "align-items:center",
        "gap:6px",
        "white-space:nowrap",
      ].join(";");
      button.addEventListener("click", (event) => {
        event.preventDefault();
        event.stopPropagation();
        openMenu(button);
      });
    }
    if (button.parentElement !== host || button.previousElementSibling !== row) {
      host.insertBefore(button, row.nextSibling);
    }
    return true;
  }

  function ensureFloatingButton(allowYouTube = false) {
    if (isYouTube() && !allowYouTube) {
      document.getElementById(FLOAT_ID)?.remove();
      return;
    }
    const hasVideo = Boolean(document.querySelector("video"));
    if (!hasVideo && !(isYouTube() && allowYouTube)) {
      document.getElementById(FLOAT_ID)?.remove();
      return;
    }
    if (document.getElementById(FLOAT_ID)) return;

    const button = document.createElement("button");
    button.id = FLOAT_ID;
    button.type = "button";
    button.textContent = "⬇ Turbofetch";
    button.title = "Download this video with Turbofetch";
    button.style.cssText = [
      "position:fixed",
      "right:18px",
      "bottom:18px",
      "z-index:2147483000",
      "height:38px",
      "padding:0 14px",
      "border-radius:19px",
      "border:1px solid rgba(34,211,238,.45)",
      "background:rgba(22,25,30,.94)",
      "color:#7debf9",
      "font:600 12px -apple-system,'Segoe UI',sans-serif",
      "cursor:pointer",
      "box-shadow:0 10px 30px rgba(0,0,0,.5)",
      "display:inline-flex",
      "align-items:center",
      "gap:6px",
    ].join(";");
    button.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      openMenu(button);
    });
    document.documentElement.appendChild(button);
  }

  function refresh() {
    const inline = ensureYouTubeButton();
    if (isYouTube()) {
      if (inline) {
        document.getElementById(FLOAT_ID)?.remove();
      } else if (location.pathname.startsWith("/watch")) {
        if (!watchSince) watchSince = Date.now();
        // Never leave the user without a button if the row is slow to render.
        if (Date.now() - watchSince > 3500) ensureFloatingButton(true);
      }
    } else {
      ensureFloatingButton();
    }
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(refresh, 300);
  }

  new MutationObserver(schedule).observe(document.documentElement, {
    childList: true,
    subtree: true,
  });
  addEventListener("yt-navigate-finish", schedule);
  addEventListener("popstate", schedule);
  addEventListener("resize", () => {
    closeMenu();
    schedule();
  });
  setInterval(() => {
    if (location.href === lastUrl) return;
    lastUrl = location.href;
    watchSince = 0;
    closeMenu();
    schedule();
  }, 800);

  // YouTube can drop injected nodes on re-render; re-check at a low rate.
  setInterval(refresh, 2000);

  refresh();
})();
