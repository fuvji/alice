// Tests the injected AniWorld cinema-mode script (SITE_PLAYER_SCRIPT in
// crates/alice-app/src/app/pages.rs) against stubbed browser APIs, and checks
// that every script in the combined page guard parses as JavaScript.
// Run with Node 18+ or Bun: node scripts/test-aniworld-cinema.mjs
import { readFileSync } from 'node:fs';

const pages = readFileSync(new URL('../crates/alice-app/src/app/pages.rs', import.meta.url), 'utf8');
let failed = 0;

function check(name, cond) {
  if (cond) {
    console.log('PASS ' + name);
  } else {
    failed++;
    console.log('FAIL ' + name);
  }
}

function extract(name) {
  const marker = `const ${name}: &str = r#"`;
  const start = pages.indexOf(marker);
  if (start < 0) throw new Error(`missing ${name}`);
  const from = start + marker.length;
  const end = pages.indexOf('"#;', from);
  if (end < 0) throw new Error(`unterminated ${name}`);
  return pages.slice(from, end);
}

const guardParts = ['MEDIA_GUARD_SCRIPT', 'SITE_THEME_SCRIPT', 'SITE_PLAYER_SCRIPT'];
const scripts = Object.fromEntries(guardParts.map((n) => [n, extract(n)]));

// All three are registered together by one AddScriptToExecuteOnDocumentCreated
// call; a syntax error in any part would switch the media guard and site
// themes off on every page.
for (const name of guardParts) {
  let ok = true;
  try {
    new Function(scripts[name]);
  } catch (e) {
    ok = false;
  }
  check(`combined guard part parses: ${name}`, ok);
}
let combinedOk = true;
try {
  new Function(guardParts.map((n) => scripts[n]).join('\n'));
} catch (e) {
  combinedOk = false;
}
check('combined page guard parses as one script', combinedOk);

const SRC = scripts.SITE_PLAYER_SCRIPT;

function makeEnv(opts = {}) {
  const o = {
    host: 'aniworld.to',
    top: true,
    ready: 'complete',
    cinema: false,
    iframe: true,
    activation: true,
    result: 'ok',
    ...opts,
  };
  const state = {
    cinema: o.cinema,
    fullscreen: null,
    requests: [],
    exits: 0,
    removeItem: [],
    observer: null,
    listeners: [],
  };
  const localStorage = {
    removeItem(k) {
      state.removeItem.push(k);
    },
  };
  const toggle = {
    attrs: {},
    setAttribute(k, v) {
      this.attrs[k] = v;
    },
  };
  const fire = (type) => {
    for (const [t, fn] of state.listeners) if (t === type) fn();
  };
  const iframe = {
    requestFullscreen(arg) {
      state.requests.push(arg);
      if (o.result === 'throw') throw new Error('denied');
      if (o.result === 'reject') return Promise.reject(new Error('denied'));
      return Promise.resolve().then(() => {
        state.fullscreen = iframe;
        fire('fullscreenchange');
      });
    },
  };
  const doc = {
    readyState: o.ready,
    documentElement: {
      classList: {
        contains: (c) => c === 'episode-cinema' && state.cinema,
        remove: (c) => {
          if (c === 'episode-cinema') state.cinema = false;
        },
      },
    },
    get fullscreenElement() {
      return state.fullscreen;
    },
    addEventListener(type, fn) {
      state.listeners.push([type, fn]);
    },
    getElementById(id) {
      if (id === 'cinema-toggle') return toggle;
      if (id === 'player-iframe') return o.iframe ? iframe : null;
      return null;
    },
    exitFullscreen() {
      state.exits++;
      state.fullscreen = null;
      fire('fullscreenchange');
      return Promise.resolve();
    },
  };
  class MutationObserver {
    constructor(cb) {
      state.observer = this;
      this.cb = cb;
    }
    observe() {}
  }
  const win = { top: null };
  win.top = o.top ? win : {};
  const location = { hostname: o.host };
  const navigator = { userActivation: { isActive: o.activation } };
  new Function('window', 'document', 'location', 'localStorage', 'navigator', 'MutationObserver', SRC)(
    win,
    doc,
    location,
    localStorage,
    navigator,
    MutationObserver,
  );
  const setCinema = (value) => {
    state.cinema = value;
    if (state.observer) state.observer.cb();
  };
  const domReady = () => {
    doc.readyState = 'interactive';
    fire('DOMContentLoaded');
  };
  return { o, state, toggle, setCinema, domReady, fire };
}

const flush = () => new Promise((r) => setTimeout(r, 0));

