// Run with node tests/selected_entries.mjs /path/to/atto-index /path/to/attoc
import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import { mkdtempSync, writeFileSync, rmSync, existsSync } from "node:fs"
import { tmpdir } from "node:os"
import { resolve, join } from "node:path"

const [index, attoc] = process.argv.slice(2).map(p => resolve(p))
assert(index && attoc)
const tmp = mkdtempSync(join(tmpdir(), "atto-selected-"))
const write = (file, data) => writeFileSync(join(tmp, file), data)
const run = (...args) => {
    const result = spawnSync(index, args, { encoding: "utf8" })
    assert.equal(result.status, 0, result.stderr)
    return JSON.parse(result.stdout)
}
const update = (...extra) => run("update", tmp, "--attoc", attoc, ...extra)
const pkg = ["--only-package", "org.demo.db@1.2.3"]
const worker = [...pkg, "--only-namespace", "worker"]
const manifest = (entry, ns = "worker") => write(".atto.pkg.toml",
    `[package]\nname="org.demo.db"\nversion="1.2.3"\n[namespaces]\n${ns}="${entry}"\nreader="reader.atto"\n`)
const source = 'fnc f(int x): int { val s = "a" + "b"; return -x; }\nfnc main(): int { return f(2); }\n'
const overflow = db => run("error", db, "E_INT_OVERFLOW").items.map(
    ({unit,line,col,code,relation}) => [unit,line,col,code,relation])
try {
    manifest("worker.atto")
    write("worker.atto", source)
    write("reader.atto", Buffer.from([255]))
    const first = update(...worker)
    const db = first.database
    assert.equal(first.source_units_checked, 1)
    assert.equal(first.reindexed, 1)
    assert.equal(first.workspace_complete, false)
    assert.equal(run("errors-at", db, "worker.atto", "1").items.length, 2)
    assert.equal(update(...worker).reindexed, 0)
    assert(!existsSync(join(tmp, ".atto/index/static.sqlite")))
    write("reader.atto", source)
    const group = update(...pkg)
    assert.equal(group.reindexed, 2)
    assert.equal(overflow(group.database).length, 2)
    write("worker.atto", source.replace("-x", "x"))
    assert.equal(update(...worker).reindexed, 1)
    assert.deepEqual(overflow(db), [])
    assert.equal(update(...pkg).reindexed, 1)
    write("new.atto", source)
    manifest("new.atto")
    assert.equal(update(...worker).removed, 1)
    const current = overflow(db)
    assert.equal(current[0][0], "new.atto")
    update("--package-scopes", "--force")
    assert.deepEqual(current, overflow(join(tmp, ".atto/index/static.sqlite")).filter(r => r[0] === "new.atto"))
    manifest("new.atto", "writer")
    assert.equal(update(...worker).removed, 1)
    assert.deepEqual(overflow(db), [])
    console.log("Selected namespace, package and clean workspace agree")
} finally {
    rmSync(tmp, { recursive: true, force: true })
}
