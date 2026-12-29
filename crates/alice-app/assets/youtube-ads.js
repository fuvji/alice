// Injected by Alice on YouTube pages before any page script runs.
// Removes video-ad schedule entries from YouTube player JSON responses and
// inline bootstrap data, so the player never receives an ad break.
(() => {
  const host = location.hostname;
  if (!/(^|\.)(youtube\.com|youtube-nocookie\.com)$/i.test(host)) return;

  const AD_KEYS = ['adPlacements', 'playerAds', 'adSlots', 'adBreakHeartbeatParams'];
  const nativeParse = JSON.parse;

  const hasAdKey = (text) => {
    for (let i = 0; i < AD_KEYS.length; i++) {
      if (text.indexOf('"' + AD_KEYS[i] + '"') !== -1) return true;
    }
    return false;
  };

  const isAdReel = (value) => {
    try {
      const reel = value && value.command && value.command.reelWatchEndpoint;
      return !!(reel && reel.adClientParams && reel.adClientParams.isAd === true);
    } catch (e) {
      return false;
    }
  };

  const prune = (value, depth) => {
    if (!value || typeof value !== 'object' || depth > 14) return false;
    let changed = false;
    if (Array.isArray(value)) {
      for (let i = value.length - 1; i >= 0; i--) {
        if (isAdReel(value[i])) {
          value.splice(i, 1);
          changed = true;
          continue;
        }
        if (prune(value[i], depth + 1)) changed = true;
      }
      return changed;
    }
    const keys = Object.keys(value);
    for (let i = 0; i < keys.length; i++) {
      const key = keys[i];
      if (AD_KEYS.indexOf(key) !== -1) {
        try {
          delete value[key];
          changed = true;
        } catch (e) {}
      } else if (prune(value[key], depth + 1)) {
        changed = true;
      }
    }
    return changed;
  };

  const pruneText = (text) => {
    if (typeof text !== 'string' || !hasAdKey(text)) return text;
    try {
      const value = nativeParse.call(JSON, text);
      if (prune(value, 0)) return JSON.stringify(value);
    } catch (e) {}
    return text;
  };

  const shouldPrune = (input) => {
    try {
      const u = new URL(String(input), location.href);
      const name = u.hostname;
      if (!/(^|\.)(youtube\.com|youtube-nocookie\.com)$/i.test(name) && name !== 'youtubei.googleapis.com') return false;
      const path = u.pathname;
      return path.indexOf('/youtubei/') === 0 || path === '/watch' || path === '/playlist' || path === '/get_midroll_info' || path === '/api/stats/ads' || path === '/pagead' || path.indexOf('/pagead/') === 0;
    } catch (e) {
      return false;
    }
  };

  const nativeFetch = window.fetch;
  if (typeof nativeFetch === 'function') {
    const aliceFetch = function (input, init) {
      const url = typeof input === 'string' ? input : (input && typeof input.url === 'string' ? input.url : (input && typeof input.href === 'string' ? input.href : ''));
      const pending = Reflect.apply(nativeFetch, this || window, arguments);
      if (!shouldPrune(url)) return pending;
      return pending.then((res) => {
        if (!res || res.status === 204 || res.type === 'opaque' || res.type === 'error') return res;
        return res.clone().text().then((text) => {
          const cleaned = pruneText(text);
          if (cleaned === text) return res;
          const headers = new Headers(res.headers);
          headers.delete('content-length');
          headers.delete('content-encoding');
          const out = new Response(cleaned, {
            status: res.status,
            statusText: res.statusText,
            headers,
          });
          try {
            Object.defineProperties(out, {
              url: { value: res.url, configurable: true },
              redirected: { value: res.redirected, configurable: true },
              type: { value: res.type, configurable: true },
            });
          } catch (e) {}
          return out;
        }).catch(() => res);
      });
    };
    try {
      window.fetch = aliceFetch;
    } catch (e) {}
  }

  const NativeXHR = window.XMLHttpRequest;
  if (typeof NativeXHR === 'function' && NativeXHR.prototype) {
    class AliceXHR extends NativeXHR {
      constructor() {
        super();
        this.__aliceUrl = '';
      }
      open(method, url) {
        try {
          this.__aliceUrl = String(url);
        } catch (e) {}
        return super.open.apply(this, arguments);
      }
      get response() {
        const raw = super.response;
        if (this.readyState !== 4 || !shouldPrune(this.__aliceUrl)) return raw;
        const type = super.responseType;
        if (type === '' || type === 'text') {
          return typeof raw === 'string' ? pruneText(raw) : raw;
        }
        if (type === 'json' && raw && typeof raw === 'object') {
          try {
            prune(raw, 0);
          } catch (e) {}
        }
        return raw;
      }
      get responseText() {
        const raw = super.responseText;
        if (this.readyState !== 4 || !shouldPrune(this.__aliceUrl)) return raw;
        return pruneText(raw);
      }
    }
    try {
      window.XMLHttpRequest = AliceXHR;
    } catch (e) {}
  }

  if (typeof nativeParse === 'function') {
    const aliceParse = function (text, reviver) {
      const value = Reflect.apply(nativeParse, this, arguments);
      if (typeof text === 'string' && hasAdKey(text) && value && typeof value === 'object') {
        try {
          prune(value, 0);
        } catch (e) {}
      }
      return value;
    };
    try {
      JSON.parse = aliceParse;
    } catch (e) {}
  }

  const hookInitial = (name) => {
    let stored;
    try {
      Object.defineProperty(window, name, {
        configurable: true,
        enumerable: true,
        get() {
          return stored;
        },
        set(value) {
          try {
            if (value && typeof value === 'object') prune(value, 0);
          } catch (e) {}
          stored = value;
        },
      });
    } catch (e) {}
  };
  hookInitial('ytInitialPlayerResponse');
  hookInitial('ytInitialData');
  hookInitial('ytInitialReelWatchSequenceResponse');
})();

