//! Embedded HTML, CSS and JavaScript page templates.
//!
//! New Tab, the internal `alice:` pages, the blocked page and the find bar
//! are self-contained inline documents injected through WebView2. They live
//! here so `app.rs` keeps the native window, tabs and event flow only. Every
//! template uses no web fonts, no icon library and no third-party request.

use alice_core::SearchEngine;

use super::App;

/// Runs on every document before page scripts. It watches microphone, camera
/// and screen-capture tracks, connected WebRTC peer connections, playing
/// audio or video elements and open WebSockets so the idle governor can keep
/// calls, streams, music and chat apps alive in the background. Three locked
/// counters answer the native probe: `__aliceCaptureActive` (tracks and
/// calls), `__aliceMediaPlaying` (audio/video) and `__aliceLiveSockets`
/// (open WebSockets for the moderate chat idle).
pub(super) const MEDIA_GUARD_SCRIPT: &str = r#"
(() => {
  // The probe is a non-configurable own property, so page scripts cannot
  // replace it with a function that always returns a positive count.
  try {
    const existing = Object.getOwnPropertyDescriptor(window, '__aliceCaptureActive');
    const existingMedia = Object.getOwnPropertyDescriptor(window, '__aliceMediaPlaying');
    if (existing && existing.configurable === false && typeof existing.value === 'function' &&
        existingMedia && existingMedia.configurable === false && typeof existingMedia.value === 'function') return;
  } catch (_) {}
  const apply = Reflect.apply;
  const tracks = [];
  const peers = [];
  const sockets = [];
  const trackProto = window.MediaStreamTrack && window.MediaStreamTrack.prototype;
  let readyGet = null;
  let streamTracks = null;
  try {
    const desc = trackProto && Object.getOwnPropertyDescriptor(trackProto, 'readyState');
    if (desc && typeof desc.get === 'function') readyGet = desc.get;
  } catch (_) {}
  try {
    const proto = window.MediaStream && window.MediaStream.prototype;
    if (proto && typeof proto.getTracks === 'function') streamTracks = proto.getTracks;
  } catch (_) {}
  const isLive = (track) => {
    try {
      const state = readyGet ? apply(readyGet, track, []) : track.readyState;
      return state === 'live';
    } catch (_) {
      return false;
    }
  };
  const refreshTracks = () => {
    let live = 0;
    let write = 0;
    for (let i = 0; i < tracks.length; i += 1) {
      const track = tracks[i];
      if (isLive(track)) {
        tracks[write] = track;
        write += 1;
        live += 1;
      }
    }
    tracks.length = write;
    return live;
  };
  // A peer connection with a live media track is a call or a stream, even
  // when the page holds no local microphone track (listening, watching).
  const peerActive = (pc) => {
    try {
      const state = pc.connectionState;
      const ice = pc.iceConnectionState;
      const connected = state === 'connected' || state === 'connecting' ||
        (state === 'new' && (ice === 'connected' || ice === 'checking')) ||
        (state === undefined && (ice === 'connected' || ice === 'completed' || ice === 'checking'));
      if (!connected) return false;
      const listHasTrack = (list) => {
        if (!list) return false;
        for (let i = 0; i < list.length; i += 1) {
          const track = list[i] && list[i].track;
          if (track && isLive(track)) return true;
        }
        return false;
      };
      return listHasTrack(pc.getReceivers && pc.getReceivers()) ||
        listHasTrack(pc.getSenders && pc.getSenders());
    } catch (_) {
      return false;
    }
  };
  const refreshPeers = () => {
    let live = 0;
    let write = 0;
    for (let i = 0; i < peers.length; i += 1) {
      const pc = peers[i];
      let state = '';
      try { state = pc.connectionState; } catch (_) {}
      if (state === 'closed' || state === 'failed') continue;
      peers[write] = pc;
      write += 1;
      if (peerActive(pc)) live += 1;
    }
    peers.length = write;
    return live;
  };
  // Playing audio or video elements hold the session even when they are
  // muted or use a MediaStream, where the engine audio flag stays false.
  // Looping muted decoration does not count, and the native side ignores this
  // count for tabs that are not active, so hidden tabs can still rest.
  const playingMedia = () => {
    let playing = 0;
    try {
      const nodes = document.querySelectorAll('video,audio');
      const limit = nodes.length < 32 ? nodes.length : 32;
      for (let i = 0; i < limit; i += 1) {
        const el = nodes[i];
        if (!el.paused && !el.ended && !el.loop && el.readyState >= 2) playing += 1;
      }
    } catch (_) {}
    return playing;
  };
  // An open WebSocket means a chat or live app. The native side keeps the
  // session in moderate idle instead of full rest, so the app never drops.
  const liveSockets = () => {
    let live = 0;
    let write = 0;
    for (let i = 0; i < sockets.length; i += 1) {
      const ws = sockets[i];
      let state = 3;
      try { state = ws.readyState; } catch (_) {}
      if (state === 3) continue;
      sockets[write] = ws;
      write += 1;
      if (state === 1) live += 1;
    }
    sockets.length = write;
    return live;
  };
  const probe = () => refreshTracks() + refreshPeers();
  const probeMedia = () => playingMedia();
  const lock = (name, fn) => {
    try {
      apply(Object.defineProperty, Object, [window, name, {
        value: fn, writable: false, enumerable: false, configurable: false
      }]);
    } catch (_) {
      try { window[name] = fn; } catch (_) {}
    }
  };
  lock('__aliceCaptureActive', probe);
  lock('__aliceMediaPlaying', probeMedia);
  lock('__aliceLiveSockets', liveSockets);
  const watch = (stream) => {
    try {
      const list = streamTracks ? apply(streamTracks, stream, []) : stream.getTracks();
      for (let i = 0; i < list.length; i += 1) {
        const track = list[i];
        let known = false;
        for (let j = 0; j < tracks.length; j += 1) {
          if (tracks[j] === track) { known = true; break; }
        }
        if (!known) tracks[tracks.length] = track;
      }
    } catch (_) {}
    return stream;
  };
  const devices = navigator.mediaDevices;
  const proto = window.MediaDevices && window.MediaDevices.prototype;
  if (devices || proto) {
    for (const name of ['getUserMedia', 'getDisplayMedia']) {
      const holder = proto && typeof proto[name] === 'function' ? proto : devices;
      if (!holder || typeof holder[name] !== 'function') continue;
      const original = holder[name];
      const wrapped = function (...args) {
        const result = apply(original, this, args);
        if (result && typeof result.then === 'function') {
          return result.then((stream) => watch(stream));
        }
        return result;
      };
      try {
        Object.defineProperty(holder, name, {
          value: wrapped, writable: true, enumerable: false, configurable: true
        });
      } catch (_) {
        try { holder[name] = wrapped; } catch (_) {}
      }
    }
  }
  for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection']) {
    const Original = window[name];
    if (typeof Original !== 'function') continue;
    const Wrapped = function (...args) {
      // Built-in constructors throw when called as plain functions, so build
      // the real connection with Reflect.construct and return it.
      const pc = Reflect.construct(Original, args, Original);
      try { peers[peers.length] = pc; } catch (_) {}
      return pc;
    };
    try { Wrapped.prototype = Original.prototype; } catch (_) {}
    try { Object.setPrototypeOf(Wrapped, Original); } catch (_) {}
    try {
      Object.defineProperty(window, name, {
        value: Wrapped, writable: true, enumerable: false, configurable: true
      });
    } catch (_) {
      try { window[name] = Wrapped; } catch (_) {}
    }
  }
  // Right click goes to the host, which draws Alice's rounded menu. Bubble
  // phase and defaultPrevented check keep web apps with their own menus intact.
  const ctxSel = () => {
    let text = '';
    try {
      const el = document.activeElement;
      if (el && (el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && typeof el.selectionStart === 'number'))) {
        text = String(el.value).slice(el.selectionStart || 0, el.selectionEnd || 0);
      } else if (window.getSelection) {
        text = String(window.getSelection());
      }
    } catch (_) {}
    return text.slice(0, 8192);
  };
  const ctxEditable = (target) => {
    try {
      if (target && target.isContentEditable) return true;
      const el = document.activeElement;
      if (!el) return false;
      if (el.tagName === 'TEXTAREA') return !el.readOnly && !el.disabled;
      if (el.tagName === 'INPUT') {
        const type = String(el.type || 'text').toLowerCase();
        return !el.readOnly && !el.disabled &&
          ['text', 'search', 'url', 'tel', 'password', 'email', 'number'].indexOf(type) >= 0;
      }
      return false;
    } catch (_) { return false; }
  };
  const ctxPath = (event) => {
    try {
      if (typeof event.composedPath === 'function') {
        const path = event.composedPath();
        if (path && path.length) return path;
      }
    } catch (_) {}
    return [event.target];
  };
  const ctxLink = (event) => {
    try {
      const path = ctxPath(event);
      for (let i = 0; i < path.length; i++) {
        const node = path[i];
        if (node && node.tagName === 'A' && node.href) return String(node.href);
        if (node && node.closest) {
          const a = node.closest('a[href]');
          if (a) return String(a.href);
        }
      }
      return '';
    } catch (_) { return ''; }
  };
  const ctxImage = (event) => {
    try {
      const path = ctxPath(event);
      for (let i = 0; i < path.length; i++) {
        const node = path[i];
        if (!node || node.nodeType !== 1) continue;
        if (node.tagName === 'IMG' || (node.tagName === 'INPUT' && node.type === 'image')) {
          const src = node.currentSrc || node.src;
          if (src) return String(src);
        }
        if (node.tagName.toLowerCase() === 'image') {
          const href = node.href && node.href.baseVal ? node.href.baseVal :
            (node.getAttribute('href') || node.getAttribute('xlink:href') || '');
          if (href) return String(href);
        }
        if (node.closest) {
          const img = node.closest('img[src],input[type=image][src]');
          if (img) return String(img.currentSrc || img.src);
        }
      }
      // CSS background images (picture cards, thumbnails, hero art) up to the
      // page root, where a gradient or pattern is decoration rather than an
      // image the user pointed at.
      for (let i = 0; i < path.length; i++) {
        const node = path[i];
        if (!node || node.nodeType !== 1) continue;
        const tag = node.tagName;
        if (tag === 'BODY' || tag === 'HTML') break;
        const bg = getComputedStyle(node).backgroundImage;
        if (!bg || bg === 'none') continue;
        const match = /url\((['"]?)(.*?)\1\)/.exec(bg);
        if (match && match[2]) return match[2];
      }
      return '';
    } catch (_) { return ''; }
  };
  window.addEventListener('contextmenu', (event) => {
    if (event.defaultPrevented || !event.isTrusted) return;
    try {
      event.preventDefault();
      const target = event.target;
      const payload = 'alice-ctx|' + encodeURIComponent(ctxSel().slice(0, 8192)) + '|' +
        encodeURIComponent(ctxLink(event)) + '|' + encodeURIComponent(ctxImage(event)) + '|' +
        (ctxEditable(target) ? '1' : '0');
      window.chrome.webview.postMessage(payload);
    } catch (_) {}
  }, false);
  const ctxChanged = (el) => {
    try { el.dispatchEvent(new Event('input', { bubbles: true })); } catch (_) {}
  };
  try {
    Object.defineProperty(window, '__aliceCtxMenu', {
      value: (cmd, value) => {
        try {
          const el = document.activeElement;
          const field = el && (el.tagName === 'TEXTAREA' ||
            (el.tagName === 'INPUT' && typeof el.selectionStart === 'number'));
          if (cmd === 'cut' || cmd === 'insert') {
            if (field && !el.readOnly && !el.disabled) {
              const start = el.selectionStart || 0;
              const end = el.selectionEnd || 0;
              el.setRangeText(cmd === 'cut' ? '' : String(value || ''), start, end, 'end');
              ctxChanged(el);
              return;
            }
            if (cmd === 'insert' && el && el.isContentEditable) {
              document.execCommand('insertText', false, String(value || ''));
            } else if (cmd === 'cut') {
              document.execCommand('delete');
            }
            return;
          }
          if (cmd === 'selectAll') {
            if (field) { el.select(); } else { document.execCommand('selectAll'); }
          }
        } catch (_) {}
      },
      writable: false, enumerable: false, configurable: false
    });
  } catch (_) {
    try { window.__aliceCtxMenu = () => {}; } catch (_) {}
  }
  // Track WebSocket instances so the idle governor sees chat apps.
  const NativeSocket = window.WebSocket;
  if (typeof NativeSocket === 'function') {
    const WrappedSocket = function (...args) {
      const ws = Reflect.construct(NativeSocket, args, NativeSocket);
      try { sockets[sockets.length] = ws; } catch (_) {}
      return ws;
    };
    try { WrappedSocket.prototype = NativeSocket.prototype; } catch (_) {}
    try { Object.setPrototypeOf(WrappedSocket, NativeSocket); } catch (_) {}
    try {
      Object.defineProperty(window, 'WebSocket', {
        value: WrappedSocket, writable: true, enumerable: false, configurable: true
      });
    } catch (_) {
      try { window.WebSocket = WrappedSocket; } catch (_) {}
    }
  }
})();
"#;

/// Runs on every page before the page scripts while **Block ads** is on: it
/// removes YouTube ad breaks from player responses, blocks script popups and
/// defuses anti-adblock walls.
pub(super) const YOUTUBE_AD_SCRIPT: &str = include_str!("../../assets/youtube-ads.js");

/// Alice's theme for ATK HUB (hub.atk.pro): dark surfaces, accent color, thin
/// type and rounded controls, applied before first paint. Other hosts are
/// untouched.
pub(super) const SITE_THEME_SCRIPT: &str = r#"
(() => {
  const host = location.hostname;
  if (!/(^|\.)atk\.pro$/i.test(host)) return;
  const CSS = `
html,html.dark{color-scheme:dark!important;--base-color:244,245,248!important;--base-background-color:255,255,255!important;--color-background-basic:#0f1014!important;--color-background:#0f1014!important;--color-background-modal:#15161b!important;--color-background-modal-content:rgba(255,255,255,.05)!important;--color-background-keyboard:#121317!important;--color-background-macro-panel:#15161b!important;--color-background-driver-restart-shell:#15161b!important;--color-background-driver-restart-lead:#1a1c22!important;--color-brand-primary-2:#7c8cff!important;--emphasize-rgb:124,140,255!important;--el-color-primary:#7c8cff!important;--el-color-primary-light-3:#96a3ff!important;--el-color-primary-light-5:#aeb8ff!important;--el-color-primary-light-7:#c6cdff!important;--el-color-primary-light-8:#d5daff!important;--el-color-primary-light-9:#1f2340!important;--el-color-primary-dark-2:#6675e6!important;--el-bg-color:#15161b!important;--el-bg-color-page:#0f1014!important;--el-bg-color-overlay:#1a1c22!important;--el-fill-color-blank:#15161b!important;--el-fill-color:#1c1e24!important;--el-fill-color-light:#20222a!important;--el-fill-color-lighter:#24262f!important;--el-fill-color-dark:#121317!important;--el-text-color-primary:#f4f5f8!important;--el-text-color-regular:#c8cdda!important;--el-text-color-secondary:#a4a8b6!important;--el-text-color-placeholder:#6c7080!important;--el-border-color:#2a2d36!important;--el-border-color-light:#23252c!important;--el-border-color-lighter:#1f2128!important;--el-border-color-extra-light:#1a1c22!important;--el-border-radius-base:14px!important;--el-border-radius-small:10px!important;--el-border-radius-round:999px!important;--el-font-family:'Segoe UI Variable Text','Segoe UI',system-ui!important}
*,*::before,*::after{font-weight:100!important;font-synthesis:none!important}
html,body{background:#0f1014!important;color:#f4f5f8!important;font-family:'Segoe UI Variable Text','Segoe UI',system-ui!important}
button,input,select,textarea{font-family:inherit!important}
button,.el-button,[role="button"],.el-tag,.el-switch__core{border-radius:999px!important}
input,select,textarea,.el-input__wrapper,.el-select__wrapper,.el-textarea__inner,.el-input-number,.el-card,.el-dialog,.el-message-box,.el-popover.el-popper,.el-dropdown-menu,.el-select-dropdown,.el-picker-panel,.el-alert,.el-message,.el-notification,.el-drawer{border-radius:14px!important}
.el-dialog,.el-message-box,.el-drawer{border:1px solid #23252c!important;background:#15161b!important;box-shadow:0 24px 64px -24px rgba(0,0,0,.85)!important}
.el-card{background:#15161b!important;border:1px solid #23252c!important}
.el-overlay{background:rgba(8,9,12,.78)!important}
.el-button--primary{background:#7c8cff!important;border-color:#7c8cff!important;color:#0d0e13!important}
::-webkit-scrollbar{width:10px;height:10px}::-webkit-scrollbar-thumb{background:rgba(255,255,255,.16);border-radius:999px;border:3px solid transparent;background-clip:content-box}::-webkit-scrollbar-track{background:transparent}
@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
`;
  const apply = () => {
    if (document.getElementById('alice-theme')) return true;
    const root = document.documentElement;
    if (!root) return false;
    try {
      const style = document.createElement('style');
      style.id = 'alice-theme';
      style.textContent = CSS;
      root.appendChild(style);
      return true;
    } catch (e) {
      return false;
    }
  };
  if (apply()) return;
  try {
    const mo = new MutationObserver(() => { if (apply()) mo.disconnect(); });
    mo.observe(document, { childList: true, subtree: true });
  } catch (e) {}
})();
"#;

/// AniWorld (and its mirror): makes Kinomodus (the cinema/expand button and
/// the T key) open a real fullscreen player. The toggle puts the player frame
/// into HTML fullscreen so Alice's EVENT_FULLSCREEN makes the window
/// borderless; leaving fullscreen turns the cinema layout off again. A stored
/// cinema layout from before is cleared so the page starts normal.
pub(super) const SITE_PLAYER_SCRIPT: &str = r#"
(() => {
  if (typeof window === 'undefined' || typeof document === 'undefined') return;
  try {
    if (window.top !== window) return;
    const host = location.hostname;
    if (!/(^|\.)(aniworld\.to|aniworld\.bbflix\.stream)$/i.test(host)) return;
    const doc = document;
    const CINEMA = 'episode-cinema';
    const cinema = () => !!doc.documentElement && doc.documentElement.classList.contains(CINEMA);
    const fullscreenEl = () => doc.fullscreenElement || null;
    let promoted = false;
    let pending = false;
    const leaveCinema = () => {
      if (doc.documentElement) doc.documentElement.classList.remove(CINEMA);
      try { localStorage.removeItem('episodeCinema'); } catch (e) {}
      const btn = doc.getElementById('cinema-toggle');
      if (btn) btn.setAttribute('aria-pressed', 'false');
    };
    const exit = () => {
      try {
        const done = doc.exitFullscreen && doc.exitFullscreen();
        if (done && done.catch) done.catch(() => {});
      } catch (e) {}
    };
    const promote = () => {
      if (promoted || pending) return;
      const el = doc.getElementById('player-iframe');
      if (!el) return;
      const current = fullscreenEl();
      if (current) {
        if (current === el) promoted = true;
        return;
      }
      const activation = navigator.userActivation;
      if (activation && !activation.isActive) return;
      pending = true;
      try {
        const done = el.requestFullscreen ? el.requestFullscreen({ navigationUI: 'hide' }) : null;
        if (done && done.then) {
          done.then(() => {
            if (!pending) return;
            pending = false;
            if (fullscreenEl() === el) promoted = true;
          }).catch(() => { pending = false; });
        } else {
          pending = false;
        }
      } catch (e) {
        pending = false;
      }
    };
    const onFullscreen = () => {
      if (fullscreenEl()) {
        if (pending) {
          pending = false;
          promoted = true;
        }
        return;
      }
      pending = false;
      if (promoted) {
        promoted = false;
        if (cinema()) leaveCinema();
      }
    };
    doc.addEventListener('fullscreenchange', onFullscreen);
    const watch = () => {
      const root = doc.documentElement;
      if (!root) return;
      if (cinema()) leaveCinema();
      try {
        new MutationObserver(() => {
          if (cinema()) {
            promote();
          } else if (promoted) {
            promoted = false;
            exit();
          }
        }).observe(root, { attributes: true, attributeFilter: ['class'] });
      } catch (e) {}
    };
    if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', watch, { once: true });
    else watch();
  } catch (e) {}
})();
"#;

/// Always-on document script: the media guard that feeds the idle governor,
/// plus Alice's site themes, plus the AniWorld cinema fullscreen helper.
/// Built once and shared by every tab.
pub(super) fn page_guard_script() -> &'static str {
    static COMBINED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    COMBINED.get_or_init(|| {
        format!(
            "{}\n{}\n{}",
            MEDIA_GUARD_SCRIPT, SITE_THEME_SCRIPT, SITE_PLAYER_SCRIPT
        )
    })
}

