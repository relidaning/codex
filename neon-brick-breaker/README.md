# Neon Brick Breaker

Open `index.html` in a modern browser. Keep `engine.js`, `game.js` and `style.css` alongside it. The game runs offline without a server or installation.

Clear all three levels with three lives. You lose a life when the last ball falls past the paddle. Hit the paddle near its edges to steer the rebound. Break several bricks between paddle hits to build a score multiplier up to ×10. The dots on reinforced bricks show remaining hits. Catch falling bonuses for extra balls, a wider paddle or slower play.

| Action | Controls |
| --- | --- |
| Move | Left/right arrows, A/D, mouse or touch drag |
| Launch or resume | Space, Enter, click or tap the board |
| Pause or resume | P or Escape |
| Restart | R |
| Toggle sound | M |

The browser saves your best score locally when storage is available.

## Tests

From this directory, run with Node.js 20 or newer. No packages are required.

```sh
node --check engine.js && node --check game.js
node --test engine.test.cjs smoke.test.cjs
```

The smoke tests run the page scripts in Node's VM with DOM and canvas stubs. Open the game in a browser to check graphics, touch input and sound.
