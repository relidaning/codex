const test = require('node:test');
const assert = require('node:assert/strict');
const {create, STEP} = require('./engine.js');

function playing() {
  const g = create({seed: 42});
  g.launch();
  g.drainEvents();
  return g;
}

function place(g, x, y, vx, vy) {
  return Object.assign(g.balls[0], {x, y, vx, vy});
}

function strike(g, brick) {
  place(g, brick.x + brick.w / 2, brick.y + brick.h + g.balls[0].r + 1, 0, -420);
  g.step();
  return g.drainEvents();
}

function advance(g, seconds) {
  for (let i = 0; i < Math.round(seconds / STEP); i++) g.step();
}

test('serve follows the bounded paddle and frame partitioning preserves play', () => {
  const a = create(), b = create();
  for (const g of [a, b]) {
    for (let i = 0; i < 120; i++) g.step({axis: 1, targetX: 0});
    assert.equal(g.paddle.x, 0);
    assert.equal(g.balls[0].x, g.paddle.w / 2);
    g.launch();
    assert.ok(g.balls[0].vy < 0);
  }
  for (let i = 0; i < 60; i++) a.update(1 / 60);
  advance(b, 1);
  assert.deepEqual(a.balls, b.balls);
  assert.deepEqual(a.drainEvents(), b.drainEvents());
});

test('simultaneous ceiling and side wall contact preserves speed and remaining travel', () => {
  const g = playing(), r = g.balls[0].r;
  const b = place(g, r + 1, r + 1, -360, -360);
  g.step();
  assert.deepEqual([b.vx, b.vy], [360, 360]);
  assert.ok(Math.abs(b.x - r - 2) < 1e-5 && Math.abs(b.y - r - 2) < 1e-5);
});

test('moving paddle imparts spin at its center and clears the combo', () => {
  for (const axis of [-1, 1]) {
    const g = playing(), p = g.paddle;
    g.combo = 3;
    const b = place(g, p.x + p.w / 2, p.y - g.balls[0].r - 1, 0, 420);
    g.step({axis});
    assert.ok(b.vy < 0 && axis * b.vx > 0);
    assert.ok(Math.abs(Math.hypot(b.vx, b.vy) - 420) < 1e-6);
    assert.equal(g.combo, 0);
    assert.equal(g.drainEvents()[0].type, 'paddle');
  }
});

function target(g, hp = 1) {
  const brick = {x: 400, y: 300, w: 80, h: 20, hp, maxHp: hp, row: 0, col: 0};
  g.bricks = [brick, g.bricks[0]];
  return brick;
}

test('fast ball crossing a whole brick in one step reflects and damages once', () => {
  const g = playing(), brick = target(g, 2);
  const b = place(g, 440, 340, 0, -9600);
  g.step();
  assert.equal(brick.hp, 1);
  assert.ok(b.vy > 0 && b.y > 340);
});

test('rounded corner rejects a near miss and deflects an oblique impact', () => {
  const g = playing(), brick = target(g), r = g.balls[0].r;
  place(g, brick.x - r, brick.y - r, 240, 240);
  g.step();
  assert.equal(brick.hp, 1);
  const b = place(g, brick.x - r / 2, brick.y - r, 0, 420);
  g.step();
  assert.equal(brick.hp, 0);
  assert.ok(b.vx < 0 && b.vy < 0);
});

test('armored hits score separately and only breaks increase the multiplier', () => {
  const g = playing(), brick = target(g, 2);
  assert.equal(strike(g, brick)[0].type, 'hit');
  assert.deepEqual([brick.hp, g.combo, g.score], [1, 0, 25]);
  assert.equal(strike(g, brick)[0].type, 'break');
  assert.deepEqual([g.combo, g.score], [1, 125]);
  strike(g, target(g));
  assert.deepEqual([g.combo, g.score], [2, 325]);
});