// 1. Hosts and frames.
{
  const env = makeEnv({ host: 'example.com' });
  env.setCinema(true);
  check('other host is a no-op', env.state.observer === null && env.state.requests.length === 0 && env.state.cinema === true);
}
{
  const env = makeEnv({ top: false });
  env.setCinema(true);
  check('subframe is a no-op', env.state.observer === null && env.state.requests.length === 0);
}
{
  const env = makeEnv({ host: 'aniworld.bbflix.stream' });
  env.setCinema(true);
  check('mirror host installs the observer', env.state.observer !== null);
}

// 2. A stale stored cinema layout is cleared at load.
{
  const env = makeEnv({ cinema: true });
  check('stale episode-cinema class cleared', env.state.cinema === false);
  check('stale episodeCinema key removed', env.state.removeItem.includes('episodeCinema'));
  check('toggle aria-pressed reset', env.toggle.attrs['aria-pressed'] === 'false');
  check('stale layout requests no fullscreen', env.state.requests.length === 0);
}

// 3. A click on Kinomodus promotes the player iframe.
{
  const env = makeEnv();
  env.setCinema(true);
  await flush();
  check(
    'cinema click requests iframe fullscreen',
    env.state.requests.length === 1 && env.state.requests[0]?.navigationUI === 'hide',
  );
  env.setCinema(true);
  await flush();
  check('promoted cinema does not call requestFullscreen again', env.state.requests.length === 1);
}

// 4. Esc (fullscreen ends while cinema is on) clears the layout and the stored
//    flag; a second click works again.
{
  const env = makeEnv();
  env.setCinema(true);
  await flush();
  env.state.fullscreen = null;
  env.fire('fullscreenchange');
  check('Esc exit clears episode-cinema', env.state.cinema === false);
  check('Esc exit removes episodeCinema key', env.state.removeItem.filter((k) => k === 'episodeCinema').length === 1);
  check('Esc exit resets aria-pressed', env.toggle.attrs['aria-pressed'] === 'false');
  env.setCinema(true);
  await flush();
  check('cinema can be entered again after Esc', env.state.requests.length === 2 && env.state.fullscreen !== null);
}

// 5. Turning cinema off while fullscreen exits fullscreen.
{
  const env = makeEnv();
  env.setCinema(true);
  await flush();
  env.setCinema(false);
  await flush();
  check('cinema off exits fullscreen', env.state.exits === 1 && env.state.fullscreen === null);
  check('cinema off keeps layout normal', env.state.cinema === false);
}

// 6. The player's own fullscreen button (not the cinema layout) is left alone.
{
  const env = makeEnv();
  env.state.fullscreen = {};
  env.fire('fullscreenchange');
  env.state.fullscreen = null;
  env.fire('fullscreenchange');
  check(
    'plain player fullscreen leaves cinema off',
    env.state.cinema === false && env.state.removeItem.length === 0 && env.state.exits === 0,
  );
}

// 7. No user activation (stored layout, timer): no fullscreen request.
{
  const env = makeEnv({ activation: false });
  env.setCinema(true);
  await flush();
  check('no user activation leaves the page in normal layout', env.state.requests.length === 0 && env.state.fullscreen === null);
}

// 8. A rejected request is not marked promoted and can be retried.
{
  const env = makeEnv({ result: 'reject' });
  env.setCinema(true);
  await flush();
  check('rejected request is not marked promoted', env.state.requests.length === 1 && env.state.fullscreen === null);
  env.o.result = 'ok';
  env.setCinema(false);
  env.setCinema(true);
  await flush();
  check('cinema can be retried after a rejected request', env.state.requests.length === 2 && env.state.fullscreen !== null);
}

// 9. A click before the player iframe exists is a quiet no-op.
{
  const env = makeEnv({ iframe: false });
  env.setCinema(true);
  await flush();
  check('missing player iframe is a quiet no-op', env.state.requests.length === 0);
}

// 10. Scripts that run while the document is still loading wait for DOMContentLoaded.
{
  const env = makeEnv({ ready: 'loading' });
  check('observer waits for DOMContentLoaded', env.state.observer === null);
  env.domReady();
  check('observer installed after DOMContentLoaded', env.state.observer !== null);
  env.setCinema(true);
  await flush();
  check('cinema works after deferred start', env.state.requests.length === 1 && env.state.fullscreen !== null);
}

// 11. A synchronously throwing requestFullscreen is caught.
{
  const env = makeEnv({ result: 'throw' });
  env.setCinema(true);
  await flush();
  check('throwing requestFullscreen is caught', env.state.requests.length === 1 && env.state.fullscreen === null);
}

console.log(failed === 0 ? 'ALL PASS' : 'FAILURES ' + failed);
process.exit(failed ? 1 : 0);
