// Tests the injected YouTube ad script against stubbed browser APIs.
// Run with Node 18+ or Bun: node scripts/test-youtube-js.mjs
import { readFileSync } from 'node:fs';

const src = readFileSync(
  new URL('../crates/alice-app/assets/youtube-ads.js', import.meta.url),
  'utf8',
);
const nativeParse = JSON.parse;
let failed = 0;

function check(name, cond) {
  if (cond) {
    console.log('PASS ' + name);
  } else {
    failed++;
    console.log('FAIL ' + name);
  }
}

function makeXhr() {
  return class MockXHR {
    constructor() {
      this.readyState = 0;
      this._rt = '';
      this._text = '';
    }
    get responseType() {
      return this._rt;
    }
    set responseType(value) {
      this._rt = value;
    }
    open(method, url) {
      this._url = String(url);
      this.readyState = 1;
    }
    get response() {
      if (this.responseType === 'json') return nativeParse.call(JSON, this._text);
      return this._text;
    }
    get responseText() {
      if (this.responseType === 'json') throw new Error('InvalidStateError');
      return this._text;
    }
  };
}

function boot(host, fetchImpl) {
  const win = { fetch: fetchImpl, XMLHttpRequest: makeXhr() };
  const location = { hostname: host, href: 'https://' + host + '/' };
  const mount = new Function(
    'window',
    'location',
    'XMLHttpRequest',
    'fetch',
    'Response',
    'Headers',
    'URL',
    'JSON',
    src,
  );
  mount(win, location, makeXhr(), fetchImpl, Response, Headers, URL, JSON);
  return win;
}

const payload = {
  videoDetails: { videoId: 'abc', title: 'Demo' },
  adPlacements: [{ adPlacementRenderer: {} }],
  playerAds: [{ playerLegacyDesktopWatchAdsRenderer: {} }],
  adSlots: [{ adSlotRenderer: {} }],
  adBreakHeartbeatParams: 'token',
  nested: { playerResponse: { adPlacements: [1], playabilityStatus: { status: 'OK' } } },
  entries: [
    { command: { reelWatchEndpoint: { videoId: 'keep' } } },
    { command: { reelWatchEndpoint: { videoId: 'ad', adClientParams: { isAd: true } } } },
  ],
};

// Non-YouTube hosts are left untouched.
const untouchedFetch = async () => new Response('{"adPlacements":[]}');
const off = boot('example.com', untouchedFetch);
check('non-youtube fetch untouched', off.fetch === untouchedFetch);
check(
  'non-youtube initial not hooked',
  Object.getOwnPropertyDescriptor(off, 'ytInitialPlayerResponse') === undefined,
);

// YouTube host.
const originalNext = new Response('{"ok":true}', { status: 200 });
const mockFetch = async (url) => {
  const target = String(url);
  if (target.includes('/youtubei/v1/next')) return originalNext;
  if (target.includes('/api/stats/ads')) return new Response('{"adPlacements":[1],"x":1}', { status: 200 });
  return new Response(JSON.stringify(payload), {
    status: 200,
    headers: {
      'content-type': 'application/json',
      'content-length': '999',
      'content-encoding': 'gzip',
    },
  });
};

const win = boot('www.youtube.com', mockFetch);
check('youtube fetch hooked', win.fetch !== mockFetch);

win.ytInitialPlayerResponse = structuredClone(payload);
check(
  'inline player response pruned',
  !('adPlacements' in win.ytInitialPlayerResponse) &&
    !('playerAds' in win.ytInitialPlayerResponse) &&
    !('adSlots' in win.ytInitialPlayerResponse) &&
    !('adBreakHeartbeatParams' in win.ytInitialPlayerResponse),
);
check(
  'nested playerResponse pruned',
  !('adPlacements' in win.ytInitialPlayerResponse.nested.playerResponse) &&
    win.ytInitialPlayerResponse.videoDetails.videoId === 'abc',
);
check(
  'shorts ad entry removed',
  win.ytInitialPlayerResponse.entries.length === 1 &&
    win.ytInitialPlayerResponse.entries[0].command.reelWatchEndpoint.videoId === 'keep',
);

