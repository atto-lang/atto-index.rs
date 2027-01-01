# Local MCP session visibility

Set ATTO_INDEX_SESSIONS_DB in both the web console and each MCP server to the same absolute path ending in .sqlite inside a private directory. Use a fresh file per workspace, separate from the compiler index. Leave it unset to disable reporting. Restart both services, initialize a client and use Refresh connections in the authenticated console.

The table shows up to 64 live stdio client sessions. A name and version come from clientInfo and identify the client by its own report. They confer no authority. The PID identifies the MCP server. Leases renew every five seconds and expire after 30. Reporting failures do not interrupt indexing. A crash may leave an expired row until the next session registers. No request bodies, source, roots or credentials are retained.
