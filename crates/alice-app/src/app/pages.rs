//! Embedded HTML, CSS and JavaScript page templates.
//!
//! New Tab, the internal `alice:` pages, the blocked page and the find bar
//! are self-contained inline documents injected through WebView2. They live
//! here so `app.rs` keeps the native window, tabs and event flow only. Every
//! template uses no web fonts, no icon library and no third-party request.

use alice_core::{engine, SearchEngine};

use super::App;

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
    :host{all:initial}
    .bar{display:flex;align-items:center;gap:6px;padding:7px 9px 7px 12px;border-radius:999px;
      background:rgba(20,21,27,.94);border:1px solid rgba(255,255,255,.14);color:#f4f4f7;
      box-shadow:0 18px 46px -20px rgba(0,0,0,.82),inset 0 1px 0 rgba(255,255,255,.09);
      font:300 13px 'Segoe UI',system-ui,sans-serif;font-synthesis:none;backdrop-filter:blur(18px) saturate(150%);
      -webkit-backdrop-filter:blur(18px) saturate(150%);max-width:calc(100vw - 36px)}
    .mk{width:18px;height:18px;flex:none;color:#9aa4ff}
    input{width:220px;min-width:90px;background:rgba(255,255,255,.07);border:1px solid transparent;
      border-radius:999px;color:inherit;font:inherit;padding:7px 12px;outline:none}
    input::placeholder{color:#858894}
    input:focus{border-color:rgba(154,164,255,.65);background:rgba(255,255,255,.1)}
    .count{min-width:42px;text-align:center;color:#a9abb4;font-variant-numeric:tabular-nums;font-size:11px;font-weight:300}
    button{border:0;width:27px;height:27px;border-radius:50%;background:transparent;color:#a9abb4;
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
        mark.style.cssText = 'background:rgba(111,124,255,.34);color:inherit;border-radius:4px;padding:0 2px;box-decoration-break:clone';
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
html{color-scheme:dark}html,body{height:100%;margin:0}body{background:radial-gradient(700px 460px at 50% -8%,#202843 0,#15171e 54%,#101116 100%);color:#f4f5f8;font-family:'Segoe UI Variable Display','Segoe UI',system-ui;font-weight:300;font-synthesis:none;display:grid;place-items:center;min-height:100vh}
main{width:min(620px,86vw);text-align:center;padding:22px 0 8px}.brand{display:flex;align-items:center;justify-content:center;gap:11px;margin-bottom:8px}.logo{display:grid;place-items:center;width:34px;height:34px;color:#aab3ff;filter:drop-shadow(0 0 16px rgba(111,124,255,.42))}.logo svg{display:block;width:100%;height:100%}
.wordmark{font-size:24px;letter-spacing:.2em;color:#f4f5f8}.tagline{color:#9a9dab;font-size:13px;letter-spacing:.02em;margin:0 0 28px}
form{display:flex;align-items:center;gap:6px;background:rgba(28,30,38,.92);border:1px solid rgba(255,255,255,.09);border-radius:999px;padding:6px 6px 6px 20px;box-shadow:0 22px 52px -26px rgba(0,0,0,.9),inset 0 1px 0 rgba(255,255,255,.055);transition:border-color .18s,box-shadow .18s}
form:focus-within{border-color:rgba(154,164,255,.58);box-shadow:0 24px 56px -24px rgba(0,0,0,.92),0 0 0 4px rgba(124,140,255,.11),inset 0 1px 0 rgba(255,255,255,.07)}
input{flex:1;min-width:0;background:transparent;border:0;outline:0;color:#f4f5f8;font:300 15px 'Segoe UI',system-ui;padding:11px 2px}input::placeholder{color:#7e818d}::selection{background:rgba(124,140,255,.42)}
button{background:linear-gradient(150deg,#929dff,#6371ff);color:#0e0f14;border:0;border-radius:999px;padding:11px 21px;font:300 13px 'Segoe UI',system-ui;cursor:pointer;box-shadow:0 10px 22px -12px rgba(111,124,255,.9);transition:filter .16s,transform .16s}button:hover{filter:brightness(1.08)}button:active{transform:scale(.98)}
.engine{margin-top:18px;color:#6f7280;font-size:10.5px;letter-spacing:.12em;text-transform:uppercase}
:focus-visible{outline:2px solid #9aa4ff;outline-offset:3px}@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
</style></head><body><main><div class="brand"><span class="logo">{{MARK}}</span><span class="wordmark">alice</span></div><p class="tagline">Nothing between you and the page.</p>
<form id="f" action="{{ACTION}}" method="get"><input id="q" name="{{QUERY_KEY}}" autofocus autocomplete="off" spellcheck="false" placeholder="Search, enter an address, or type a !bang" aria-label="Search or enter an address"><button type="submit">Search</button></form>
<div class="engine">Searching with {{ENGINE}}</div></main>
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
        .replace("{{ENGINE}}", &escape_html(engine.name))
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
        "<h2>Alice policy</h2><div class=\"empty\"><span class=\"host\">{host}</span> matches Alice's tracker, ad or telemetry filter set. Nothing was requested from it.<br><br>Type another address above, or press Reload to try again.</div>"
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
         <style>html{{color-scheme:dark}}html,body{{margin:0;background:radial-gradient(860px 560px at 16% -16%,#222b44 0,#15161b 54%,#111217 100%);color:#f4f5f8;font-family:'Segoe UI Variable Display','Segoe UI',system-ui;font-weight:300;font-synthesis:none;min-height:100%}}\
         main{{max-width:800px;margin:0 auto;padding:46px 28px 84px}}.brand{{display:flex;align-items:center;gap:11px;margin-bottom:42px;color:#9aa4ff}}.brand>span{{display:inline-flex}}.brand svg{{width:28px;height:28px;filter:drop-shadow(0 0 14px rgba(111,124,255,.4))}}.brand .name{{font-size:18px;font-weight:300;letter-spacing:.16em;color:#f4f5f8}}.brand .crumb{{margin-left:auto;color:#737683;font-size:12px;letter-spacing:.05em}}\
         h1{{font-size:32px;font-weight:300;letter-spacing:-.015em;margin:0 0 10px}}h2{{font-size:11px;font-weight:300;text-transform:uppercase;letter-spacing:.14em;color:#9aa4ff;margin:34px 0 11px}}\
         .sub{{color:#a4a7b4;font-size:13.5px;line-height:1.7;margin:0 0 26px}}.sub code{{color:#c8ccff;background:rgba(255,255,255,.06);padding:2px 7px;border-radius:8px}}\
         a{{color:#aeb6ff;text-decoration:none}}a:hover{{color:#fff;text-decoration:underline;text-underline-offset:3px}}\
         ul{{list-style:none;padding:0;margin:0;display:flex;flex-direction:column;gap:9px}}li{{background:rgba(255,255,255,.035);border:1px solid rgba(255,255,255,.075);border-radius:16px;padding:15px 18px;transition:background .2s,border-color .2s}}li:hover{{background:rgba(255,255,255,.065);border-color:rgba(154,164,255,.25)}}\
         li a{{font-size:15px}}li .u{{display:block;color:#7c7f8c;font-size:12px;margin-top:5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
         .bm-head{{display:flex;align-items:center;justify-content:space-between;gap:12px}}.bm-head>a{{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}.bm-actions{{display:flex;gap:6px;flex:none}}.bm-actions .mini{{font-size:11px;padding:5px 11px}}\
         .empty{{color:#a4a7b4;padding:22px 24px;border-radius:16px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.065);line-height:1.65}}\
         .on{{color:#8ee6a8}} .off{{color:#ff9d9d}} :focus-visible{{outline:2px solid #9aa4ff;outline-offset:3px}}\
         .rows{{display:flex;flex-direction:column;gap:2px;border:1px solid rgba(255,255,255,.075);border-radius:20px;overflow:hidden;background:rgba(255,255,255,.025)}}\
         a.row,.row{{display:flex;align-items:center;gap:18px;padding:15px 19px;color:inherit;text-decoration:none;border-bottom:1px solid rgba(255,255,255,.055);transition:background .18s ease}}\
         a.row:last-child,.row:last-child{{border-bottom:0}}a.row:hover{{background:rgba(255,255,255,.055);text-decoration:none}}\
         .row .copy{{display:flex;flex-direction:column;gap:3px;min-width:0}}.row .label{{font-weight:300;font-size:14px}}.row small{{color:#8c8f9b;font-size:12px;line-height:1.5}}.row .value{{margin-left:auto;color:#c2c5d0;font-size:13px;white-space:nowrap}}\
         .switch{{margin-left:auto;flex:none;width:38px;height:22px;border-radius:999px;background:rgba(255,255,255,.12);position:relative;transition:background .2s ease}}\
         .switch i{{position:absolute;left:3px;top:3px;width:16px;height:16px;border-radius:50%;background:#b9bcc8;transition:transform .2s ease,background .2s ease}}\
         .switch.on{{background:rgba(124,140,255,.88)}}.switch.on i{{transform:translateX(16px);background:#fff}}\
         .stats{{display:grid;grid-template-columns:repeat(4,1fr);gap:10px}}.stat{{padding:15px 18px;border-radius:16px;background:rgba(255,255,255,.035);border:1px solid rgba(255,255,255,.075)}}\
         .stat span{{display:block;font-size:10.5px;letter-spacing:.1em;text-transform:uppercase;color:#838692}}.stat .v{{display:block;font-weight:200;font-size:23px;letter-spacing:-.03em;margin-top:4px;font-variant-numeric:tabular-nums}}.host{{color:#f4f5f8;font-weight:300}}\
         .actions{{display:flex;gap:9px;flex-wrap:wrap;margin-top:16px}}.mini{{font-size:12.5px;color:#c9cdd8;padding:9px 16px;border-radius:999px;border:1px solid rgba(255,255,255,.1);background:rgba(255,255,255,.04);text-decoration:none;transition:background .18s,color .18s}}\
         .mini:hover{{background:rgba(255,255,255,.09);color:#fff;text-decoration:none}}\
         .chips{{margin-left:auto;display:flex;gap:6px;flex-wrap:wrap;justify-content:flex-end}}.chip{{font-size:12px;color:#c3c7d4;padding:6px 12px;border-radius:999px;border:1px solid rgba(255,255,255,.09);background:rgba(255,255,255,.035);text-decoration:none;white-space:nowrap;transition:background .16s,color .16s}}\n         .chip:hover{{background:rgba(255,255,255,.08);color:#fff;text-decoration:none}}.chip.on{{color:#0e0f14;background:#9aa4ff;border-color:transparent;font-weight:400}}\n         .row.engine-row{{flex-wrap:wrap}}.row .chips{{margin-left:auto}}\n         @media (max-width:560px){{.stats{{grid-template-columns:1fr 1fr}}.chips{{margin-left:0;justify-content:flex-start}}.row .chips{{margin-left:0}}}}\n         @media (prefers-reduced-motion:reduce){{*{{transition:none!important;animation:none!important}}}}\
         </style></head><body>\
         <main><div class=\"brand\"><span>{mark}</span><span class=\"name\">alice</span><span class=\"crumb\">{title}</span></div><h1>{title}</h1><div class=\"sub\">{}</div>{body}</main></body></html>",
        escape_html(&format!("{} / {}", alice_core::CODENAME, alice_core::VERSION)),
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
            let current = engine(&app.engine_key);
            let mut chips = String::new();
            for option in alice_core::ENGINES {
                chips.push_str(&format!(
                    "<a class=\"chip{}\" href=\"alice:settings?engine={}\">{}</a>",
                    if option.key == current.key { " on" } else { "" },
                    option.key,
                    escape_html(option.name),
                ));
            }
            let body = format!(
                "<h2>Search</h2><div class=\"rows\"><div class=\"row engine-row\"><span class=\"copy\"><span class=\"label\">Default search engine</span><small>Used by the address bar and New Tab. Bangs like !g, !gh, !w and !yt also work on New Tab.</small></span><span class=\"chips\">{chips}</span></div></div>\
                 <h2>Protection</h2><div class=\"rows\">{}{}{}{}{}{}</div>\
                 <h2>Session</h2><div class=\"stats\"><div class=\"stat\"><span>Host rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Site rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Blocked</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Requests</span><span class=\"v\">{}</span></div></div>\
                 <div class=\"actions\"><a class=\"mini\" href=\"alice:settings?clear=history\">Clear history</a><a class=\"mini\" href=\"alice:settings?clear=cache\">Wipe session cache</a></div>\
                 <h2>Where</h2><p class=\"sub\">Everything local to this Windows account under <code>%LOCALAPPDATA%\\Alice</code> — {} bookmarks, {} history entries. The bookmarks bar stays on under the toolbar; right-click any bookmark chip to edit or delete it. The profile is erased on every launch while <span class=\"label\">Erase session data</span> is on. WebView2 cannot load Chromium extensions, so uBlock Origin's host, privacy, badware, annoyances and cosmetic rules are compiled into the engine. Requests lose client hints and cross-site referrers. Hidden tabs sleep quickly, and Alice enters a full rest state when it is in the background or you are idle.</p>",
                toggle_row("Block ads, trackers & telemetry", "uBlock Origin host rules answer before a socket opens.", "block_ads", app.settings.block_ads),
                toggle_row("Hide cookie notices & overlays", "Site-scoped and generic cosmetic rules hide banners and overlays.", "cosmetic_css", app.settings.cosmetic_css),
                toggle_row("Upgrade links to HTTPS", "Plain HTTP is rewritten before the request leaves the app.", "https_upgrade", app.settings.https_upgrade),
                toggle_row("Strip tracking parameters", "utm_*, fbclid, gclid and other identifiers are removed in place.", "strip_trackers", app.settings.strip_trackers),
                toggle_row("Withhold cross-site referrers", "Other sites never learn which page sent you.", "strict_referrer", app.settings.strict_referrer),
                toggle_row("Erase session data", "Cookies, cache and storage are deleted before each launch.", "ephemeral", app.settings.ephemeral),
                stats.rules,
                stats.site_cosmetic,
                counters.blocked,
                counters.requests,
                app.bookmarks.len(),
                app.history.len(),
            );
            page_shell("Settings", &body)
        }
        _ => page_shell("Alice", "<div class=\"empty\">Unknown internal page.</div>"),
    }
}