// Alice ad guard: popup blocking and anti-adblock wall removal, on every page.
// It runs before page scripts. It adds no network requests and no identifiers.
(() => {
  if (typeof document === 'undefined' || typeof window === 'undefined') return;
  const win = window;
  const doc = document;

  // 1. Popup guard. Chromium blocks window.open without a user gesture in a
  // normal browser; WebView2 hands every call to the app, so Alice applies the
  // same rule here. A popup started by a click inside a media player is an ad.
  const nativeOpen = win.open;
  if (typeof nativeOpen === 'function') {
    let lastPress = 0;
    let lastTarget = null;
    const remember = (event) => {
      if (!event || !event.isTrusted) return;
      lastPress = Date.now();
      lastTarget = event.target;
    };
    try {
      win.addEventListener('pointerdown', remember, true);
      win.addEventListener('mousedown', remember, true);
      win.addEventListener('keydown', remember, true);
    } catch (e) {}
    const insidePlayer = (node) => {
      let el = node;
      for (let depth = 0; depth < 7 && el && el.nodeType === 1; depth++) {
        const tag = el.tagName;
        if (tag === 'A') return false;
        if (tag === 'VIDEO' || tag === 'AUDIO') return true;
        const name = (el.id || '') + ' ' + (typeof el.className === 'string' ? el.className : '');
        if (/(^|[\s_-])(video-?player|player|jwplayer|plyr|vjs|video-js|dplayer|artplayer|fp-|flowplayer|fluid_player|videojs)([\s_-]|$)/i.test(name)) return true;
        el = el.parentElement;
      }
      return false;
    };
    // A popup started by a click on plain page content (body text, an image,
    // a card without link semantics) is a popunder. Only a click on a real
    // control - a link, button, form field, summary, onclick element or ARIA
    // button/link/menuitem - may open a new window.
    const actionable = (node) => {
      let el = node;
      for (let depth = 0; depth < 6 && el && el.nodeType === 1; depth++) {
        const tag = el.tagName;
        if (tag === 'A' || tag === 'BUTTON' || tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA' || tag === 'LABEL' || tag === 'SUMMARY') return true;
        const role = el.getAttribute('role');
        if (role === 'button' || role === 'link' || role === 'menuitem') return true;
        if (el.hasAttribute('onclick')) return true;
        el = el.parentElement;
      }
      return false;
    };
    const aliceOpen = function () {
      try {
        const activation = win.navigator && win.navigator.userActivation;
        if (activation && !activation.isActive) return null;
        if (Date.now() - lastPress < 1500) {
          if (insidePlayer(lastTarget)) return null;
          if (!lastTarget || !actionable(lastTarget)) return null;
        }
      } catch (e) {}
      return Reflect.apply(nativeOpen, this || win, arguments);
    };
    try {
      Object.defineProperty(win, 'open', { value: aliceOpen, writable: true, configurable: true });
    } catch (e) {}
  }

  // 2. Anti-adblock detector libraries never fire their wall callbacks.
  const libStub = function () {
    const noop = () => instance;
    const instance = {
      onDetected: noop,
      onNotDetected: noop,
      onDetectedPageLevel: noop,
      onNotDetectedPageLevel: noop,
      check: noop,
      emitEvent: noop,
      setOption: noop,
      clearEvent: noop,
      options: {},
      _options: {},
    };
    return instance;
  };
  const LIB_NAMES = ['BlockAdBlock', 'FuckAdBlock', 'SnipAdBlock', 'DetectAdBlock'];
  const shield = () => {
    for (let i = 0; i < LIB_NAMES.length; i++) {
      try {
        if (win[LIB_NAMES[i]] !== libStub) {
          Object.defineProperty(win, LIB_NAMES[i], { value: libStub, writable: true, configurable: true });
        }
      } catch (e) {}
    }
  };
  shield();

  // 3. Adblock walls ("You are using an adblocker! ... Continue with adblocker
  // anyway") are closed, then hidden, and page scrolling is restored. Only
  // dialog or overlay elements whose text names an ad blocker are touched.
  const WALL = /(ad\s?block(er|ers|ing)?|werbe\s?blocker|blockliste|disable (your )?ad|turn off (your )?ad|continue with ad\s?blocker|with ad\s?blocker anyway|ad\s?blocker detected|whitelist (us|this site))/i;
  const CONTINUE = /(continue with ad\s?blocker|continue anyway|weiter mit ad\s?blocker|mit ad\s?blocker (fortfahren|weiter)|trotzdem (fortfahren|weiter|ansehen|weitermachen)|proceed anyway|continue to (the )?(site|video|page|player))/i;
  const MARKED = '[id*="adblock" i],[class*="adblock" i],[id*="anti-adblock" i],[class*="anti-adblock" i],[id*="antiadblock" i],[class*="antiadblock" i]';
  const OVERLAY = 'dialog,[role="dialog"],[role="alertdialog"],[aria-modal="true"]';
  const dismissed = new WeakSet();

  const isOverlay = (el) => {
    try {
      const tag = el.tagName;
      if (tag === 'DIALOG') return true;
      if (el.getAttribute('role') === 'dialog' || el.getAttribute('role') === 'alertdialog' || el.getAttribute('aria-modal') === 'true') return true;
      const style = win.getComputedStyle(el);
      if (style.position !== 'fixed' && style.position !== 'absolute' && style.position !== 'sticky') return false;
      const z = parseInt(style.zIndex, 10);
      if (z >= 100) return true;
      const rect = el.getBoundingClientRect();
      return rect.width >= win.innerWidth * 0.45 && rect.height >= win.innerHeight * 0.25;
    } catch (e) {
      return false;
    }
  };

  const unlock = () => {
    try {
      const nodes = [doc.documentElement, doc.body];
      for (let i = 0; i < nodes.length; i++) {
        const el = nodes[i];
        if (!el) continue;
        const style = win.getComputedStyle(el);
        if (style.overflow === 'hidden' || style.overflowY === 'hidden') {
          el.style.setProperty('overflow', 'auto', 'important');
          el.style.setProperty('overflow-y', 'auto', 'important');
        }
        if (el === doc.body && el.getAttribute('aria-hidden') === 'true') el.removeAttribute('aria-hidden');
      }
    } catch (e) {}
  };

  // Hidden nodes stay on a small list and are hidden again on every sweep,
  // so an ad script that flips display back on cannot bring them back.
  const guarded = [];
  const guardedSet = new WeakSet();
  const hold = (el) => {
    if (guardedSet.has(el)) return;
    guardedSet.add(el);
    if (guarded.length >= 48) guarded.shift();
    guarded.push(el);
  };
  const hide = (el) => {
    if (!el || el.nodeType !== 1 || dismissed.has(el)) return;
    try {
      el.style.setProperty('display', 'none', 'important');
      el.style.setProperty('visibility', 'hidden', 'important');
      el.style.setProperty('pointer-events', 'none', 'important');
      dismissed.add(el);
      hold(el);
    } catch (e) {}
  };

  // Fixed layers that had no wall text when they were inserted are watched
  // and checked again on every sweep; ad code often fills them later.
  const watched = [];
  const watching = new WeakSet();
  const looksOverlay = (el) => {
    try {
      if (el.tagName === 'DIALOG') return true;
      const role = el.getAttribute('role');
      if (role === 'dialog' || role === 'alertdialog' || el.getAttribute('aria-modal') === 'true') return true;
      const style = el.getAttribute('style') || '';
      if (/position\s*:\s*(fixed|absolute|sticky)/i.test(style)) return true;
      const parent = el.parentElement;
      return parent === doc.body || parent === doc.documentElement;
    } catch (e) {
      return false;
    }
  };
  const watch = (el) => {
    if (watching.has(el) || watched.length >= 32) return;
    if (!looksOverlay(el)) return;
    watching.add(el);
    watched.push(el);
  };

  const check = (el) => {
    if (!el || el.nodeType !== 1 || dismissed.has(el)) return;
    if (el === doc.documentElement || el === doc.body || el === doc.head) return;
    const raw = el.textContent || '';
    if (raw.length > 12000) return;
    if (!raw || !WALL.test(raw)) {
      watch(el);
      return;
    }
    if (!isOverlay(el)) {
      watch(el);
      return;
    }
    let target = el;
    try {
      const dialog = el.closest(OVERLAY);
      if (dialog && dialog !== doc.body && dialog !== doc.documentElement) target = dialog;
    } catch (e) {}
    try {
      const controls = target.querySelectorAll('a,button,[role="button"],input[type="button"],input[type="submit"]');
      for (let i = 0; i < controls.length && i < 60; i++) {
        const label = (controls[i].textContent || '').trim();
        if (label && label.length < 90 && CONTINUE.test(label)) {
          controls[i].click();
          break;
        }
      }
    } catch (e) {}
    hide(target);
    try {
      const parent = target.parentElement;
      if (parent && parent !== doc.body && parent !== doc.documentElement) {
        const box = parent.getBoundingClientRect();
        if (box.width >= win.innerWidth * 0.9 && box.height >= win.innerHeight * 0.9 && parent.children.length <= 4) hide(parent);
      }
    } catch (e) {}
    unlock();
  };

  // Frame scans are batched: a burst of mutations runs one pass 300 ms later
  // instead of one full-document iframe query per added node.
  let frameTimer = 0;
  const scheduleFrames = () => {
    if (frameTimer) return;
    frameTimer = win.setTimeout(() => {
      frameTimer = 0;
      checkFrames();
    }, 300);
  };
  const scan = (root) => {
    if (!root || root.nodeType !== 1) return;
    if (root.id === 'alice-find-root') return;
    check(root);
    scheduleFrames();
    try {
      const marked = root.querySelectorAll(MARKED);
      for (let i = 0; i < marked.length && i < 20; i++) check(marked[i]);
    } catch (e) {}
    try {
      const kids = root.children;
      for (let i = 0; i < kids.length && i < 24; i++) check(kids[i]);
    } catch (e) {}
  };

  // 4. In-page push ads ("Confirm! Are you 18+?", "(+1) new video") sit in
  // fresh iframes. The parent frame reads the same-origin ones, then hides the
  // frame and its fixed wrapper. A high fixed block parked directly under
  // <html> is ad code: normal pages only keep HEAD and BODY there.
  const PUSH = /(are you 18|you are 18|confirm!\s*(are you|you are)|new video|you have won|allow notifications|click to (continue|unmute|play)|turn off (your )?ad|disable (your )?ad|continue with ad\s?blocker|we pay for (our )?servers|adblock\w* (detected|enabled))/i;
  const frameText = (frame) => {
    try {
      const body = frame.contentDocument && frame.contentDocument.body;
      if (!body) return '';
      const text = body.innerText || body.textContent || '';
      return text.length > 1500 ? text.slice(0, 1500) : text;
    } catch (e) {
      return '';
    }
  };
  const checkFrames = () => {
    try {
      const frames = doc.querySelectorAll('iframe');
      for (let i = 0; i < frames.length && i < 24; i++) {
        const frame = frames[i];
        if (dismissed.has(frame) || !PUSH.test(frameText(frame))) continue;
        let box = frame;
        try {
          const parent = frame.parentElement;
          if (parent && parent !== doc.body && parent !== doc.documentElement) {
            const style = win.getComputedStyle(parent);
            const z = parseInt(style.zIndex, 10);
            const direct = parent.parentElement === doc.documentElement;
            const bare = !(parent.textContent || '').trim();
            if (direct || (bare && z >= 1000 && (style.position === 'fixed' || style.position === 'absolute') && parent.querySelectorAll('iframe').length <= 4)) box = parent;
          }
        } catch (e) {}
        hide(box);
        if (box !== frame) hide(frame);
      }
    } catch (e) {}
    try {
      const root = doc.documentElement;
      if (!root) return;
      for (let i = 0; i < root.children.length && i < 12; i++) {
        const child = root.children[i];
        const tag = child.tagName;
        if (tag === 'HEAD' || tag === 'BODY' || tag === 'SCRIPT' || tag === 'STYLE' || tag === 'LINK' || tag === 'NOSCRIPT' || tag === 'TEMPLATE') continue;
        const style = win.getComputedStyle(child);
        const z = parseInt(style.zIndex, 10);
        if ((style.position === 'fixed' || style.position === 'absolute') && z >= 1000) killBox(child);
      }
    } catch (e) {}
  };

  const sweep = () => {
    shield();
    checkFrames();
    try {
      for (let i = 0; i < watched.length; i++) check(watched[i]);
      for (let i = 0; i < guarded.length; i++) {
        const el = guarded[i];
        if (!el || el.nodeType !== 1 || !el.isConnected) continue;
        el.style.setProperty('display', 'none', 'important');
        el.style.setProperty('visibility', 'hidden', 'important');
        el.style.setProperty('pointer-events', 'none', 'important');
      }
    } catch (e) {}
    try {
      const fixed = doc.querySelectorAll(OVERLAY + ',' + MARKED);
      for (let i = 0; i < fixed.length && i < 40; i++) check(fixed[i]);
    } catch (e) {}
  };

  try {
    const observer = new MutationObserver((records) => {
      for (let i = 0; i < records.length; i++) {
        const added = records[i].addedNodes;
        for (let j = 0; j < added.length; j++) {
          if (added[j].nodeType === 1) scan(added[j]);
        }
      }
    });
    const start = () => {
      try {
        observer.observe(doc.documentElement, { childList: true, subtree: true });
      } catch (e) {}
      sweep();
    };
    if (doc.documentElement) start();
    else doc.addEventListener('DOMContentLoaded', start, { once: true });
    // Ad iframes can be filled after they are inserted; a light periodic
    // sweep catches them even when no further DOM change reaches the observer.
    win.setInterval(sweep, 2000);
  } catch (e) {}
})();
