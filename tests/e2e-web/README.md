# The atto-index web console, end to end

Playwright opens the real `atto-index-web` binary in Chromium, Firefox and WebKit, over a database the real
`atto-index` command built from `tests/fixtures/pay.jsonl`.

```bash
npm ci
npm run install:browsers
npm test
```

`ATTO_E2E_BROWSERS=chromium npm test` uses one browser.
