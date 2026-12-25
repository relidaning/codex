(() => {
  'use strict';
  const $ = id => document.getElementById(id);
  const game = NeonEngine.create();
  const board = $('board'), ctx = board.getContext('2d');
  const colors = ['#ff398e','#ff7845','#ffce3e','#34f5be','#29ceff','#9271ff','#fc56f7','#ff628b'];
  const cyan = '#65faff';
  const coarse = matchMedia('(pointer: coarse)').matches;
  const ended = () => ['won','lost'].includes(game.status);

  // Seven-row arcade lettering, slanted as one wordmark.
  const glyph = {
    N:[17,25,29,31,23,19,17], E:[31,16,16,30,16,16,31], O:[14,17,17,17,17,17,14],
    B:[30,17,17,30,17,17,30], R:[30,17,17,30,20,18,17], I:[31,4,4,4,4,4,31],
    C:[15,16,16,16,16,16,15], K:[17,18,20,24,20,18,17], A:[14,17,17,31,17,17,17]
  };
  const logo = $('logo').getContext('2d');
  logo.transform(1,0,-.22,1,24,6);
  let offset = 0;
  for (const word of ['NEON','BRICK','BREAKER']) {
    const pink = word === 'NEON';
    const ink = logo.createLinearGradient(0,0,0,84);
    ink.addColorStop(0,pink ? '#ffc4f9' : 'white');
    ink.addColorStop(.55,pink ? '#ff48ca' : '#bcfdff');
    ink.addColorStop(1,pink ? '#fe2087' : '#36c3ff');
    for (const letter of word) {
      logo.beginPath();
      glyph[letter].forEach((row,y) => {
        for (let x=0; x<5; x++) if (row & (16 >> x)) logo.rect(offset+x*12,y*12,12.3,12.3);
      });
      logo.fillStyle = ink;
      logo.shadowColor = pink ? '#ae126d' : '#2356b8';
      logo.shadowOffsetY = 5;
      logo.fill();
      offset += 70;
    }
    offset += 27;
  }

  let best = 0, muted = false, audio;
  const storageKey = 'neonBrickBreaker.best';
  try {
    const saved = Number(localStorage.getItem(storageKey));
    if (Number.isSafeInteger(saved) && saved > 0) best = saved;
  } catch {} // Private browsing and file origins can block storage.
  function unlock() {
    if (muted) return;
    try {
      audio ??= new (window.AudioContext || window.webkitAudioContext)();
      if (audio.state === 'suspended') audio.resume().catch(() => {});
    } catch { audio = null; }
  }
  const sounds = {launch:[360,720], wall:[195], paddle:[265,395], hit:[142,121],
    pickup:[520,780,1040], life:[330,220,110], lost:[290,220,146,73],
    level:[440,660,880], won:[392,523,784,1046,1568], pause:[320,240], resume:[240,320]};
  function effect(event) {
    if (!audio || muted || audio.state !== 'running') return;
    const notes = event.type === 'break' ? [460 + Math.min(event.combo,10)*55] : sounds[event.type];
    notes?.forEach((frequency,i) => {
      const start = audio.currentTime + .075*i;
      const osc = audio.createOscillator(), volume = audio.createGain();
      osc.type = event.type === 'wall' ? 'triangle' : 'square';
      osc.frequency.value = frequency;
      volume.gain.setValueAtTime(.03,start);
      volume.gain.exponentialRampToValueAtTime(.0001,start+.115);
      osc.connect(volume).connect(audio.destination);
      osc.start(start);
      osc.stop(start+.12);
    });
  }
  function speaker() {
    const c = $('speaker').getContext('2d');
    c.clearRect(0,0,60,60);
    c.fillStyle = c.strokeStyle = muted ? colors[0] : cyan;
    c.lineWidth = 4;
    c.fill(new Path2D('M4 21H15L29 9V51L15 39H4Z'));
    c.stroke(new Path2D(muted ? 'M37 21L55 39M55 21L37 39' : 'M36 19Q48 30 36 41M44 11Q65 30 44 49'));
    $('sound').ariaLabel = muted ? 'Unmute' : 'Mute';
    $('sound').title = $('sound').ariaLabel + ' (M)';
  }
  speaker();

  let targetX;
  const keys = new Set();
  function action(name) {
    if (name === 'sound') { muted = !muted; speaker(); }
    unlock();
    if (name === 'pause') game.pause();
    if (name === 'restart' || (name === 'play' && ended())) {
      targetX = undefined;
      game.restart();
    } else if (name === 'play') {
      if (game.status === 'paused') game.pause(false);
      else game.launch();
    }
  }
  for (const id of ['pause','restart','sound']) $(id).onclick = e => {
    action(id);
    if (e.detail) e.currentTarget.blur();
  };
  const moveKeys = ['ArrowLeft','ArrowRight','KeyA','KeyD'];
  const actions = {Space:'play',Enter:'play',KeyP:'pause',Escape:'pause',KeyR:'restart',KeyM:'sound'};
  window.addEventListener('keydown', e => {
    if (e.altKey || e.metaKey || e.ctrlKey) return;
    if (e.target.tagName === 'BUTTON' && ['Space','Enter'].includes(e.code)) return;
    if (moveKeys.includes(e.code)) {
      targetX = undefined;
      keys.add(e.code);
      if (!e.repeat) unlock();
    } else if (actions[e.code]) {
      if (!e.repeat) action(actions[e.code]);
    } else return;
    e.preventDefault();
  });
  window.addEventListener('keyup', e => keys.delete(e.code));
  function suspend() {
    keys.clear();
    if (game.status === 'playing') game.pause(true);
  }
  window.addEventListener('blur',suspend);
  document.addEventListener('visibilitychange', () => { if (document.hidden) suspend(); });
  function steer(e) {
    if (!e.isPrimary || game.status === 'paused') return;
    const rect = board.getBoundingClientRect();
    targetX = (e.clientX-rect.left)*game.width/rect.width;
  }
  board.onpointermove = steer;
  board.onpointerdown = e => {
    if (!e.isPrimary || e.button !== 0) return;
    board.setPointerCapture(e.pointerId);
    if (game.status === 'playing') steer(e);
    action('play');
  };

  function gradient(c,y,height,...stops) {
    const fill = c.createLinearGradient(0,y,0,y+height);
    stops.forEach((color,i) => fill.addColorStop(i/(stops.length-1),color));
    return fill;
  }
  // Cache the skyline and perspective grid at the current device resolution.
  const sky = document.createElement('canvas');
  function resize() {
    const scale = Math.min(3,Math.ceil(board.clientWidth*devicePixelRatio/3)*3/960 || 1);
    sky.width = board.width = 960*scale;
    sky.height = board.height = 640*scale;
    ctx.setTransform(scale,0,0,scale,0,0);
    const c = sky.getContext('2d');
    c.scale(scale,scale);
    c.fillStyle = gradient(c,0,640,'#080a23','#151033','#481c58','#090c22');
    c.fillRect(0,0,960,640);
    for (let i=1; i<200; i++) {
      c.fillStyle = i%6 ? '#cccaff55' : '#ffffff99';
      c.fillRect(i*313%960,i*i*73%449,1+i%2,1+i%2);
    }
    c.save();
    c.beginPath(); c.arc(480,418,113,0,Math.PI*2); c.clip();
    c.fillStyle = gradient(c,305,154,'#ff996a80','#fc178836');
    c.fillRect(360,305,240,53);
    for (let i=0; i<8; i++) c.fillRect(360,361+i*14,240,11-i);
    c.restore();
    for (let layer=0; layer<2; layer++) {
      c.beginPath(); c.moveTo(0,460);
      for (let x=0; x<=960; x+=40) {
        const rise = Math.abs(x-480)/480;
        c.lineTo(x,449-rise*(97+45*Math.sin(x*3.7+layer)-layer*50));
      }
      c.lineTo(960,460); c.closePath();
      c.fillStyle = layer ? '#11102d' : '#241542'; c.fill();
      c.strokeStyle = '#a163ee66'; c.stroke();
    }
    c.fillStyle = gradient(c,460,180,'#24143f','#080c24','#0c102e');
    c.fillRect(0,460,960,180);
    c.strokeStyle = '#8058ff40'; c.beginPath();
    for (let i=-18; i<=18; i++) { c.moveTo(480+i*28,460); c.lineTo(480+i*118,640); }
    for (let y=460; y<640; y+=7+(y-460)*.32) { c.moveTo(0,y); c.lineTo(960,y); }
    c.stroke();
  }
  resize();
  window.addEventListener('resize',resize);
  function glow(color,blur=0) { ctx.shadowColor = color; ctx.shadowBlur = blur*board.width/960; }
  function box(x,y,w,h,r,fill) {
    ctx.fillStyle = fill; ctx.beginPath(); ctx.roundRect(x,y,w,h,r); ctx.fill();
  }
  function label(text,x,y,size,color='#fff') {
    ctx.fillStyle = color;
    ctx.font = `bold ${size}px monospace`;
    ctx.textAlign = 'center'; ctx.textBaseline = 'middle'; ctx.fillText(text,x,y);
  }
  function brick({x,y,w,h,row,hp,maxHp}) {
    const color = colors[row];
    glow(color+'88',9);
    box(x,y,w,h,5,color);
    glow('transparent');
    box(x+1,y+1,w-2,h-2,4,gradient(ctx,y,h,'#ffffffa0',color,'#00012978'));
    box(x+4,y+2,w-8,2,1,'#ffffff99');
    box(x+4,y+h-4,w-8,2,1,'#08032044');
    if (maxHp > 1) for (let i=0;i<maxHp;i++) {
      const cx = x+w/2+(i-(maxHp-1)/2)*14;
      box(cx-5,y+8,10,10,3,'#130f39b0');
      if (i<hp) box(cx-3,y+10,6,6,2,'white');
    }
  }
  let particles = [];
  function events() {
    for (const e of game.drainEvents()) {
      effect(e);
      if (e.type === 'restart') particles = [];
      const count = {break:18,hit:7,paddle:6,pickup:24}[e.type] || 0;
      for (let i=0;i<count;i++) {
        const angle = Math.random()*Math.PI*2, speed = 45+Math.random()*240;
        particles.push({x:e.x,y:e.y,vx:Math.cos(angle)*speed,vy:Math.sin(angle)*speed,
          color:colors[e.row] || cyan,life:.45,size:2+Math.random()*5});
      }
    }
    if (game.score>best) {
      best = game.score;
      try { localStorage.setItem(storageKey,String(best)); } catch {}
    }
  }
  function hud() {
    const values = {score:String(game.score).padStart(6,'0'),best:String(best).padStart(6,'0'),
      level:`0${game.level}/0${game.levelCount}`,combo:`×${game.combo}`,lives:'♥'.repeat(Math.max(0,game.lives)) || '0'};
    for (const [key,value] of Object.entries(values)) if ($(key).textContent !== value) $(key).textContent = value;
    const paused = game.status === 'paused';
    const button = $('pause');
    const name = paused ? 'Resume' : 'Pause';
    if (button.getAttribute('aria-label') !== name) {
      button.setAttribute('aria-label',name); button.title = name+' (P)';
      button.firstElementChild.textContent = paused ? '▶' : 'Ⅱ';
    }
    button.disabled = ended();
  }
  function draw(dt) {
    ctx.drawImage(sky,0,0,960,640);
    game.bricks.forEach(brick);
    if (game.wide) label(`↔ WIDE ${game.wide.toFixed(1)}s`,155,31,26,colors[0]);
    if (game.slow) label(`◷ SLOW ${game.slow.toFixed(1)}s`,805,31,26,colors[2]);
    if (game.balls.length>1) label(`● MULTI ×${game.balls.length}`,480,31,26,cyan);
    for (const p of particles) {
      p.life -= dt; p.x += p.vx*dt; p.y += p.vy*dt; p.vy += 420*dt;
      ctx.globalAlpha = Math.max(0,p.life/.45);
      box(p.x,p.y,p.size,p.size,1,p.color);
    }
    ctx.globalAlpha = 1;
    particles = particles.filter(p=>p.life>0);
    for (const {x,y,kind} of game.drops) {
      const color = {wide:colors[0],multi:cyan,slow:colors[2]}[kind];
      glow(color,12); box(x-24,y-16,48,32,16,color); glow('transparent');
      box(x-21,y-13,42,26,13,'#101530');
      if (kind === 'multi') for (const dx of [-11,0,11]) box(x+dx-4,y-4,8,8,4,color);
      else label(kind === 'wide' ? '↔' : '◷',x,y,25,color);
    }
    const {x,y,w,h} = game.paddle;
    glow(cyan,16); box(x,y,w,h,8,gradient(ctx,y,h,'white',cyan,'#0878ce')); glow('transparent');
    for (const dx of [0,w-18]) box(x+dx,y,18,h,7,colors[0]);
    box(x+w/2-16,y+5,32,5,2,'white');
    for (const b of game.balls) {
      for (let i=10;i>0;i--) {
        const r = b.r*(1-i/12);
        box(b.x-b.vx*i*.009-r,b.y-b.vy*i*.009-r,2*r,2*r,r,'#56ebff40');
      }
      glow(cyan,16); box(b.x-b.r,b.y-b.r,b.r*2,b.r*2,b.r,'white'); glow('transparent');
    }
    if (game.status === 'playing') return;
    const serve = game.status === 'serve';
    if (!serve) {
      box(0,0,960,640,10,'#060724c9');
      label({paused:'PAUSED',lost:'GAME OVER',won:'YOU WIN'}[game.status],480,280,68);
      label(`LEVEL ${game.level}   •   SCORE ${game.score}`,480,348,27,colors[0]);
    }
    const verb = serve ? 'LAUNCH' : ended() ? 'RESTART' : 'RESUME';
    const prompt = (coarse ? 'TAP' : 'SPACE / CLICK')+' TO '+verb;
    const width = prompt.length*16+54;
    box(480-width/2,390,width,56,14,'#080e28ed');
    ctx.strokeStyle = cyan; ctx.lineWidth = 2; ctx.stroke();
    label(prompt,480,419,26,cyan);
  }
  let previous = performance.now();
  function frame(now) {
    const dt = Math.min(.05,(now-previous)/1000);
    previous = now;
    const axis = Number(keys.has('ArrowRight') || keys.has('KeyD')) - Number(keys.has('ArrowLeft') || keys.has('KeyA'));
    game.update(dt,{axis,targetX});
    events(); hud(); draw(game.status === 'paused' ? 0 : dt);
    requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);
})();
