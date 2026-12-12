/**
 * Turbofetch Capture — MV3 service worker.
 *
 * Entry points:
 *  - automatic: every browser download is offered to Turbofetch, then cancelled
 *    only when the desktop app confirms it started the transfer;
 *  - popup: the toolbar panel sends the current page or a pasted link;
 *  - context menu: sends a link, video or image.
 *
 * The native host forwards the payload over a Unix domain socket or a named
 * pipe. If the app is not running the browser keeps its own download.
 */

const HOST = "app.turbofetch.host";
const MENU_ID = "turbofetch-link";

/** Send one message to the native host and await its reply. */
function sendNative(payload) {
  return new Promise((resolve, reject) => {
    chrome.runtime.sendNativeMessage(HOST, payload, (response) => {
      const error = chrome.runtime.lastError;
      if (error) {
        reject(new Error(error.message));
        return;
      }
      resolve(response ?? { accepted: false, error: "no reply from the native host" });
    });
  });
}

/** Build a Cookie header for a URL. */
async function cookieHeader(url) {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    return cookies.map((cookie) => `${cookie.name}=${cookie.value}`).join("; ");
  } catch {
    return "";
  }
}

/** Send a captured download to Turbofetch. */
async function capture({ url, filename, referrer, quality }) {
  if (!/^(https?|magnet):/i.test(url)) {
    return { accepted: false, error: "Only http, https and magnet links are supported." };
  }
  if (/^magnet:/i.test(url)) {
    // A magnet has no cookies or headers; the app resolves it itself.
    return sendNative({ url, quality: quality || undefined });
  }
  const cookies = await cookieHeader(url);
  return sendNative({
    url,
    filename: filename || undefined,
    referrer: referrer || undefined,
    userAgent: navigator.userAgent,
    cookies: cookies || undefined,
    headers: [],
    quality: quality || undefined,
  });
}

/** Ask the desktop app whether its engine is listening. */
async function ping() {
  return sendNative({ url: "", ping: true });
}

function badge(text, color) {
  chrome.action.setBadgeBackgroundColor({ color });
  chrome.action.setBadgeText({ text });
  setTimeout(() => chrome.action.setBadgeText({ text: "" }), 4000);
}

/** Capture and show the result on the toolbar icon. */
async function captureAndReport(target) {
  try {
    const response = await capture(target);
    const accepted = Boolean(response && response.accepted);
    badge(accepted ? "✓" : "!", accepted ? "#10B981" : "#EF4444");
    return response;
  } catch (error) {
    badge("!", "#EF4444");
    return { accepted: false, error: error.message };
  }
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: MENU_ID,
    title: "Download with Turbofetch",
    contexts: ["link", "video", "audio", "image"],
  });
});

chrome.downloads.onCreated.addListener(async (item) => {
  // Ignore non-network downloads and anything another extension started.
  if (!/^https?:\/\//i.test(item.url) || item.byExtensionId) return;
  const response = await captureAndReport({
    url: item.url,
    filename: item.filename ? item.filename.split(/[\\/]/).pop() : undefined,
    referrer: item.referrer,
  });
  if (response && response.accepted) {
    await chrome.downloads.cancel(item.id).catch(() => undefined);
    await chrome.downloads.erase({ id: item.id }).catch(() => undefined);
  }
});

chrome.contextMenus.onClicked.addListener((info) => {
  if (info.menuItemId !== MENU_ID) return;
  const url = info.linkUrl || info.srcUrl;
  if (!url) return;
  void captureAndReport({ url, referrer: info.pageUrl });
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  (async () => {
    if (message?.type === "ping") {
      try {
        const response = await ping();
        sendResponse({ connected: Boolean(response && response.accepted) });
      } catch (error) {
        sendResponse({ connected: false, error: error.message });
      }
      return;
    }
    if (message?.type === "capture") {
      sendResponse(
        await captureAndReport({
          url: message.url,
          referrer: message.referrer,
          quality: message.quality,
        }),
      );
      return;
    }
    sendResponse({ error: "unknown message" });
  })();
  return true;
});
