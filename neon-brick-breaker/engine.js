/* Offline classic script. const g = NeonEngine.create({seed: 42})
 * g.update(seconds, {axis: -1..1, targetX?: absolute paddle center}) each frame.
 * targetX takes priority. g.launch(), g.pause(optionalBoolean), g.restart().
 * g.status is 'serve', 'playing', 'paused', 'won' or 'lost'. Level is 1-based.
 * Read g.width,height,score,lives,combo,level,levelCount,wide,slow (seconds left).
 * g.paddle and g.bricks use top-left x,y,w,h. Bricks have hp,maxHp,row,col,drop.
 * g.balls and g.drops use center x,y,r. Ball vx,vy are before slow scaling.
 * g.drainEvents() returns ordered {type,x,y,...} records since last drain.
 * Types restart, launch, pause, resume, wall, paddle, hit, break, drop, pickup,
 * life, level, won, lost. hit/break include row,hp,points,combo. drop/pickup
 * include kind ('multi','wide','slow'). g.collect(kind) grants a power directly.
 * For deterministic simulations g.step(input) advances exactly NeonEngine.STEP.
 */
(function (root) {
  'use strict';
  const WIDTH = 960, HEIGHT = 640, STEP = 1 / 120;
  const R = 8, BASE = 144, EPS = 1e-7;
  const clamp = (x, min, max) => Math.max(min, Math.min(max, x));
  const patterns = [
    ['111111111111', '112211112211', '011111111110', '001111111100', '000011110000'],
    ['220011110022', '122011110221', '012211112210', '001222222100', '011122221110', '112100001211', '121000000121'],
    ['111233332111', '122300003221', '123011110321', '230122221032', '230123321032', '123011110321', '122300003221', '111233332111']
  ];
  const kinds = ['multi', 'wide', 'slow'];

  // Earliest contact against the four offset faces and four quarter circles.
  function sweep(b, box, limit) {
    const {x, y, vx, vy, r} = b;
    const l = box.x, t = box.y, right = l + box.w, bottom = t + box.h;
    if (Math.min(x, x + vx * limit) > right + r || Math.max(x, x + vx * limit) < l - r ||
        Math.min(y, y + vy * limit) > bottom + r || Math.max(y, y + vy * limit) < t - r) return;
    let hit;
    function test(time, nx, ny) {
      if (time >= -EPS && time <= limit && (!hit || time < hit.time) && vx * nx + vy * ny < -EPS)
        hit = {time: Math.max(0, time), nx, ny, box};
    }
    const dx = x - clamp(x, l, right), dy = y - clamp(y, t, bottom);
    const distance = Math.hypot(dx, dy);
    if (distance && distance < r) test(0, dx / distance, dy / distance);
    if (vx) {
      const time = ((vx > 0 ? l - r : right + r) - x) / vx;
      const at = y + vy * time;
      if (at >= t && at <= bottom) test(time, -Math.sign(vx), 0);
    }
    if (vy) {
      const time = ((vy > 0 ? t - r : bottom + r) - y) / vy;
      const at = x + vx * time;
      if (at >= l && at <= right) test(time, 0, -Math.sign(vy));
    }
    const a = vx * vx + vy * vy;
    for (const sx of [-1, 1]) for (const sy of [-1, 1]) {
      const u = x - (sx < 0 ? l : right), v = y - (sy < 0 ? t : bottom);
      const dot = u * vx + v * vy;
      const disc = dot * dot - a * (u * u + v * v - r * r);
      if (disc <= 0 || dot >= 0) continue;
      const time = (-dot - Math.sqrt(disc)) / a;
      const nx = (u + vx * time) / r, ny = (v + vy * time) / r;
      if (nx * sx >= 0 && ny * sy >= 0) test(time, nx, ny);
    }
    return hit;
  }

  function create({seed = 42} = {}) {
    let events, remainder, previous, random;
    const g = {width: WIDTH, height: HEIGHT, levelCount: patterns.length,
      launch, pause, restart, collect, step, update,
      drainEvents() { const result = events; events = []; return result; }};
    function emit(type, x = WIDTH / 2, y = HEIGHT / 2, data) {
      events.push({type, x, y, ...data});
    }
    function build() {
      g.bricks = [];
      let next = 0;
      patterns[g.level - 1].forEach((line, row) => {
        [...line].forEach((digit, col) => {
          const hp = Number(digit);
          if (!hp) return;
          random = (Math.imul(random, 1664525) + 1013904223) >>> 0;
          const drop = (g.bricks.length % 7 === 3 || random / 4294967296 < .06) ? kinds[next++ % 3] : null;
          g.bricks.push({x: 27 + col * 76, y: 64 + row * 32, w: 70, h: 25, hp, maxHp: hp, row, col, drop});
        });
      });
      serve();
    }
    function serve() {
      g.status = 'serve';
      g.combo = g.wide = g.slow = 0;
      g.drops = [];
      g.paddle = {x: (WIDTH - BASE) / 2, y: HEIGHT - 44, w: BASE, h: 16, vx: 0};
      g.balls = [{x: WIDTH / 2, y: g.paddle.y - R, r: R, vx: 0, vy: 0}];
    }
    function restart() {
      random = seed >>> 0;
      events = [];
      remainder = g.score = 0;
      g.level = 1;
      g.lives = 3;
      build();
      emit('restart');
    }
    function aim(b, angle, speed) {
      angle = clamp(angle, -1.12, 1.12);
      if (Math.abs(angle) < .12) angle = angle < 0 ? -.12 : .12;
      b.vx = speed * Math.sin(angle);
      b.vy = -speed * Math.cos(angle);
    }
    function launch() {
      if (g.status !== 'serve') return;
      const b = g.balls[0];
      aim(b, (b.x > WIDTH / 2 ? -1 : 1) * .34, 365 + 55 * g.level);
      g.status = 'playing';
      emit('launch', b.x, b.y);
    }
    function pause(on = g.status !== 'paused') {
      if (on && ['serve', 'playing'].includes(g.status)) {
        previous = g.status;
        g.status = 'paused';
        emit('pause');
      } else if (!on && g.status === 'paused') {
        g.status = previous;
        emit('resume');
      }
    }
    function resize(w) {
      const p = g.paddle;
      p.x = clamp(p.x + (p.w - w) / 2, 0, WIDTH - w);
      p.w = w;
    }
    function collect(kind) {
      if (g.status !== 'playing' || !kinds.includes(kind)) return;
      const p = g.paddle;
      emit('pickup', p.x + p.w / 2, p.y, {kind});
      if (kind === 'wide') { g.wide = 12; resize(216); }
      if (kind === 'slow') g.slow = 9;
      if (kind === 'multi') {
        const source = g.balls.find(b => b.y < p.y) || {x: p.x + p.w / 2, y: p.y - R, r: R};
        for (const direction of [-1, 1]) {
          if (g.balls.length >= 7) break;
          const b = {...source};
          aim(b, direction * (.62 + g.balls.length * .05), 365 + 55 * g.level);
          g.balls.push(b);
        }
      }
    }
    function damage(box) {
      const x = box.x + box.w / 2, y = box.y + box.h / 2;
      box.hp--;
      const points = box.hp ? 25 : 100 * Math.min(++g.combo, 10);
      g.score += points;
      emit(box.hp ? 'hit' : 'break', x, y, {row: box.row, hp: box.hp, points, combo: g.combo});
      if (!box.hp && box.drop) {
        g.drops.push({x, y, r: 12, kind: box.drop});
        emit('drop', x, y, {kind: box.drop});
      }
    }
    function move(b) {
      let left = STEP * (g.slow ? .65 : 1);
      const p = g.paddle;
      const damaged = new Set();
      for (let pass = 0; pass < 12 && left > EPS; pass++) {
        let hit;
        function consider(candidate) {
          if (candidate && candidate.time <= left && (!hit || candidate.time < hit.time)) hit = candidate;
        }
        if (b.vx) consider({time: Math.max(0, ((b.vx > 0 ? WIDTH - b.r : b.r) - b.x) / b.vx), nx: -Math.sign(b.vx), ny: 0});
        if (b.vy < 0) consider({time: Math.max(0, (b.r - b.y) / b.vy), nx: 0, ny: 1});
        if (b.vy > 0 && b.y <= p.y) consider(sweep(b, p, left));
        for (const brick of g.bricks) if (brick.hp) consider(sweep(b, brick, left));
        const dt = hit ? hit.time : left;
        b.x += b.vx * dt;
        b.y += b.vy * dt;
        if (!hit) break;
        left -= dt;
        const {nx, ny, box} = hit;
        if (box === p) {
          const offset = (b.x - p.x) * 2 / p.w - 1;
          aim(b, offset * 1.02 + p.vx * .00025, Math.hypot(b.vx, b.vy));
          b.y = p.y - b.r - EPS;
          g.combo = 0;
          emit('paddle', b.x, p.y);
        } else {
          const impulse = 2 * (b.vx * nx + b.vy * ny);
          b.vx -= impulse * nx;
          b.vy -= impulse * ny;
          b.x += nx * EPS;
          b.y += ny * EPS;
          if (!box) emit('wall', b.x, b.y);
          else if (!damaged.has(box)) { damage(box); damaged.add(box); }
        }
      }
    }
    function step({axis = 0, targetX} = {}) {
      if (g.status !== 'playing' && g.status !== 'serve') return;
      const p = g.paddle;
      const delta = Number.isFinite(targetX) ? targetX - p.x - p.w / 2 : axis * 820 * STEP;
      const x = clamp(p.x + clamp(delta, -820 * STEP, 820 * STEP), 0, WIDTH - p.w);
      p.vx = (x - p.x) / STEP;
      p.x = x;
      if (g.status === 'serve') { g.balls[0].x = x + p.w / 2; return; }
      g.wide = Math.max(0, g.wide - STEP);
      g.slow = Math.max(0, g.slow - STEP);
      if (!g.wide && p.w !== BASE) resize(BASE);
      g.drops = g.drops.filter(d => {
        d.y += 185 * STEP;
        if (Math.hypot(d.x - clamp(d.x, p.x, p.x + p.w), d.y - clamp(d.y, p.y, p.y + p.h)) <= d.r) {
          collect(d.kind);
          return false;
        }
        return d.y - d.r < HEIGHT;
      });
      for (const b of g.balls) move(b);
      g.balls = g.balls.filter(b => b.y - b.r < HEIGHT);
      g.bricks = g.bricks.filter(box => box.hp);
      if (!g.bricks.length) {
        if (g.level === g.levelCount) { g.status = 'won'; emit('won'); }
        else { g.level++; build(); emit('level', undefined, undefined, {level: g.level}); }
      } else if (!g.balls.length) {
        g.lives--;
        emit('life', p.x + p.w / 2, p.y, {lives: g.lives});
        if (g.lives) serve();
        else { g.status = 'lost'; emit('lost'); }
      }
    }
    function update(seconds, input) {
      if (!Number.isFinite(seconds) || g.status === 'paused') return;
      remainder += clamp(seconds, 0, .25);
      while (remainder >= STEP - 1e-12) { remainder -= STEP; step(input); }
    }
    restart();
    return g;
  }
  root.NeonEngine = {create, WIDTH, HEIGHT, STEP};
  if (typeof module !== 'undefined' && module.exports) module.exports = root.NeonEngine;
})(globalThis);