win.ytInitialData = { adSlots: [1], contents: { title: 'Home' } };
check(
  'inline data pruned',
  !('adSlots' in win.ytInitialData) && win.ytInitialData.contents.title === 'Home',
);

const res = await win.fetch('https://www.youtube.com/youtubei/v1/player?key=1', {
  method: 'POST',
  body: '{}',
});
const body = await res.json();
check(
  'fetch player pruned',
  !('adPlacements' in body) &&
    !('playerAds' in body) &&
    !('adSlots' in body) &&
    !('adBreakHeartbeatParams' in body) &&
    body.videoDetails.videoId === 'abc',
);
check(
  'fetch nested and shorts pruned',
  !('adPlacements' in body.nested.playerResponse) && body.entries.length === 1,
);
check(
  'fetch response metadata kept',
  res.status === 200 &&
    res.headers.get('content-length') === null &&
    res.headers.get('content-encoding') === null &&
    res.headers.get('content-type') === 'application/json',
);

const next = await win.fetch('/youtubei/v1/next?key=1');
check('non-ad response returned original', next === originalNext);

const relative = await win.fetch('/api/stats/ads?x=1');
const relBody = await relative.json();
check('relative stats ads pruned', !('adPlacements' in relBody) && relBody.x === 1);

const urlObject = await win.fetch(
  new URL('https://www.youtube.com/youtubei/v1/player?key=2'),
  { method: 'POST', body: '{}' },
);
const urlBody = await urlObject.json();
check(
  'URL object fetch pruned',
  !('adPlacements' in urlBody) && urlBody.videoDetails.videoId === 'abc',
);

const external = await win.fetch(new URL('https://example.com/api'));
const externalBody = nativeParse(await external.text());
check('URL object external untouched', 'adPlacements' in externalBody);

const xhr = new win.XMLHttpRequest();
xhr.open('POST', '/youtubei/v1/player?key=1');
xhr.responseType = 'json';
xhr._text = JSON.stringify(payload);
xhr.readyState = 4;
const xbody = xhr.response;
check(
  'xhr json pruned',
  !('adPlacements' in xbody) && !('adSlots' in xbody) && xbody.videoDetails.videoId === 'abc',
);

const xhr2 = new win.XMLHttpRequest();
xhr2.open('POST', '/youtubei/v1/player?key=1');
xhr2._text = JSON.stringify(payload);
xhr2.readyState = 4;
const xtbody = nativeParse(xhr2.responseText);
check('xhr text pruned', !('adPlacements' in xtbody) && xtbody.videoDetails.videoId === 'abc');

const xhr3 = new win.XMLHttpRequest();
xhr3.open('GET', 'https://www.google.com/x');
xhr3._text = '{"adPlacements":[1],"x":1}';
xhr3.readyState = 4;
check('xhr other host untouched', xhr3.responseText === '{"adPlacements":[1],"x":1}');

const parsed = JSON.parse('{"adPlacements":[1],"x":1}');
check('JSON.parse fallback pruned', !('adPlacements' in parsed) && parsed.x === 1);
JSON.parse = nativeParse;

const embed = boot('www.youtube-nocookie.com', mockFetch);
check('youtube-nocookie hooked', embed.fetch !== mockFetch);
embed.ytInitialPlayerResponse = structuredClone(payload);
check('youtube-nocookie inline pruned', !('adPlacements' in embed.ytInitialPlayerResponse));
const ebody = await (
  await embed.fetch('https://www.youtube-nocookie.com/youtubei/v1/player', { method: 'POST' })
).json();
check(
  'youtube-nocookie fetch pruned',
  !('adPlacements' in ebody) && ebody.videoDetails.videoId === 'abc',
);

const htmlWin = boot('www.youtube.com', async () => new Response('<html>adPlacements</html>', { status: 200 }));
const htmlRes = await htmlWin.fetch('/watch?v=abc');
check('non-json body untouched', (await htmlRes.text()) === '<html>adPlacements</html>');

console.log(failed === 0 ? 'ALL PASS' : 'FAILURES ' + failed);
process.exit(failed ? 1 : 0);
