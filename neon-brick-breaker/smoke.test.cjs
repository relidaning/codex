const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const read = name => readFileSync(join(__dirname, name), 'utf8');

function boot(localStorage) {
  const html = read('index.html');
  const labels = [];
  const context = new Proxy({
    createLinearGradient: () => ({ addColorStop() {} }),
    fillText: text => labels.push(text)
  }, { get: (obj, key) => obj[key] ?? (() => {}) });
  function element() {
    const attrs = new Map();
    return { clientWidth: 960, firstElementChild: {}, getContext: () => context,
      getAttribute: name => attrs.get(name), setAttribute: (name, value) => attrs.set(name, value) };
  }
  const ui = Object.fromEntries([...html.matchAll(/ id="([^"]+)"/g)].map(m => [m[1], element()]));
  const listeners = {};
  let now = 0, next;
  const browser = vm.createContext({ localStorage, Path2D: class {}, devicePixelRatio: 1,
    document: { getElementById: id => ui[id], createElement: element, addEventListener() {} },
    matchMedia: () => ({ matches: false }), performance: { now: () => now },
    addEventListener: (type, fn) => { listeners[type] = fn; },
    requestAnimationFrame: fn => { next = fn; }
  });
  browser.window = browser;
  for (const [, filename] of html.matchAll(/<script src="([^"]+)"/g)) {
    vm.runInContext(read(filename), browser, { filename });
  }
  function frame(count = 1) {
    for (let i = 0; i < count; i++) {
      labels.length = 0;
      const draw = next;
      next = undefined;
      draw(now += 1000 / 60);
    }
    return labels.join(' ');
  }
  const key = code => listeners.keydown({ code, target: {}, preventDefault() {} });
  return { ui, frame, key };
}

test('launch, score, pause, resume, restart and retain the best score across loads', () => {
  const data = new Map();
  const storage = { getItem: key => data.get(key), setItem: (key, value) => data.set(key, value) };
  const { ui, frame, key } = boot(storage);
  assert.match(frame(), /LAUNCH/);
  assert.equal(ui.level.textContent, '01/03');
  key('Space');
  assert.doesNotMatch(frame(), /LAUNCH/);
  frame(75);
  const best = ui.best.textContent;
  assert.ok(Number(best) > 0);
  key('KeyP');
  assert.match(frame(10), /PAUSED/);
  assert.equal(ui.pause.getAttribute('aria-label'), 'Resume');
  ui.pause.onclick({ detail: 0 });
  assert.doesNotMatch(frame(), /PAUSED/);
  key('KeyR');
  assert.match(frame(), /LAUNCH/);
  assert.equal(ui.score.textContent, '000000');
  assert.equal(ui.best.textContent, best);
  const reload = boot(storage);
  reload.frame();
  assert.equal(reload.ui.best.textContent, best);
});

test('mute and play when audio and persistent storage are unavailable', () => {
  const deny = () => { throw new Error('storage blocked'); };
  const { ui, frame, key } = boot({ getItem: deny, setItem: deny });
  key('KeyM');
  assert.equal(ui.sound.ariaLabel, 'Unmute');
  ui.sound.onclick({ detail: 0 });
  assert.equal(ui.sound.ariaLabel, 'Mute');
  key('Space');
  frame(75);
  assert.ok(Number(ui.best.textContent) > 0);
});