const ALICE_MARK: &str = r#"<svg viewBox="4 6 22 22" aria-hidden="true"><path d="M6 25c1.4-9.4 6.4-15 11.4-15 3.4 0 5.4 2.3 5.4 5.6 0 4.8-3.9 9-8.8 9" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/><circle cx="22.6" cy="9.2" r="1.8" fill="currentColor"/></svg>"#;

pub(super) const FIND_SCRIPT: &str = r#"
(() => {
  const existing = window.__aliceFind;
  if (existing) { existing.open(); return; }
  const host = document.createElement('div');
  host.id = 'alice-find-root';
  host.style.cssText = 'position:fixed;top:14px;right:18px;z-index:2147483647;display:block';
  const shadow = host.attachShadow({ mode: 'closed' });
  const css = `
    :host{all:initial;color-scheme:dark}
    .bar{display:flex;align-items:center;gap:5px;padding:6px 6px 6px 10px;border-radius:16px;color-scheme:dark;
      background:rgba(20,21,27,.95);border:1px solid rgba(255,255,255,.13);color:#f4f4f7;
      box-shadow:0 18px 46px -20px rgba(0,0,0,.82),inset 0 1px 0 rgba(255,255,255,.08);
      font:100 13px 'Segoe UI',system-ui,sans-serif;font-synthesis:none;backdrop-filter:blur(18px) saturate(150%);
      -webkit-backdrop-filter:blur(18px) saturate(150%);max-width:calc(100vw - 36px)}
    .mk{width:17px;height:17px;flex:none;color:#9aa4ff}
    input{width:220px;min-width:90px;background:rgba(255,255,255,.06);border:1px solid transparent;
      border-radius:999px;color:inherit;font:inherit;padding:6px 12px;outline:none}
    input::placeholder{color:#a2a6b4}
    input:focus{border-color:rgba(154,164,255,.65);background:rgba(255,255,255,.09)}
    .count{min-width:42px;text-align:center;color:#c2c5d0;font-variant-numeric:tabular-nums;font-size:11px;font-weight:100}
    button{border:0;width:26px;height:26px;border-radius:50%;background:transparent;color:#c2c5d0;
      cursor:pointer;display:grid;place-items:center;padding:0}
    button svg{width:15px;height:15px;display:block}
    button:hover{background:rgba(255,255,255,.12);color:#fff}
    button:focus-visible{outline:2px solid #9aa4ff;outline-offset:1px}
    ::selection{background:rgba(111,124,255,.45)}
    @media (max-width:560px){input{width:120px}.bar{gap:4px;padding-left:9px}}
    @media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
  `;
  try {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    shadow.adoptedStyleSheets = [sheet];
  } catch (_) {
    const style = document.createElement('style');
    style.textContent = css;
    shadow.appendChild(style);
  }
  const bar = document.createElement('div');
  bar.className = 'bar';
  bar.setAttribute('role', 'search');
  bar.setAttribute('aria-label', 'Find in page');
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('class', 'mk');
  svg.setAttribute('viewBox', '4 6 22 22');
  svg.setAttribute('aria-hidden', 'true');
  const arc = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  arc.setAttribute('d', 'M6 25c1.4-9.4 6.4-15 11.4-15 3.4 0 5.4 2.3 5.4 5.6 0 4.8-3.9 9-8.8 9');
  arc.setAttribute('fill', 'none');
  arc.setAttribute('stroke', 'currentColor');
  arc.setAttribute('stroke-width', '1.8');
  arc.setAttribute('stroke-linecap', 'round');
  const dot = document.createElementNS('http://www.w3.org/2000/svg', 'circle');
  dot.setAttribute('cx', '22.6');
  dot.setAttribute('cy', '9.2');
  dot.setAttribute('r', '1.9');
  dot.setAttribute('fill', 'currentColor');
  svg.append(arc, dot);
  const input = document.createElement('input');
  input.id = 'alice-find-input';
  input.type = 'text';
  input.placeholder = 'Find in page';
  input.spellcheck = false;
  input.setAttribute('autocomplete', 'off');
  input.setAttribute('aria-label', 'Find in page');
  const count = document.createElement('span');
  count.id = 'alice-find-count';
  count.className = 'count';
  count.setAttribute('aria-live', 'polite');
  count.textContent = '0/0';
  function makeButton(id, path, label) {
    const button = document.createElement('button');
    button.id = id;
    button.type = 'button';
    button.title = label;
    button.setAttribute('aria-label', label);
    const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    icon.setAttribute('viewBox', '0 0 24 24');
    icon.setAttribute('aria-hidden', 'true');
    const stroke = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    stroke.setAttribute('d', path);
    stroke.setAttribute('fill', 'none');
    stroke.setAttribute('stroke', 'currentColor');
    stroke.setAttribute('stroke-width', '1.9');
    stroke.setAttribute('stroke-linecap', 'round');
    stroke.setAttribute('stroke-linejoin', 'round');
    icon.appendChild(stroke);
    button.appendChild(icon);
    return button;
  }
  const previous = makeButton('alice-find-prev', 'M6 14.5l6-6 6 6', 'Previous match');
  const next = makeButton('alice-find-next', 'M6 9.5l6 6 6-6', 'Next match');
  const closeButton = makeButton('alice-find-close', 'M7 7l10 10M17 7L7 17', 'Close find');
  bar.append(svg, input, count, previous, next, closeButton);
  shadow.appendChild(bar);
  const skip = 'script,style,noscript,textarea,select,option,[contenteditable="true"],[data-alice-find]';
  let marks = [];
  let active = -1;
  let query = '';

  function clearHighlights() {
    for (const mark of marks) {
      const parent = mark.parentNode;
      if (!parent) continue;
      parent.replaceChild(document.createTextNode(mark.textContent || ''), mark);
      if (parent.normalize) parent.normalize();
    }
    marks = [];
    active = -1;
  }

  function setActive(index) {
    if (!marks.length) {
      count.textContent = '0/0';
      return;
    }
    active = (index + marks.length) % marks.length;
    marks.forEach((mark, at) => {
      const current = at === active;
      mark.classList.toggle('current', current);
      mark.style.background = current ? '#6f7cff' : 'rgba(111,124,255,.34)';
      mark.style.color = current ? '#101116' : 'inherit';
      mark.style.boxShadow = current ? '0 0 0 1px rgba(255,255,255,.18)' : 'none';
    });
    const mark = marks[active];
    try { mark.scrollIntoView({ block: 'center', inline: 'nearest' }); } catch (_) {}
    count.textContent = (active + 1) + '/' + marks.length;
  }

  function step(delta) {
    if (marks.length) setActive(active + delta);
  }

  function search() {
    clearHighlights();
    query = input.value.trim();
    if (!query) {
      count.textContent = '0/0';
      return;
    }
    const needle = query.toLocaleLowerCase();
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        if (!node.nodeValue || !node.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
        const parent = node.parentElement;
        if (!parent || parent.closest(skip)) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      }
    });
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    for (const node of nodes) {
      const value = node.nodeValue;
      const hay = value.toLocaleLowerCase();
      const positions = [];
      let at = 0;
      while (at <= hay.length) {
        const found = hay.indexOf(needle, at);
        if (found < 0) break;
        positions.push(found);
        at = found + Math.max(needle.length, 1);
      }
      if (!positions.length) continue;
      const fragment = document.createDocumentFragment();
      let last = 0;
      for (const position of positions) {
        if (position > last) fragment.appendChild(document.createTextNode(value.slice(last, position)));
        const mark = document.createElement('mark');
        mark.className = 'alice-hit';
        mark.style.cssText = 'background:rgba(111,124,255,.34);color:inherit;border-radius:6px;padding:0 2px;box-decoration-break:clone';
        mark.textContent = value.slice(position, position + query.length);
        fragment.appendChild(mark);
        marks.push(mark);
        last = position + query.length;
      }
      if (last < value.length) fragment.appendChild(document.createTextNode(value.slice(last)));
      node.parentNode.replaceChild(fragment, node);
    }
    if (marks.length) setActive(0); else count.textContent = '0/0';
  }

  function open() {
    if (!host.isConnected) document.documentElement.appendChild(host);
    input.focus();
    input.select();
  }

  function close() {
    clearHighlights();
    host.remove();
    input.value = '';
    count.textContent = '0/0';
  }

  input.addEventListener('input', search);
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') { event.preventDefault(); close(); }
    else if (event.key === 'Enter') { event.preventDefault(); step(event.shiftKey ? -1 : 1); }
  });
  previous.addEventListener('click', () => step(-1));
  next.addEventListener('click', () => step(1));
  closeButton.addEventListener('click', close);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && host.isConnected) {
      event.preventDefault();
      close();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      open();
    }
  }, true);
  // The find bar is one closed shadow root, so the runtime check drives the
  // same functions the buttons and key handlers use rather than poking at DOM.
  window.__aliceFind = {
    open,
    close,
    type(value) {
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    },
    next() { step(1); },
    previous() { step(-1); },
    state() {
      return {
        open: host.isConnected,
        count: marks.length,
        active,
        query: input.value,
        highlights: document.querySelectorAll('mark.alice-hit').length
      };
    }
  };
  open();
})();
"#;

