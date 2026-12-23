//! Embedded HTML, CSS and JavaScript page templates.
//!
//! New Tab, the internal `alice:` pages, the blocked page and the find bar
//! are self-contained inline documents injected through WebView2. They live
//! here so `app.rs` keeps the native window, tabs and event flow only. Every
//! template uses no web fonts, no icon library and no third-party request.

use alice_core::SearchEngine;

use super::App;

/// Runs on every document before page scripts. It watches microphone, camera
/// and screen-capture tracks so the idle governor can keep calls and streams
/// alive in the background, then lets the native side poll one counter.
pub(super) const MEDIA_GUARD_SCRIPT: &str = r#"
(() => {
  if (window.__aliceMediaGuard) return;
  window.__aliceMediaGuard = true;
  const tracks = [];
  const watch = (stream) => {
    try {
      for (const track of stream.getTracks()) {
        if (track.__aliceWatched) continue;
        track.__aliceWatched = true;
        tracks.push(track);
        track.addEventListener('ended', () => {
          const at = tracks.indexOf(track);
          if (at >= 0) tracks.splice(at, 1);
        }, { once: true });
      }
    } catch (_) {}
    return stream;
  };
  window.__aliceCaptureActive = () => {
    let live = 0;
    for (const track of tracks) {
      if (track.readyState === 'live') live += 1;
    }
    return live;
  };
  const devices = navigator.mediaDevices;
  if (!devices) return;
  for (const name of ['getUserMedia', 'getDisplayMedia']) {
    const original = devices[name];
    if (typeof original !== 'function') continue;
    const wrapped = function (...args) {
      const result = original.apply(this, args);
      if (result && typeof result.then === 'function') {
        return result.then((stream) => watch(stream));
      }
      return result;
    };
    try { devices[name] = wrapped; } catch (_) {}
  }
})();
"#;

