# The atto-index web consoles, end to end

Playwright opens the real programs in Chromium, Firefox and WebKit, over a database the real `atto-index`
command built from `tests/fixtures/pay.jsonl`. `console.e2e.mjs` covers the console of `atto-index serve`,
with real `serve --mcp` processes as its agents. `index.e2e.mjs` covers the separate `atto-index-web` binary.

```bash
npm ci
npm run install:browsers
npm test
```

`ATTO_E2E_BROWSERS=chromium npm test` uses one browser.
