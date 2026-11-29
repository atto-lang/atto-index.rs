"use strict";
const byId = id => document.getElementById(id);
let token = "", generation = 0, pending = false, examples = [];
const status = text => { byId("status").textContent = text; };
function reset() {
    generation++; token = ""; examples = []; pending = false;
    byId("run").disabled = true; byId("examples").disabled = true;
    byId("examples").replaceChildren(new Option("Connect to load examples", ""));
    byId("result").textContent = "No query executed.";
}
async function request(path, query) {
    const headers = { Authorization: `Bearer ${token}`, Accept: "application/json" };
    const opts = { headers, cache: "no-store", credentials: "omit", redirect: "error" };
    if (query !== undefined) {
        headers["Content-Type"] = "application/json";
        opts.method = "POST"; opts.body = JSON.stringify({ query });
    }
    const response = await fetch(path, opts);
    if (!response.ok) throw new Error(`Request failed (${response.status})`);
    return response.json();
}
async function connect(value) {
    reset(); const own = generation;
    if (!/^[a-f0-9]{64}$/.test(value)) { status("Invalid session token format."); return; }
    token = value; status("Connecting…");
    try {
        const schema = await request("/api/v1/schema");
        if (own !== generation) return;
        if (!Array.isArray(schema.examples) || !["coverage", "index"].includes(schema.service)) throw new Error("Unsupported schema");
        examples = schema.examples.filter(x => typeof x.label === "string" && typeof x.query === "string");
        byId("title").textContent = schema.service === "coverage" ? "AttoCoverage" : "AttoIndex";
        byId("examples").replaceChildren(...examples.map((x, i) => new Option(x.label, String(i))));
        byId("examples").disabled = !examples.length;
        byId("aql").value = examples[0]?.query || "";
        byId("run").disabled = false; status("Connected • read-only • AQL v0");
    } catch (err) {
        if (own === generation) { reset(); status(String(err.message)); }
    }
}
byId("connect").addEventListener("submit", event => {
    event.preventDefault(); const value = byId("token").value.trim();
    byId("token").value = ""; void connect(value);
});
byId("examples").addEventListener("change", () => {
    const example = examples[Number(byId("examples").value)];
    if (example) byId("aql").value = example.query;
});
byId("query").addEventListener("submit", async event => {
    event.preventDefault(); if (!token || pending) return;
    const own = generation; pending = true; byId("run").disabled = true;
    byId("result").textContent = "Query running…";
    try {
        const result = await request("/api/v1/query", byId("aql").value);
        if (own === generation) byId("result").textContent = JSON.stringify(result, null, 2);
    } catch (err) {
        if (own === generation) byId("result").textContent = String(err.message);
    } finally {
        if (own === generation) { pending = false; byId("run").disabled = false; }
    }
});
const fragment = location.hash.slice(1);
if (fragment) { history.replaceState(null, "", location.pathname); void connect(fragment); }