/// Runs on every YouTube document before the page scripts and removes ad
/// breaks from player responses and inline bootstrap data.
pub(super) const YOUTUBE_AD_SCRIPT: &str = include_str!("../../assets/youtube-ads.js");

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
main{width:min(420px,88vw);text-align:center;padding:20px 0 8px}.brand{display:flex;align-items:center;justify-content:center;gap:9px;margin-bottom:24px}.logo{display:grid;place-items:center;width:30px;height:30px;color:#aab3ff;filter:drop-shadow(0 0 14px rgba(111,124,255,.4))}.logo svg{display:block;width:100%;height:100%}
.wordmark{font-size:18px;font-weight:100;letter-spacing:.06em;color:#f4f5f8;white-space:nowrap}
form{display:flex;align-items:center;gap:6px;box-sizing:border-box;height:46px;background:rgba(26,28,36,.94);border:1px solid rgba(255,255,255,.09);border-radius:999px;padding:4px 4px 4px 14px;box-shadow:0 20px 48px -24px rgba(0,0,0,.9),inset 0 1px 0 rgba(255,255,255,.05);transition:border-color .18s,box-shadow .18s}
form:focus-within{border-color:rgba(154,164,255,.6);box-shadow:0 22px 52px -24px rgba(0,0,0,.92),0 0 0 3px rgba(124,140,255,.12),inset 0 1px 0 rgba(255,255,255,.06)}
.qmark{width:17px;height:17px;flex:none;color:#8f94a5;display:grid;place-items:center}.qmark svg{display:block;width:17px;height:17px}
input{flex:1;min-width:0;height:36px;background:transparent;border:0;outline:0;color:#f4f5f8;font:100 14px/20px 'Segoe UI',system-ui;padding:0;margin:0;caret-color:#aab3ff}input:focus,input:focus-visible{outline:0}input::placeholder{color:#9aa0b0;line-height:20px}::selection{background:rgba(124,140,255,.42)}
button{display:inline-flex;align-items:center;justify-content:center;height:36px;background:#7c8cff;color:#0d0e13;border:0;border-radius:999px;padding:0 16px;font:100 13px/1 'Segoe UI',system-ui;cursor:pointer;box-shadow:inset 0 1px 0 rgba(255,255,255,.2);transition:filter .16s,transform .16s}button:hover{filter:brightness(1.08)}button:active{transform:scale(.98)}
button:focus-visible{outline:2px solid #b8c0ff;outline-offset:2px}@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
</style></head><body><main><div class="brand"><span class="logo">{{MARK}}</span><span class="wordmark">Alice Browser</span></div>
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
        "<div class=\"empty\"><span class=\"host\">{host}</span> is blocked by Alice Browser's tracker, ad and telemetry filters.<br><br>Type another address above, or press Reload to try again.</div>"
    );
    page_shell("Blocked", &body)
}

fn toggle_row(label: &str, detail: &str, key: &str, on: bool) -> String {
    format!(
        "<a class=\"row\" href=\"alice:settings?toggle={}\"><span class=\"copy\"><span class=\"label\">{}</span><small>{}</small></span><span class=\"switch{}\"><i></i></span></a>",
        key,
        escape_html(label),
        escape_html(detail),
        if on { " on" } else { "" },
    )
}

fn page_shell(title: &str, body: &str) -> String {
    let mark = ALICE_MARK;
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"dark\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title}</title>\
         <style>html{{color-scheme:dark}}html,body{{margin:0;background:radial-gradient(820px 520px at 16% -16%,#1f2740 0,#15161b 54%,#111217 100%);color:#f4f5f8;font-family:'Segoe UI Variable Text','Segoe UI',system-ui;font-weight:100;font-synthesis:none;min-height:100%}}\
         main{{max-width:760px;margin:0 auto;padding:38px 24px 72px}}.brand{{display:flex;align-items:center;gap:10px;margin-bottom:28px;color:#9aa4ff}}.brand>span{{display:inline-flex}}.brand svg{{width:26px;height:26px;filter:drop-shadow(0 0 12px rgba(111,124,255,.38))}}.brand .name{{font-size:15px;font-weight:100;letter-spacing:.06em;color:#f4f5f8;white-space:nowrap}}\
         h1{{font-size:27px;font-weight:100;letter-spacing:-.02em;margin:0 0 22px}}h2{{font-size:12px;font-weight:100;letter-spacing:.04em;color:#9aa0b0;margin:26px 0 9px}}::-webkit-scrollbar{{width:10px;height:10px}}::-webkit-scrollbar-thumb{{background:rgba(255,255,255,.16);border-radius:999px;border:3px solid transparent;background-clip:content-box}}::-webkit-scrollbar-track{{background:transparent}}\
         .sub{{color:#a0a5b5;font-size:13px;line-height:1.6;margin:0 0 16px}}\
         a{{color:#aeb6ff;text-decoration:none}}a:hover{{color:#fff;text-decoration:underline;text-underline-offset:3px}}\
         ul{{list-style:none;padding:0;margin:0;display:flex;flex-direction:column;gap:8px}}li{{background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07);border-radius:18px;padding:13px 16px;transition:background .2s,border-color .2s}}li:hover{{background:rgba(255,255,255,.055);border-color:rgba(154,164,255,.22)}}\
         li a{{font-size:14px}}li .u{{display:block;color:#9aa0b0;font-size:12px;margin-top:4px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
         .bm-head{{display:flex;align-items:center;justify-content:space-between;gap:12px}}.bm-head>a{{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}.bm-actions{{display:flex;gap:6px;flex:none}}.bm-actions .mini{{font-size:11px;padding:5px 11px;border-radius:999px}}\
         .empty{{color:#a4a8b7;padding:18px 20px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07);line-height:1.65;font-size:13.5px}}\
         :focus-visible{{outline:2px solid #9aa4ff;outline-offset:2px}}\
         .rows{{display:flex;flex-direction:column;border:1px solid rgba(255,255,255,.075);border-radius:20px;overflow:hidden;background:rgba(255,255,255,.025)}}\
         a.row,.row{{display:flex;align-items:center;gap:16px;padding:13px 16px;color:inherit;text-decoration:none;border-bottom:1px solid rgba(255,255,255,.055);transition:background .18s ease}}\
         a.row:last-child,.row:last-child{{border-bottom:0}}a.row:hover{{background:rgba(255,255,255,.05);text-decoration:none}}\
         .row .copy{{display:flex;flex-direction:column;gap:2px;min-width:0}}.row .label{{font-weight:100;font-size:13.5px}}.row small{{color:#a8adbc;font-size:12px;line-height:1.5}}.row .value{{margin-left:auto;color:#c2c5d0;font-size:12.5px;white-space:nowrap}}\
         .switch{{margin-left:auto;flex:none;width:36px;height:20px;border-radius:999px;background:rgba(255,255,255,.12);position:relative;transition:background .2s ease}}\
         .switch i{{position:absolute;left:3px;top:3px;width:14px;height:14px;border-radius:50%;background:#b9bcc8;transition:transform .2s ease,background .2s ease}}\
         .switch.on{{background:rgba(124,140,255,.9)}}.switch.on i{{transform:translateX(16px);background:#fff}}\
         .stats{{display:grid;grid-template-columns:repeat(4,1fr);gap:8px}}.stat{{padding:13px 15px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07)}}\
         .stat span{{display:block;font-size:11.5px;letter-spacing:.02em;color:#9aa0b0}}.stat .v{{display:block;font-weight:100;font-size:22px;letter-spacing:-.02em;margin-top:3px;font-variant-numeric:tabular-nums}}.host{{color:#f4f5f8;font-weight:100}}\
         .actions{{display:flex;gap:8px;flex-wrap:wrap;margin-top:14px}}.mini{{font-size:12.5px;color:#c9cdd8;padding:8px 16px;border-radius:999px;border:1px solid rgba(255,255,255,.1);background:rgba(255,255,255,.04);text-decoration:none;transition:background .18s,color .18s}}.row .mini{{margin-left:auto;flex:none;padding:6px 14px}}\
         .mini:hover{{background:rgba(255,255,255,.085);color:#fff;text-decoration:none}}\
         @media (max-width:560px){{.stats{{grid-template-columns:1fr 1fr}}}}\n         @media (prefers-reduced-motion:reduce){{*{{transition:none!important;animation:none!important}}}}\
         </style></head><body>\
         <main><div class=\"brand\"><span>{mark}</span><span class=\"name\">Alice Browser</span></div><h1>{title}</h1>{body}</main></body></html>"
    )
}

pub(super) fn internal_page_html(app: &App, page: &str) -> String {
    match page {
        "alice:bookmarks" => {
            let mut list = String::new();
            for (index, bookmark) in app.bookmarks.iter().enumerate() {
                list.push_str(&format!(
                    "<li><div class=\"bm-head\"><a href=\"{}\">{}</a><span class=\"bm-actions\"><a class=\"mini\" href=\"alice:bookmarks?edit={}\">Edit</a><a class=\"mini\" href=\"alice:bookmarks?delete={}\">Delete</a></span></div><span class=\"u\">{}</span></li>",
                    escape_html(&bookmark.url),
                    escape_html(&bookmark.title),
                    index,
                    index,
                    escape_html(&bookmark.url),
                ));
            }
            let body = if list.is_empty() {
                "<div class=\"empty\">No bookmarks yet. Open a page and press the star button in the toolbar, or Ctrl+D.</div>".to_string()
            } else {
                format!("<p class=\"sub\">Right-click a bookmark chip under the toolbar to open, copy, edit or delete it. Chips that do not fit on the bar stay manageable here with Edit and Delete.</p><ul>{list}</ul>")
            };
            page_shell("Bookmarks", &body)
        }
        "alice:history" => {
            let mut list = String::new();
            for entry in &app.history {
                list.push_str(&format!(
                    "<li><a href=\"{}\">{}</a><span class=\"u\">{}</span></li>",
                    escape_html(&entry.url),
                    escape_html(&entry.title),
                    escape_html(&entry.url),
                ));
            }
            let body = if list.is_empty() {
                "<div class=\"empty\">No history yet. Pages you visit are listed here, newest first.</div>".to_string()
            } else {
                format!("<ul>{list}</ul>")
            };
            page_shell("History", &body)
        }
        "alice:settings" => {
            let stats = app.session.filter_stats();
            let counters = app.session.stats();
            let uninstall = if crate::update::is_installed_build() {
                "<div class=\"row\"><span class=\"copy\"><span class=\"label\">Uninstall Alice Browser</span><small>Removes the app, shortcuts, browser registration and profile data.</small></span><a class=\"mini\" href=\"alice:settings?action=uninstall\">Uninstall</a></div>"
            } else {
                ""
            };
            let body = format!(
                "<h2>Protection</h2><div class=\"rows\">{}{}{}{}{}{}</div>\
                 <h2>Browser</h2><div class=\"rows\"><div class=\"row\"><span class=\"copy\"><span class=\"label\">Default browser</span><small>Register Alice Browser, then confirm it in Windows Default apps.</small></span><a class=\"mini\" href=\"alice:settings?action=default\">Set default</a></div><div class=\"row\"><span class=\"copy\"><span class=\"label\">Updates</span><small>{}</small></span><a class=\"mini\" href=\"alice:settings?action=update\">Check now</a></div>{}</div>\
                 <h2>Session</h2><div class=\"stats\"><div class=\"stat\"><span>Host rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Site rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Blocked</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Requests</span><span class=\"v\">{}</span></div></div>\
                 <div class=\"actions\"><a class=\"mini\" href=\"alice:settings?clear=history\">Clear history</a><a class=\"mini\" href=\"alice:settings?clear=cache\">Wipe session cache</a></div>",
                toggle_row("Block ads & trackers", "uBlock Origin hosts stop before a socket opens.", "block_ads", app.settings.block_ads),
                toggle_row("Hide cookie notices", "Cosmetic rules hide banners and overlays.", "cosmetic_css", app.settings.cosmetic_css),
                toggle_row("Upgrade links to HTTPS", "Plain HTTP is rewritten before it leaves Alice Browser.", "https_upgrade", app.settings.https_upgrade),
                toggle_row("Strip tracking parameters", "Removes utm_*, fbclid, gclid, si, spm and 80+ other IDs.", "strip_trackers", app.settings.strip_trackers),
                toggle_row("Withhold cross-site referrers", "Other sites do not learn the page that sent you.", "strict_referrer", app.settings.strict_referrer),
                toggle_row("Erase session data", "Wipes cookies, cache and storage before the next launch.", "ephemeral", app.settings.ephemeral),
                escape_html(&app.update_status),
                uninstall,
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
}