test('a destroyed brick releases a falling pickup which the paddle catches once', () => {
  const g = playing(), brick = target(g);
  brick.drop = 'wide';
  const width = g.paddle.w;
  assert.deepEqual(strike(g, brick).map(e => e.type), ['break', 'drop']);
  const y = g.drops[0].y;
  place(g, 200, 400, 120, 0);
  advance(g, .5);
  assert.ok(g.drops[0].y > y);
  assert.equal(g.paddle.w, width);
  advance(g, 1.5);
  assert.equal(g.drops.length, 0);
  assert.ok(g.paddle.w > width);
  assert.deepEqual(g.drainEvents().filter(e => e.type === 'pickup').map(e => e.kind), ['wide']);
});

test('slow reduces travel and expires independently of wide', () => {
  const g = playing(), width = g.paddle.w;
  const b = place(g, 200, 400, 30, 0);
  g.collect('wide');
  g.collect('slow');
  const duration = g.slow, wideDuration = g.wide;
  advance(g, 1);
  assert.ok(b.x > 200 && b.x < 230);
  advance(g, duration - 1 + STEP);
  assert.equal(g.slow, 0);
  assert.ok(g.paddle.w > width);
  const x = b.x;
  advance(g, wideDuration - duration);
  assert.ok(Math.abs(b.x - x - 30 * (wideDuration - duration)) < 1e-6);
  assert.equal(g.wide, 0);
  assert.equal(g.paddle.w, width);
});

test('only losing the last ball costs a life, including simultaneous misses', () => {
  const g = playing(), lives = g.lives;
  g.collect('multi');
  assert.equal(g.balls.length, 3);
  assert.equal(new Set(g.balls.map(b => b.vx)).size, 3);
  g.balls[0].y = g.height + 50;
  g.step();
  assert.deepEqual([g.balls.length, g.lives, g.status], [2, lives, 'playing']);
  for (const b of g.balls) b.y = g.height + 50;
  g.step();
  assert.deepEqual([g.balls.length, g.lives, g.status], [1, lives - 1, 'serve']);
  assert.equal(g.drainEvents().filter(e => e.type === 'life').length, 1);
});

test('pause freezes input, motion and timers, restart restores the seeded board', () => {
  const g = playing();
  strike(g, target(g));
  g.collect('slow');
  g.pause(true);
  assert.equal(g.status, 'paused');
  const frozen = JSON.stringify(g);
  g.update(.25, {axis: 1});
  g.step({axis: -1});
  assert.equal(JSON.stringify(g), frozen);
  g.pause(false);
  g.step();
  assert.equal(g.status, 'playing');
  assert.ok(g.slow < JSON.parse(frozen).slow);
  g.restart();
  assert.deepEqual(JSON.parse(JSON.stringify(g)), JSON.parse(JSON.stringify(create({seed: 42}))));
});

test('clearing every generated board advances levels and ends in victory', () => {
  const g = create(), lives = g.lives;
  assert.ok(g.levelCount > 1);
  for (let level = 1; level <= g.levelCount; level++) {
    assert.equal(g.level, level);
    assert.equal(g.status, 'serve');
    g.launch();
    const board = [...g.bricks].sort((a, b) => b.y - a.y);
    assert.ok(board.length > 0);
    for (const brick of board) {
      for (let hp = brick.hp; hp > 0; hp--) {
        strike(g, brick);
        assert.equal(brick.hp, hp - 1);
      }
    }
  }
  assert.deepEqual([g.status, g.lives, g.bricks.length], ['won', lives, 0]);
});

test('repeated misses end in loss until restart', () => {
  const g = create(), lives = g.lives;
  for (let i = lives; i > 0; i--) {
    g.launch();
    place(g, 40, g.height, 0, 420);
    advance(g, .1);
    assert.equal(g.lives, i - 1);
  }
  g.launch();
  g.step();
  assert.equal(g.status, 'lost');
  g.restart();
  assert.deepEqual([g.status, g.lives], ['serve', lives]);
});
