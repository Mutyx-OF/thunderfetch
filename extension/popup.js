/**
 * Toolbar popup: one page card, one paste row, and the quality chip.
 *
 * The popup never downloads anything. It sends the link to the desktop app and
 * the app waits for the user to confirm it there.
 */

const dot = document.getElementById("dot");
const statusText = document.getElementById("status");
const notice = document.getElementById("notice");
const pageTitle = document.getElementById("page-title");
const pageUrl = document.getElementById("page-url");
const pageKind = document.getElementById("page-kind");
const sendPage = document.getElementById("send-page");
const linkInput = document.getElementById("link");
const sendLink = document.getElementById("send-link");
const qualitySelect = document.getElementById("quality");

const ICONS = {
  ok: '<path d="m5 13 4 4L19 7"/>',
  bad: '<path d="M12 8v5"/><path d="M12 17h.01"/><circle cx="12" cy="12" r="9"/>',
  warn: '<path d="M12 9v4"/><path d="M12 17h.01"/><path d="M10.3 3.9 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/>',
};

let currentTab = null;
let busy = false;

function icon(name) {
  return `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
}

/** Show one line of feedback, or clear it when `text` is empty. */
function showNotice(text, kind) {
  if (!text) {
    notice.className = "notice";
    notice.textContent = "";
    return;
  }
  notice.className = `notice show ${kind || ""}`;
  notice.innerHTML = `${icon(kind === "ok" ? "ok" : kind === "bad" ? "bad" : "warn")}<span></span>`;
  notice.querySelector("span").textContent = text;
  notice.title = text;
}

function setStatus(connected, detail) {
  dot.className = `dot ${connected ? "on" : "off"}`;
  statusText.textContent = connected ? "Ready" : "Offline";
  if (!connected) {
    showNotice("Turbofetch is not open. Start the app to receive links.", "warn");
    if (detail) notice.title = detail;
  } else if (notice.classList.contains("warn")) {
    showNotice("");
  }
}

function setBusy(value) {
  busy = value;
  sendPage.disabled = value || !isPageLink(currentTab?.url);
  sendLink.disabled = value;
  sendPage.querySelector("svg")?.classList.toggle("spinning", value);
}

function isPageLink(url) {
  return typeof url === "string" && /^(https?|magnet):/i.test(url);
}

function send(message) {
  return new Promise((resolve) => {
    chrome.runtime.sendMessage(message, (response) => {
      if (chrome.runtime.lastError) {
        resolve({ accepted: false, error: chrome.runtime.lastError.message });
        return;
      }
      resolve(response || {});
    });
  });
}

async function refreshStatus() {
  const response = await send({ type: "ping" });
  setStatus(Boolean(response.connected), response.error);
  return Boolean(response.connected);
}

async function capture(url, referrer) {
  if (!url || busy) return;
  setBusy(true);
  showNotice("Sending…", "");
  const response = await send({
    type: "capture",
    url,
    referrer,
    quality: qualitySelect.value,
  });
  setBusy(false);
  if (response.accepted) {
    showNotice("Sent. Confirm it in Turbofetch.", "ok");
  } else {
    showNotice(response.error || "Turbofetch did not accept the link.", "bad");
  }
  await refreshStatus();
}

/** A short tag for the page card: video, torrent or plain page. */
function kindOf(url) {
  if (!url) return "—";
  if (/^magnet:/i.test(url) || /\.torrent(\?|#|$)/i.test(url)) return "Torrent";
  if (/(^|\.)youtube\.com\/watch|(^|\.)youtu\.be\/|vimeo\.com\/\d/i.test(url)) {
    return "Video";
  }
  if (/\.(mp4|webm|mkv|mov|m4a|mp3|flac)(\?|#|$)/i.test(url)) return "Media file";
  return "Page";
}

async function init() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  currentTab = tab || null;
  if (tab) {
    const url = tab.url || "";
    pageTitle.textContent = tab.title || "Untitled page";
    pageTitle.title = tab.title || "";
    pageUrl.textContent = url || "—";
    pageUrl.title = url;
    pageKind.textContent = kindOf(url);
    sendPage.disabled = !isPageLink(url);
  } else {
    pageTitle.textContent = "No page";
    pageUrl.textContent = "—";
  }
  await refreshStatus();
}

sendPage.addEventListener("click", () => {
  if (!currentTab?.url) return;
  void capture(currentTab.url, currentTab.url);
});

sendLink.addEventListener("click", () => {
  const url = linkInput.value.trim();
  if (!url) {
    showNotice("Paste a link first.", "warn");
    linkInput.focus();
    return;
  }
  if (!isPageLink(url)) {
    showNotice("Only http, https and magnet links work.", "bad");
    return;
  }
  void capture(url, currentTab?.url);
});

linkInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    event.preventDefault();
    sendLink.click();
  }
});

// A fresh paste clears the old error so the user is not stuck on red.
linkInput.addEventListener("input", () => {
  if (notice.classList.contains("bad")) showNotice("");
});

void init();
