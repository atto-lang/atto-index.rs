# Experimental browser workbench

Run from the repository root:

    cargo run --manifest-path web/Cargo.toml -- DB 7421

Use the URL and session token printed locally. This is a draft host-only Axum binary, not yet wired into the top-level CLI, not a production deployment, and not MCP Streamable HTTP. Existing stdio MCP remains unchanged. Both transports call the same typed AQL service; no SQL, browser-controlled DB path or automatic refresh. Index web does not yet support runtime attachments. Host is fixed to IPv4 loopback, no CORS, exact Host/Origin and bearer session checks, embedded assets, 16 KiB HTTP request cap, 8 KiB AQL cap, one blocking worker slot, 10s response deadline and 256 KiB response cap after serialization. The response deadline does not interrupt SQLite; the slot stays occupied until actual work finishes. Pre-materialization resource limits and SQL cancellation are outstanding. Local OS processes and the operator terminal are trusted. Avoid sharing the token.

The browser fixture exercises the real HTML/JS/CSS in Chromium with mocked in-page transport, not the native listener: `python web/assets/test_browser.py` (requires Python Playwright and /usr/bin/chromium). Loopback browser navigation in the execution environment was blocked by policy, so no real HTTP integration was claimed. Rust tests include a finite admission matrix but have not been executed; native dependency lockfile generation, exact-head Rust tests, real HTTP and MCP interoperability remain blocking. No guest runtime dependencies.
