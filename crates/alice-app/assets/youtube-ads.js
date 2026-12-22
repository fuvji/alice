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
