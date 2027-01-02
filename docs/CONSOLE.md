# Local web console

`atto-index serve` opens a small web page about one index: what is in it, which AI agents are using it, which MCP tools they get, and a place to run queries. With one extra flag it can also refresh the index and disconnect agents.

```sh
atto-index serve --root .                  # look only
atto-index serve --root . --allow-control  # also refresh and disconnect
```

It prints a link such as `http://127.0.0.1:7402/#token=...`. Open that link.

| Flag | Meaning |
| --- | --- |
| `--root DIR` | The workspace. Default `.`, unless `--db` is given. Needed to check freshness and to refresh. |
| `--db PATH` | The index, if it is not `DIR/.atto/index/static.sqlite`. |
| `--port PORT` | Default 7402. `0` picks a free port. |
| `--attach runtime=DB` | Coverage evidence for queries. |
| `--allow-control` | Turns on the two controls below. |
| `--attoc PATH` | The compiler a refresh runs. Default: `ATTOC`, then `attoc` on `PATH`. |

The console also starts when there is no index yet. With `--allow-control` it can make the first one.

## Pages

- **Overview.** Whether the index matches the source files, the number of files, functions, calls, value flows and rejected files, the size and the compiler. The comparison hashes every source file, like `atto-index status`. It runs in the background and takes at most about a twentieth of the time. It compares file content only: it does not notice a changed compiler.
- **Agents.** Connected MCP sessions, their calls, errors and timings. Earlier ones too, if their server kept a history.
- **MCP server.** Every tool with its description, and a ready command and JSON block with the real absolute paths of this binary and workspace.
- **Query.** Typed read-only queries, as in `atto-index aql-preview`.
- **Controls.** Refreshing the index, and how the last refresh ended.

The page asks for new numbers every two seconds while it is visible.

## Controls

Both are off unless the console was started with `--allow-control`. Until then the page shows them disabled, and the server refuses them with status 403.

- **Refresh index** is `atto-index update`. **Force full refresh** is `atto-index update --force`. One runs at a time, in the background. A refresh that fails leaves the index as it was.
- **Disconnect** marks an agent's session. Its MCP server checks the mark before each request. It then answers with JSON-RPC error `-32010` and exits with status 0. An agent that asks nothing keeps running until its next request. The client may start a new server, which is a new session. Disconnect is a convenience, not access control: anyone who can run `atto-index` can connect again.

The browser chooses only between these actions. The workspace, the database and the compiler come from the command line.

## Agent sessions

Each `atto-index serve --mcp` process records one session once its client has finished the MCP handshake. What happens to it is the operator's choice, for each server:

| Flag | While connected | Afterwards |
| --- | --- | --- |
| none | Listed, with its calls | Deleted |
| `--agent-history` | Listed, with its calls | Kept for up to 14 days |
| `--no-agent-log` | Not listed, cannot be disconnected from the console | Nothing to keep |

A server that is killed cannot delete its own session. The page stops showing it, and the next server to record anything deletes it once its last heartbeat is 30 seconds old.

Sessions are in `agents.sqlite` beside `static.sqlite`, or in `NAME.agents.sqlite` beside `NAME.sqlite`. The static index is never written for this.

| Stored | Not stored |
| --- | --- |
| Client name, version and protocol, as the client gave them | Tool arguments |
| Process number, start, last heartbeat, last request and end | Results |
| Whether `--auto-refresh` and `--allow-pr` are on | Error messages |
| For each call: tool name, start, duration, ok or error, reply size | Names of tools that do not exist (`unknown tool` instead) |

Clients choose their own names, so a name is not proof of who it is. Names are cut at 80 characters, and control and text-direction characters are replaced.

- **Connected:** the process exists, its heartbeat is at most 30 seconds old, and it asked something in the last two minutes.
- **Idle:** the same, without a request for two minutes.
- **Gone:** the session ended, the process no longer exists, or the heartbeat stopped. With a history, the page says which.

Heartbeats are written every five seconds. A history holds the newest 200 sessions, for at most 14 days. Every session holds its newest 200 calls. Totals also count the calls that were dropped. Live sessions are never dropped.

To choose the file yourself, set `ATTO_INDEX_SESSIONS_DB` to the same absolute `.sqlite` path for the console and the MCP servers. Use one file per workspace.

Recording happens on a thread of its own. If the file is locked, damaged or cannot be written, the MCP server says so once on stderr and goes on without it. It then cannot be disconnected either. Delete a damaged `agents.sqlite` to start a new one. Recording never creates the index folder, so a server that starts before the first index appears once the folder exists.

## Security

- The server listens on 127.0.0.1 only and checks the exact `Host` of every request.
- Every `/api/` request must be a POST with the exact `Origin`, `Content-Type: application/json` and the token. The token is compared in constant time.
- The token is new each time. To choose it, set `ATTO_WEB_TOKEN` to 32 to 128 letters, digits, `-` or `_`. Anyone who can read your terminal output can use the link until you stop the console.
- The token travels in the part of the link after `#`, which browsers do not send. The page moves it to the tab's session storage and removes it from the address.
- The content security policy allows only the console's own files and no inline script or style. Names and paths are set as text, never as HTML.
- Request headers are limited to 8 KB, bodies to 16 KB, answers to 256 KB and connections to 32.

It is not an HTTP MCP endpoint. Do not expose it to other machines.

## Requests

All are POST with a JSON body and answer with JSON.

| Path | Body |
| --- | --- |
| `/api/overview`, `/api/agents`, `/api/server`, `/api/schema` | `null` |
| `/api/query` | a query string, or `":sessions"` for the live sessions alone |
| `/api/refresh` | `"changed"` or `"all"` |
| `/api/disconnect` | a session `id` from `/api/agents` |

## Tests

```sh
cargo test --locked --test console       # registry, every endpoint, real MCP processes
node tests/web_browser.test.js           # the page's script, without a browser
cd tests/e2e-web && npm ci && npm test   # the page in Chromium, Firefox and WebKit
```

## Verification history

[Open the offline comparison guide](../qualification/README.md) to examine load tests and model checks alongside this console. The `history.html` file shipped in each verification artifact can read several JSON receipts without a running server. Its timings come from isolated test runs.

The setup page includes `atto_index_incident` when the operator attaches a runtime database. Supply a map ID, failing run ID and semantic site ID from the same capture. The result separates observed test hits from possible static callers.