const NEW_TAB_TEMPLATE: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="color-scheme" content="dark"><meta name="viewport" content="width=device-width,initial-scale=1"><title>New Tab</title><style>
html{color-scheme:dark}html,body{height:100%;margin:0}body{background:radial-gradient(680px 440px at 50% -12%,#1e253c 0,#15171d 56%,#101116 100%);color:#f4f5f8;font-family:'Segoe UI Variable Text','Segoe UI',system-ui;font-weight:100;font-synthesis:none;display:grid;place-items:center;min-height:100vh}
main{width:min(420px,88vw);text-align:center;padding:12px 0 4px}.brand{display:flex;align-items:center;justify-content:center;gap:9px;margin-bottom:18px}.logo{display:grid;place-items:center;width:30px;height:30px;color:#aab3ff;filter:drop-shadow(0 0 14px rgba(111,124,255,.4))}.logo svg{display:block;width:100%;height:100%}
.wordmark{font-size:18px;font-weight:100;letter-spacing:.06em;color:#f4f5f8;white-space:nowrap}
form{display:flex;align-items:center;gap:6px;box-sizing:border-box;height:46px;background:rgba(26,28,36,.94);border:1px solid rgba(255,255,255,.09);border-radius:999px;padding:4px 4px 4px 14px;box-shadow:0 20px 48px -24px rgba(0,0,0,.9),inset 0 1px 0 rgba(255,255,255,.05);transition:border-color .18s,box-shadow .18s}
form:focus-within{border-color:rgba(154,164,255,.6);box-shadow:0 22px 52px -24px rgba(0,0,0,.92),0 0 0 3px rgba(124,140,255,.12),inset 0 1px 0 rgba(255,255,255,.06)}
.qmark{width:17px;height:17px;flex:none;color:#8f94a5;display:grid;place-items:center}.qmark svg{display:block;width:17px;height:17px}
input{flex:1;min-width:0;height:36px;background:transparent;border:0;outline:0;color:#f4f5f8;font:100 14px/20px 'Segoe UI',system-ui;padding:0;margin:0;caret-color:#aab3ff}input:focus,input:focus-visible{outline:0}input::placeholder{color:#9aa0b0;line-height:20px}::selection{background:rgba(124,140,255,.42)}
button{display:inline-flex;align-items:center;justify-content:center;height:36px;background:#7c8cff;color:#0d0e13;border:0;border-radius:999px;padding:0 16px;font:100 13px/1 'Segoe UI',system-ui;cursor:pointer;box-shadow:inset 0 1px 0 rgba(255,255,255,.2);transition:filter .16s,transform .16s}button:hover{filter:brightness(1.08)}button:active{transform:scale(.98)}
button:focus-visible{outline:2px solid #b8c0ff;outline-offset:2px}@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
</style></head><body><main><div class="brand"><span class="logo">{{MARK}}</span><span class="wordmark">Alice</span></div>
<form id="f" action="{{ACTION}}" method="get"><span class="qmark" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5L21 21"/></svg></span><input id="q" name="{{QUERY_KEY}}" autocomplete="off" spellcheck="false" placeholder="Search or enter address" aria-label="Search or enter address"><button type="submit">Search</button></form></main>
<script>
(function(){
  var form=document.getElementById('f'),input=document.getElementById('q');
  var bangs={{BANGS}},action={{ACTION_JS}},key={{KEY_JS}};
  function enc(v){return encodeURIComponent(v).replace(/%20/g,'+');}
  function go(url){location.href=url;}
  input.addEventListener('keydown',function(e){if(e.key==='Escape')input.value='';});
  form.addEventListener('submit',function(e){
    var text=input.value.trim();
    if(!text){e.preventDefault();return;}
    if(text.charAt(0)==='!'){
      var parts=text.slice(1).split(/\s+/),tag=parts.shift().toLowerCase(),bang=bangs[tag];
      if(bang){e.preventDefault();var q=parts.join(' ');go(q?'https://'+bang[0]+bang[1]+'?'+bang[2]+'='+enc(q)+bang[3]:'https://'+bang[0]+'/');return;}
    }
    if(/^https?:\/\//i.test(text)){e.preventDefault();go(text);return;}
    if(/^(localhost|127\.\d+\.\d+\.\d+)(:\d+)?([\/?#]|$)/i.test(text)){e.preventDefault();go('http://'+text);return;}
    if(!/\s/.test(text)&&/^[^\s\/]+\.[a-z]{2,}([\/?#:]|$)/i.test(text)){e.preventDefault();go('https://'+text);return;}
  });
})();
</script></body></html>"#;

fn js_bangs() -> String {
    let mut out = String::from("{");
    for (index, bang) in alice_core::BANGS.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{}:[{},{},{},{}]",
            js_string(bang.tag),
            js_string(bang.host),
            js_string(bang.path),
            js_string(bang.query_key),
            js_string(bang.suffix)
        ));
    }
    out.push('}');
    out
}

pub(super) fn new_tab_html(engine: &SearchEngine) -> String {
    let bangs = js_bangs();
    let action = engine.action();
    NEW_TAB_TEMPLATE
        .replace("{{MARK}}", ALICE_MARK)
        .replace("{{ACTION}}", &escape_html(&action))
        .replace("{{QUERY_KEY}}", &escape_html(engine.query_key))
        .replace("{{BANGS}}", &bangs)
        .replace("{{ACTION_JS}}", &js_string(&action))
        .replace("{{KEY_JS}}", &js_string(engine.query_key))
}

/// Quote a string for a JavaScript literal. `<` is escaped so an injected
/// stylesheet can never close a script context.
pub(super) fn js_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '<' => out.push_str("\\u003c"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub(super) fn cosmetic_script(css: &str) -> String {
    format!(
        "(()=>{{const s=document.createElement('style');s.textContent={};document.documentElement.appendChild(s);}})()",
        js_string(css)
    )
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn blocked_html(host: &str) -> String {
    let host = escape_html(host);
    let body = format!(
        "<div class=\"empty\"><span class=\"host\">{host}</span> is blocked.</div>"
    );
    page_shell("Blocked", &body)
}

fn toggle_row(label: &str, key: &str, on: bool) -> String {
    format!(
        "<a class=\"row\" href=\"alice:settings?toggle={}\"><span class=\"label\">{}</span><span class=\"switch{}\"><i></i></span></a>",
        key,
        escape_html(label),
        if on { " on" } else { "" },
    )
}

fn page_shell(title: &str, body: &str) -> String {
    let mark = ALICE_MARK;
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"dark\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title}</title>\
         <style>html{{color-scheme:dark}}html,body{{margin:0;background:radial-gradient(820px 520px at 16% -16%,#1f2740 0,#15161b 54%,#111217 100%);color:#f4f5f8;font-family:'Segoe UI Variable Text','Segoe UI',system-ui;font-weight:100;font-synthesis:none;min-height:100%}}\
         main{{max-width:760px;margin:0 auto;padding:30px 24px 48px}}.brand{{display:flex;align-items:center;gap:10px;margin-bottom:20px;color:#9aa4ff}}.brand>span{{display:inline-flex}}.brand svg{{width:26px;height:26px;filter:drop-shadow(0 0 12px rgba(111,124,255,.38))}}.brand .name{{font-size:15px;font-weight:100;letter-spacing:.06em;color:#f4f5f8;white-space:nowrap}}\
         h1{{font-size:27px;font-weight:100;letter-spacing:-.02em;margin:0 0 18px}}h2{{font-size:12px;font-weight:100;letter-spacing:.04em;color:#9aa0b0;margin:20px 0 8px}}::-webkit-scrollbar{{width:10px;height:10px}}::-webkit-scrollbar-thumb{{background:rgba(255,255,255,.16);border-radius:999px;border:3px solid transparent;background-clip:content-box}}::-webkit-scrollbar-track{{background:transparent}}\
         a{{color:#aeb6ff;text-decoration:none}}a:hover{{color:#fff;text-decoration:underline;text-underline-offset:3px}}\
         ul{{list-style:none;padding:0;margin:0;display:flex;flex-direction:column;gap:8px}}li{{background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07);border-radius:18px;padding:11px 14px;transition:background .2s,border-color .2s}}li:hover{{background:rgba(255,255,255,.055);border-color:rgba(154,164,255,.22)}}\
         li a{{font-size:14px}}li .u{{display:block;color:#9aa0b0;font-size:12px;margin-top:4px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}li.dl-row{{padding:12px 14px}}li .dl-name{{display:block;font-size:14px;font-weight:100;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}li .dl-state{{display:inline-block;margin-left:8px;font-size:11px;letter-spacing:.04em;border-radius:999px;padding:2px 9px;border:1px solid rgba(154,164,255,.28);color:#c7cdff;background:rgba(124,140,255,.12);white-space:nowrap}}li .dl-state.active{{color:#fff;background:rgba(124,140,255,.85);border-color:rgba(124,140,255,.95)}}li .dl-state.paused{{color:#dfe2ee;background:rgba(255,255,255,.08);border-color:rgba(255,255,255,.18)}}li .dl-state.interrupted{{color:#ffd0c4;border-color:rgba(255,154,128,.32);background:rgba(255,120,96,.12)}}.dl-head{{display:flex;align-items:center;min-width:0}}.dl-head .dl-name{{min-width:0}}.dl-head .dl-state{{flex:none}}.dl-meta{{color:#b8bcc9;font-size:12px;margin-top:5px;font-variant-numeric:tabular-nums;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}.dl-path{{color:#7f8494;font-size:11.5px;margin-top:3px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}.dl-bar{{position:relative;height:4px;border-radius:999px;background:rgba(255,255,255,.08);margin-top:9px;overflow:hidden}}.dl-fill{{position:absolute;left:0;top:0;bottom:0;width:0;border-radius:999px;background:#7c8cff;transition:width .18s linear}}.dl-bar.paused .dl-fill{{background:#8b90a2}}.dl-bar.interrupted .dl-fill{{background:#ff8a78}}.dl-bar.done .dl-fill{{background:rgba(124,140,255,.6)}}.dl-bar.indet .dl-fill{{width:32%!important;animation:dl-slide 1.3s ease-in-out infinite alternate}}@keyframes dl-slide{{from{{left:0}}to{{left:68%}}}}.dl-actions{{display:flex;gap:6px;flex-wrap:wrap;margin-top:10px}}.dl-actions .mini{{font-size:11px;padding:5px 11px;border-radius:999px}}
         .bm-head{{display:flex;align-items:center;justify-content:space-between;gap:12px}}.bm-head>a{{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}.bm-actions{{display:flex;gap:6px;flex:none}}.bm-actions .mini{{font-size:11px;padding:5px 11px;border-radius:999px}}\
         .empty{{color:#a4a8b7;padding:14px 16px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07);line-height:1.65;font-size:13.5px}}\
         :focus-visible{{outline:2px solid #9aa4ff;outline-offset:2px}}\
         .rows{{display:flex;flex-direction:column;border:1px solid rgba(255,255,255,.075);border-radius:20px;overflow:hidden;background:rgba(255,255,255,.025)}}\
         a.row,.row{{display:flex;align-items:center;gap:16px;padding:11px 14px;color:inherit;text-decoration:none;border-bottom:1px solid rgba(255,255,255,.055);transition:background .18s ease}}\
         a.row:last-child,.row:last-child{{border-bottom:0}}a.row:hover{{background:rgba(255,255,255,.05);text-decoration:none}}\
         .row .copy{{display:flex;flex-direction:column;gap:2px;min-width:0}}.row .label{{font-weight:100;font-size:13.5px}}.row small{{color:#a8adbc;font-size:12px;line-height:1.5}}.row .value{{margin-left:auto;color:#c2c5d0;font-size:12.5px;white-space:nowrap}}\
         .switch{{margin-left:auto;flex:none;width:36px;height:20px;border-radius:999px;background:rgba(255,255,255,.12);position:relative;transition:background .2s ease}}\
         .switch i{{position:absolute;left:3px;top:3px;width:14px;height:14px;border-radius:50%;background:#b9bcc8;transition:transform .2s ease,background .2s ease}}\
         .switch.on{{background:rgba(124,140,255,.9)}}.switch.on i{{transform:translateX(16px);background:#fff}}\
         .stats{{display:grid;grid-template-columns:repeat(4,1fr);gap:8px}}.stat{{padding:13px 15px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07)}}\
         .stat span{{display:block;font-size:11.5px;letter-spacing:.02em;color:#9aa0b0}}.stat .v{{display:block;font-weight:100;font-size:22px;letter-spacing:-.02em;margin-top:3px;font-variant-numeric:tabular-nums}}.host{{color:#f4f5f8;font-weight:100}}\
         .actions{{display:flex;gap:8px;flex-wrap:wrap;margin-top:14px}}.mini{{font-size:12.5px;color:#c9cdd8;padding:8px 16px;border-radius:999px;border:1px solid rgba(255,255,255,.1);background:rgba(255,255,255,.04);text-decoration:none;transition:background .18s,color .18s}}.row .mini{{margin-left:auto;flex:none;padding:6px 14px}}\
         .mini:hover{{background:rgba(255,255,255,.085);color:#fff;text-decoration:none}}\
         @media (max-width:560px){{.stats{{grid-template-columns:1fr 1fr}}}}\n         @media (prefers-reduced-motion:reduce){{*{{transition:none!important;animation:none!important}}.dl-bar.indet .dl-fill{{animation:none!important;left:0!important;width:100%!important;opacity:.4}}}}\
         </style></head><body>\
         <main><div class=\"brand\"><span>{mark}</span><span class=\"name\">Alice</span></div><h1>{title}</h1>{body}</main>\
         <script>document.addEventListener('click',function(event){{var el=event.target;while(el&&el.tagName!=='A'){{el=el.parentElement;}}if(!el)return;var href=el.getAttribute('href')||'';if(href.indexOf('alice:')!==0)return;if(window.chrome&&window.chrome.webview){{event.preventDefault();window.chrome.webview.postMessage(href);}}}});</script></body></html>"
    )
}

/// Functions that live outside `#dl-body`, so structural row swaps and 10 Hz
/// progress updates never reload the page, reset scroll or drop focus.
const DOWNLOADS_PAGE_SCRIPT: &str = r#"<script>
window.__aliceDownloadsBody=function(html){var h=document.getElementById('dl-body');if(h)h.innerHTML=html;};
window.__aliceDownloadsProgress=function(rows){var h=document.getElementById('dl-body');if(!h)return;for(var i=0;i<rows.length;i++){var r=rows[i];var row=h.querySelector('[data-dl="'+r.id+'"]');if(!row)continue;var meta=row.querySelector('.dl-meta');if(meta)meta.textContent=r.meta;var bar=row.querySelector('.dl-bar');if(!bar)continue;bar.className='dl-bar '+r.cls;var fill=bar.querySelector('.dl-fill');if(!fill)continue;if(r.pct===null){fill.style.left='0';fill.style.width=r.cls.indexOf('indet')>=0?'':'32%';}else{fill.style.left='0';fill.style.width=r.pct+'%';}}};
</script>"#;

fn download_bar_class(entry: &super::DownloadEntry) -> &'static str {
    if entry.active {
        if entry.paused {
            "paused"
        } else if entry.percent().is_none() {
            "active indet"
        } else {
            "active"
        }
    } else if entry.interrupted {
        "interrupted"
    } else {
        "done"
    }
}

fn download_action(label: &str, query: &str) -> String {
    format!(
        "<a class=\"mini\" href=\"alice:downloads?{query}\">{label}</a>"
    )
}

/// Inner HTML of `#dl-body` on the Downloads page. Pure data with escaped
/// file names and paths; the same markup is used on first load and when a
/// state change needs a structural refresh.
pub(super) fn downloads_page_body(app: &App) -> String {
    let now = unsafe { super::GetTickCount64() };
    let mut list = String::new();
    for entry in app.downloads.iter().rev() {
        let badge = if !entry.active && !entry.interrupted && entry.checked {
            String::new()
        } else {
            let label = if !entry.active && !entry.interrupted {
                "New"
            } else {
                super::download_state_label(entry)
            };
            format!(
                "<span class=\"dl-state {}\">{label}</span>",
                super::download_badge_class(entry)
            )
        };
        // An active or interrupted transfer is not a link yet: the file is
        // incomplete and must not be opened or marked checked before it ends.
        let name = if entry.active || entry.interrupted {
            format!(
                "<span class=\"dl-name\">{}</span>",
                escape_html(&entry.name)
            )
        } else {
            format!(
                "<a class=\"dl-name\" href=\"alice:downloads?open={}\">{}</a>",
                entry.id,
                escape_html(&entry.name)
            )
        };
        let status = super::download_status_long(entry, now);
        let cls = download_bar_class(entry);
        let show_bar = entry.active || !entry.interrupted || entry.percent().is_some();
        let percent = if !entry.active && !entry.interrupted {
            Some(100.0f32)
        } else if entry.active || entry.percent().is_some() {
            entry.percent().map(|pct| pct as f32)
        } else {
            None
        };
        let style = match percent {
            Some(value) => format!(" style=\"width:{value:.1}%\""),
            None => String::new(),
        };
        let bar = if show_bar {
            format!(
                "<div class=\"dl-bar {cls}\"><i class=\"dl-fill\"{style}></i></div>"
            )
        } else {
            String::new()
        };
        let mut actions = String::new();
        let id = entry.id;
        if entry.active {
            if entry.paused {
                actions.push_str(&download_action("Resume", &format!("action=resume&id={id}")));
            } else {
                actions.push_str(&download_action("Pause", &format!("action=pause&id={id}")));
            }
            actions.push_str(&download_action("Cancel", &format!("action=cancel&id={id}")));
            if !entry.uri.is_empty() {
                actions.push_str(&download_action("Copy link", &format!("action=copy&id={id}")));
            }
        } else if entry.interrupted {
            if entry.can_resume {
                actions.push_str(&download_action("Resume", &format!("action=resume&id={id}")));
            }
            if std::path::Path::new(&entry.path).is_file() {
                actions.push_str(&download_action("Show in folder", &format!("action=reveal&id={id}")));
            }
            if !entry.uri.is_empty() {
                actions.push_str(&download_action("Copy link", &format!("action=copy&id={id}")));
            }
            actions.push_str(&download_action("Dismiss", &format!("action=dismiss&id={id}")));
        } else {
            actions.push_str(&download_action("Open", &format!("action=open&id={id}")));
            actions.push_str(&download_action("Show in folder", &format!("action=reveal&id={id}")));
            if !entry.uri.is_empty() {
                actions.push_str(&download_action("Copy link", &format!("action=copy&id={id}")));
            }
        }
        list.push_str(&format!(
            "<li class=\"dl-row\" data-dl=\"{id}\"><div class=\"dl-head\">{name}{badge}</div><div class=\"dl-meta\">{}</div><div class=\"dl-path\">{}</div>{bar}<div class=\"dl-actions\">{actions}</div></li>",
            escape_html(&status),
            escape_html(&entry.path),
        ));
    }
    let folder = download_action("Open Downloads folder", "action=folder");
    if list.is_empty() {
        format!("<div class=\"empty\">No downloads yet.</div><div class=\"actions\">{folder}</div>")
    } else {
        format!(
            "<ul class=\"dl-list\">{list}</ul><div class=\"actions\">{folder}{}</div>",
            download_action("Clear list", "action=clear")
        )
    }
}

/// JavaScript that updates status text and bars in place, without touching
/// the page structure, scroll position or focused control.
pub(super) fn downloads_progress_script(app: &App) -> String {
    let now = unsafe { super::GetTickCount64() };
    let mut rows = String::new();
    for entry in app.downloads.iter().rev() {
        if !rows.is_empty() {
            rows.push(',');
        }
        let cls = download_bar_class(entry);
        let pct = if entry.active {
            entry.percent()
        } else if entry.interrupted {
            entry.percent()
        } else {
            Some(100)
        };
        let pct_text = match pct {
            Some(value) => format!("{value:.1}"),
            None => "null".to_string(),
        };
        rows.push_str(&format!(
            "{{\"id\":{},\"meta\":{},\"cls\":\"{cls}\",\"pct\":{pct_text}}}",
            entry.id,
            js_string(&super::download_status_long(entry, now))
        ));
    }
    format!(
        "(function(){{if(window.__aliceDownloadsProgress)window.__aliceDownloadsProgress([{rows}]);}})()"
    )
}

pub(super) fn internal_page_html(app: &App, page: &str) -> String {
    match page {
        "alice:bookmarks" => {
            let mut list = String::new();
            for (index, bookmark) in app.bookmarks.iter().enumerate() {
                let label = if bookmark.title.trim().is_empty() {
                    let host = super::bookmark_ui::url_host(&bookmark.url);
                    if host.is_empty() {
                        bookmark.url.clone()
                    } else {
                        host
                    }
                } else {
                    bookmark.title.trim().to_string()
                };
                list.push_str(&format!(
                    "<li><div class=\"bm-head\"><a href=\"{}\">{}</a><span class=\"bm-actions\"><a class=\"mini\" href=\"alice:bookmarks?edit={}\">Edit</a><a class=\"mini\" href=\"alice:bookmarks?delete={}\">Delete</a></span></div><span class=\"u\">{}</span></li>",
                    escape_html(&bookmark.url),
                    escape_html(&label),
                    index,
                    index,
                    escape_html(&bookmark.url),
                ));
            }
            let body = if list.is_empty() {
                "<div class=\"empty\">No bookmarks.</div>".to_string()
            } else {
                format!("<ul>{list}</ul>")
            };
            page_shell("Bookmarks", &body)
        }
        "alice:downloads" => {
            let body = format!(
                "<div id=\"dl-body\">{}</div>{}",
                downloads_page_body(app),
                DOWNLOADS_PAGE_SCRIPT
            );
            page_shell("Downloads", &body)
        }
        "alice:settings" => {
            let stats = app.session.filter_stats();
            let counters = app.session.stats();
            let uninstall = if crate::update::is_installed_build() {
                "<div class=\"row\"><span class=\"label\">Uninstall Alice</span><a class=\"mini\" href=\"alice:settings?action=uninstall\">Uninstall</a></div>"
            } else {
                ""
            };
            let update_note = if app.update_status.is_empty() {
                String::new()
            } else {
                format!("<small>{}</small>", escape_html(&app.update_status))
            };
            let body = format!(
                "<h2>Protection</h2><div class=\"rows\">{}{}{}{}{}{}</div>\
                 <h2>Browser</h2><div class=\"rows\">{}{}<div class=\"row\"><span class=\"label\">Default browser</span><a class=\"mini\" href=\"alice:settings?action=default\">Set default</a></div><div class=\"row\"><span class=\"copy\"><span class=\"label\">Updates</span>{}</span><span class=\"mini\">Auto</span></div></div>\
                 <h2>Session</h2><div class=\"stats\"><div class=\"stat\"><span>Host rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Site rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Blocked</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Requests</span><span class=\"v\">{}</span></div></div>\
                 <div class=\"actions\"><a class=\"mini\" href=\"alice:settings?clear=cache\">Wipe session cache</a></div>",
                toggle_row("Block ads & trackers", "block_ads", app.settings.block_ads),
                toggle_row("Hide cookie notices", "cosmetic_css", app.settings.cosmetic_css),
                toggle_row("Upgrade links to HTTPS", "https_upgrade", app.settings.https_upgrade),
                toggle_row("Strip tracking parameters", "strip_trackers", app.settings.strip_trackers),
                toggle_row("Withhold cross-site referrers", "strict_referrer", app.settings.strict_referrer),
                toggle_row("Erase session data", "ephemeral", app.settings.ephemeral),
                toggle_row("Bookmarks bar", "bookmarks_bar", app.bookmarks_bar),
                uninstall,
                update_note,
                stats.rules,
                stats.site_cosmetic,
                counters.blocked,
                counters.requests,
            );
            page_shell("Settings", &body)
        }
        _ => page_shell("Alice", "<div class=\"empty\">Unknown internal page.</div>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_pages_use_thin_type_and_round_shapes() {
        let shell = page_shell("Settings", "<p>row</p>");
        let new_tab = new_tab_html(alice_core::engine("ddg"));
        for html in [&shell, &new_tab] {
            assert!(html.contains("font-weight:100"));
            assert!(html.contains("border-radius:999px"));
            for bad in [
                "font-weight:300",
                "font-weight:400",
                "font-weight:500",
                "font-weight:600",
                "font-weight:700",
                "font:400",
                "font:500",
            ] {
                assert!(!html.contains(bad), "page still has {bad}");
            }
        }
        assert!(shell.contains("border-radius:20px"));
        assert!(shell.contains("border-radius:18px"));
        let site = include_str!("../../../../site/index.html");
        assert!(site.contains("font-weight:100"));
        assert!(site.contains("border-radius:999px"));
        for bad in [
            "font-weight:300",
            "font-weight:400",
            "font-weight:500",
            "font-weight:600",
            "font-weight:700",
        ] {
            assert!(!site.contains(bad), "site still has {bad}");
        }
        assert!(SITE_THEME_SCRIPT.contains("atk\\.pro"));
        assert!(SITE_THEME_SCRIPT.contains("font-weight:100!important"));
        assert!(SITE_THEME_SCRIPT.contains("border-radius:999px!important"));
        assert!(page_guard_script().contains("__aliceCaptureActive"));
        assert!(page_guard_script().contains("alice-theme"));
        assert!(FIND_SCRIPT.contains("font:100 13px"));
        assert!(FIND_SCRIPT.contains("border-radius:999px"));
        assert!(FIND_SCRIPT.contains("border-radius:50%"));
        for bad in [
            "font-weight:300",
            "font-weight:400",
            "font-weight:500",
            "font-weight:600",
            "font-weight:700",
            "font:400",
            "font:500",
        ] {
            assert!(!FIND_SCRIPT.contains(bad), "find bar still has {bad}");
        }
    }

    #[test]
    fn internal_pages_offer_downloads_and_keep_no_history() {
        let source = include_str!("pages.rs");
        assert!(source.contains(concat!("alice:", "downloads")));
        assert!(!source.contains(concat!("alice:", "history")));
        assert!(!source.contains(concat!("Clear ", "history")));
        assert!(source.contains("__aliceLiveSockets"));
    }
}
