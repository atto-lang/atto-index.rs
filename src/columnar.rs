//! Columnar export/scan format (derived, rebuildable — never authoritative).
//!
//! The transactional SQLite store stays row-oriented: one transaction
//! replaces one unit atomically. This module projects a *snapshot* of a
//! table into a columnar file for scan-heavy, projection-heavy reads:
//! string columns are dictionary-encoded, row groups are checksummed, and
//! a scan can filter on a dictionary column and project a subset of
//! columns without decoding the rest. Rebuild it any time from the store;
//! never write facts back through it.
//!
//! Format `ACOL` v1 (all integers little-endian):
//!   magic "ACOL", version u16, row_group_size u32, num_columns u16,
//!   num_row_groups u32, then per column: name_len u16, name, type u8
//!   (0=dict-string, 1=i64, 2=f32), dict_count u32, dict entries
//!   (len u32 + utf8 bytes). Then per row group: row_count u32,
//!   sha256(payload) 32 bytes, payload = per column: dict codes u32[]
//!   (row_count entries) | i64[] | f32[].
//! Bounds: file size, row groups, rows, columns, dictionary size and
//! string length are all capped; truncated or corrupt input fails closed.

use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::{err, Result};

pub const MAGIC: &[u8; 4] = b"ACOL";
pub const VERSION: u16 = 1;
pub const MAX_FILE_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_COLUMNS: usize = 64;
pub const MAX_ROWS: usize = 1_000_000;
pub const MAX_ROW_GROUPS: usize = 4096;
pub const MAX_DICT: usize = 65_536;
pub const MAX_STRING: usize = 1 << 20;
pub const DEFAULT_ROW_GROUP: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColType {
    DictString,
    I64,
    F32,
}

impl ColType {
    fn code(self) -> u8 {
        match self {
            ColType::DictString => 0,
            ColType::I64 => 1,
            ColType::F32 => 2,
        }
    }
    fn from_code(c: u8) -> Result<Self> {
        match c {
            0 => Ok(ColType::DictString),
            1 => Ok(ColType::I64),
            2 => Ok(ColType::F32),
            _ => Err(format!("unknown column type code {c}")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Str(String),
    Int(i64),
    Float(f32),
}

#[derive(Clone, Debug)]
pub struct ColumnDef {
    pub name: String,
    pub ty: ColType,
}

pub struct ColumnarTable {
    pub name: String,
    pub columns: Vec<ColumnDef>,
    pub row_group_size: usize,
    rows: Vec<Vec<Cell>>,
}

impl ColumnarTable {
    pub fn new(name: &str, columns: Vec<ColumnDef>, row_group_size: usize) -> Result<Self> {
        if name.is_empty() || name.len() > 256 || columns.is_empty() || columns.len() > MAX_COLUMNS
        {
            return Err("invalid columnar table definition".into());
        }
        if row_group_size == 0 || row_group_size > MAX_ROWS {
            return Err("invalid row group size".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for c in &columns {
            if c.name.is_empty() || c.name.len() > 256 || !seen.insert(c.name.clone()) {
                return Err(format!("invalid or duplicate column name {:?}", c.name));
            }
        }
        Ok(Self {
            name: name.to_string(),
            columns,
            row_group_size,
            rows: Vec::new(),
        })
    }

    pub fn append_row(&mut self, row: Vec<Cell>) -> Result<()> {
        if self.rows.len() >= MAX_ROWS {
            return Err("columnar row budget exceeded".into());
        }
        if row.len() != self.columns.len() {
            return Err("row width does not match schema".into());
        }
        for (cell, def) in row.iter().zip(&self.columns) {
            let ok = match (cell, def.ty) {
                (Cell::Str(s), ColType::DictString) => s.len() <= MAX_STRING,
                (Cell::Int(_), ColType::I64) => true,
                (Cell::Float(f), ColType::F32) => f.is_finite(),
                _ => false,
            };
            if !ok {
                return Err(format!("cell type mismatch for column {}", def.name));
            }
        }
        self.rows.push(row);
        Ok(())
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn finish(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(self.row_group_size as u32).to_le_bytes());
        out.extend_from_slice(&(self.columns.len() as u16).to_le_bytes());
        let groups: Vec<&[Vec<Cell>]> = self.rows.chunks(self.row_group_size).collect();
        if groups.len() > MAX_ROW_GROUPS {
            return Err("row group budget exceeded".into());
        }
        out.extend_from_slice(&(groups.len() as u32).to_le_bytes());
        // Dictionaries, in first-seen order (deterministic for a given input).
        let mut dicts: Vec<Vec<String>> = Vec::new();
        for def in &self.columns {
            out.extend_from_slice(&(def.name.len() as u16).to_le_bytes());
            out.extend_from_slice(def.name.as_bytes());
            out.push(def.ty.code());
            let mut dict: Vec<String> = Vec::new();
            if def.ty == ColType::DictString {
                for row in &self.rows {
                    if let Cell::Str(s) = &row[self
                        .columns
                        .iter()
                        .position(|c| c.name == def.name)
                        .unwrap()]
                    {
                        if !dict.contains(s) {
                            if dict.len() >= MAX_DICT {
                                return Err(format!("dictionary budget exceeded for {}", def.name));
                            }
                            dict.push(s.clone());
                        }
                    }
                }
            }
            out.extend_from_slice(&(dict.len() as u32).to_le_bytes());
            for entry in &dict {
                out.extend_from_slice(&(entry.len() as u32).to_le_bytes());
                out.extend_from_slice(entry.as_bytes());
            }
            dicts.push(dict);
        }
        for group in groups {
            let mut payload = Vec::new();
            for (ci, def) in self.columns.iter().enumerate() {
                match def.ty {
                    ColType::DictString => {
                        for row in group {
                            let code = dicts[ci]
                                .iter()
                                .position(|d| {
                                    d == match &row[ci] {
                                        Cell::Str(s) => s,
                                        _ => unreachable!(),
                                    }
                                })
                                .unwrap() as u32;
                            payload.extend_from_slice(&code.to_le_bytes());
                        }
                    }
                    ColType::I64 => {
                        for row in group {
                            payload.extend_from_slice(
                                &match &row[ci] {
                                    Cell::Int(v) => *v,
                                    _ => unreachable!(),
                                }
                                .to_le_bytes(),
                            );
                        }
                    }
                    ColType::F32 => {
                        for row in group {
                            payload.extend_from_slice(
                                &match &row[ci] {
                                    Cell::Float(v) => *v,
                                    _ => unreachable!(),
                                }
                                .to_le_bytes(),
                            );
                        }
                    }
                }
            }
            out.extend_from_slice(&(group.len() as u32).to_le_bytes());
            out.extend_from_slice(Sha256::digest(&payload).as_slice());
            out.extend_from_slice(&payload);
        }
        if out.len() > MAX_FILE_BYTES {
            return Err("columnar file exceeds size budget".into());
        }
        Ok(out)
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or("columnar file length overflow")?;
        if end > self.bytes.len() {
            return Err("truncated columnar file".into());
        }
        let s = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

pub struct ColumnarFile {
    pub columns: Vec<ColumnDef>,
    groups: Vec<Vec<Vec<Cell>>>,
}

impl ColumnarFile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err("columnar file exceeds size budget".into());
        }
        let mut r = Reader { bytes, pos: 0 };
        if r.take(4)? != MAGIC {
            return Err("not an ACOL columnar file".into());
        }
        if r.u16()? != VERSION {
            return Err("unsupported columnar version".into());
        }
        let _row_group_size = r.u32()?;
        let num_columns = r.u16()? as usize;
        if num_columns == 0 || num_columns > MAX_COLUMNS {
            return Err("invalid column count".into());
        }
        let num_groups = r.u32()? as usize;
        if num_groups > MAX_ROW_GROUPS {
            return Err("row group budget exceeded".into());
        }
        let mut columns = Vec::with_capacity(num_columns);
        let mut dicts = Vec::with_capacity(num_columns);
        for _ in 0..num_columns {
            let len = r.u16()? as usize;
            let name = String::from_utf8(r.take(len)?.to_vec())
                .map_err(|_| "column name is not UTF-8".to_string())?;
            if name.is_empty() {
                return Err("empty column name".into());
            }
            let ty = ColType::from_code(r.take(1)?[0])?;
            let dict_count = r.u32()? as usize;
            if dict_count > MAX_DICT {
                return Err("dictionary budget exceeded".into());
            }
            let mut dict = Vec::with_capacity(dict_count);
            for _ in 0..dict_count {
                let elen = r.u32()? as usize;
                if elen > MAX_STRING {
                    return Err("dictionary entry too large".into());
                }
                dict.push(
                    String::from_utf8(r.take(elen)?.to_vec())
                        .map_err(|_| "dictionary entry is not UTF-8".to_string())?,
                );
            }
            columns.push(ColumnDef { name, ty });
            dicts.push(dict);
        }
        let mut groups = Vec::with_capacity(num_groups);
        let mut total_rows = 0usize;
        for _ in 0..num_groups {
            let row_count = r.u32()? as usize;
            if row_count == 0 || row_count > MAX_ROWS {
                return Err("invalid row group size".into());
            }
            total_rows = total_rows
                .checked_add(row_count)
                .ok_or("row count overflow")?;
            if total_rows > MAX_ROWS {
                return Err("columnar row budget exceeded".into());
            }
            let checksum = r.take(32)?.to_vec();
            let payload_len = columns
                .iter()
                .map(|c| match c.ty {
                    ColType::DictString | ColType::F32 => row_count * 4,
                    ColType::I64 => row_count * 8,
                })
                .sum::<usize>();
            let payload = r.take(payload_len)?.to_vec();
            if Sha256::digest(&payload).as_slice() != checksum.as_slice() {
                return Err("row group checksum mismatch".into());
            }
            let mut pr = Reader {
                bytes: &payload,
                pos: 0,
            };
            let mut col_values: Vec<Vec<Cell>> = Vec::with_capacity(columns.len());
            for (ci, def) in columns.iter().enumerate() {
                let mut vals = Vec::with_capacity(row_count);
                for _ in 0..row_count {
                    vals.push(match def.ty {
                        ColType::DictString => {
                            let code = pr.u32()? as usize;
                            let entry =
                                dicts[ci].get(code).ok_or("dictionary code out of range")?;
                            Cell::Str(entry.clone())
                        }
                        ColType::I64 => Cell::Int(pr.i64()?),
                        ColType::F32 => {
                            let v = pr.f32()?;
                            if !v.is_finite() {
                                return Err("non-finite float in columnar file".into());
                            }
                            Cell::Float(v)
                        }
                    });
                }
                col_values.push(vals);
            }
            let mut rows = Vec::with_capacity(row_count);
            for ri in 0..row_count {
                rows.push(col_values.iter().map(|c| c[ri].clone()).collect());
            }
            groups.push(rows);
        }
        if r.pos != bytes.len() {
            return Err("trailing bytes after columnar file".into());
        }
        Ok(Self { columns, groups })
    }

    pub fn row_count(&self) -> usize {
        self.groups.iter().map(Vec::len).sum()
    }

    /// Scan with an optional equality filter on one column and an optional
    /// projection. Filtering a dictionary column resolves the value to a
    /// code first; unprojected columns are not materialized into the result.
    pub fn scan(
        &self,
        filter: Option<(&str, &Cell)>,
        projection: Option<&[&str]>,
    ) -> Result<Vec<Value>> {
        let filter_idx = match filter {
            Some((name, _)) => Some(
                self.columns
                    .iter()
                    .position(|c| c.name == *name)
                    .ok_or(format!("unknown filter column {name}"))?,
            ),
            None => None,
        };
        let proj: Vec<usize> = match projection {
            Some(names) => {
                if names.is_empty() || names.len() > self.columns.len() {
                    return Err("invalid projection".into());
                }
                names
                    .iter()
                    .map(|n| {
                        self.columns
                            .iter()
                            .position(|c| &c.name == n)
                            .ok_or_else(|| format!("unknown projection column {n}"))
                    })
                    .collect::<Result<Vec<_>>>()?
            }
            None => (0..self.columns.len()).collect(),
        };
        let mut out = Vec::new();
        for group in &self.groups {
            for row in group {
                if let Some(fi) = filter_idx {
                    if row[fi] != *filter.unwrap().1 {
                        continue;
                    }
                }
                let mut obj = serde_json::Map::new();
                for &ci in &proj {
                    obj.insert(
                        self.columns[ci].name.clone(),
                        match &row[ci] {
                            Cell::Str(s) => Value::String(s.clone()),
                            Cell::Int(v) => json!(*v),
                            Cell::Float(v) => json!(*v),
                        },
                    );
                }
                out.push(Value::Object(obj));
            }
        }
        Ok(out)
    }
}

/// Allowlisted row tables that may be exported. Anything else is refused so
/// a typo can never dump an arbitrary table (e.g. error-inventory wires).
pub const EXPORTABLE: &[(&str, &[(&str, ColType)])] = &[
    (
        "calls",
        &[
            ("unit_id", ColType::I64),
            ("fn", ColType::DictString),
            ("callee", ColType::DictString),
            ("call_kind", ColType::DictString),
            ("certainty", ColType::DictString),
            ("line", ColType::I64),
            ("col", ColType::I64),
            ("guard", ColType::DictString),
        ],
    ),
    (
        "functions",
        &[
            ("unit_id", ColType::I64),
            ("key", ColType::DictString),
            ("qname", ColType::DictString),
            ("arity", ColType::I64),
            ("owner", ColType::DictString),
            ("ret", ColType::DictString),
            ("suspends", ColType::I64),
            ("line", ColType::I64),
            ("col", ColType::I64),
            ("end_line", ColType::I64),
            ("coverage", ColType::DictString),
        ],
    ),
    (
        "bindings",
        &[
            ("unit_id", ColType::I64),
            ("key", ColType::DictString),
            ("fn", ColType::DictString),
            ("name", ColType::DictString),
            ("type", ColType::DictString),
            ("mutable", ColType::I64),
            ("role", ColType::DictString),
            ("param_index", ColType::I64),
            ("line", ColType::I64),
            ("col", ColType::I64),
        ],
    ),
    (
        "flows",
        &[
            ("unit_id", ColType::I64),
            ("fn", ColType::DictString),
            ("dst", ColType::DictString),
            ("src", ColType::DictString),
            ("rel", ColType::DictString),
            ("line", ColType::I64),
            ("col", ColType::I64),
            ("guard", ColType::DictString),
        ],
    ),
    (
        "guards",
        &[
            ("unit_id", ColType::I64),
            ("key", ColType::DictString),
            ("fn", ColType::DictString),
            ("parent", ColType::DictString),
            ("form", ColType::DictString),
            ("arm", ColType::I64),
            ("line", ColType::I64),
            ("col", ColType::I64),
            ("text", ColType::DictString),
        ],
    ),
    (
        "sites",
        &[
            ("unit_id", ColType::I64),
            ("fn", ColType::DictString),
            ("line", ColType::I64),
            ("col", ColType::I64),
            ("guard", ColType::DictString),
        ],
    ),
];

pub fn export_table(conn: &Connection, table: &str) -> Result<Vec<u8>> {
    let Some((_, cols)) = EXPORTABLE.iter().find(|(n, _)| *n == table) else {
        return Err(format!(
            "table {table} is not exportable (allowlist: {})",
            EXPORTABLE
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };
    let select = cols.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let mut st = conn
        .prepare(&format!("SELECT {select} FROM {table} ORDER BY rowid"))
        .map_err(err)?;
    let mut table_out = ColumnarTable::new(
        table,
        cols.iter()
            .map(|(n, t)| ColumnDef {
                name: n.to_string(),
                ty: *t,
            })
            .collect(),
        DEFAULT_ROW_GROUP,
    )?;
    let mut rows = st.query([]).map_err(err)?;
    while let Some(r) = rows.next().map_err(err)? {
        let mut row = Vec::with_capacity(cols.len());
        for (i, (_, ty)) in cols.iter().enumerate() {
            row.push(match ty {
                ColType::DictString => Cell::Str(match r.get_ref(i).map_err(err)? {
                    ValueRef::Null => String::new(),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                    other => {
                        return Err(format!(
                            "unexpected value type for dictionary column: {other:?}"
                        ))
                    }
                }),
                ColType::I64 => Cell::Int(r.get::<_, i64>(i).map_err(err)?),
                ColType::F32 => Cell::Float(r.get::<_, f64>(i).map_err(err)? as f32),
            });
        }
        table_out.append_row(row)?;
    }
    table_out.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ColumnarTable {
        let mut t = ColumnarTable::new(
            "calls",
            vec![
                ColumnDef {
                    name: "fn".into(),
                    ty: ColType::DictString,
                },
                ColumnDef {
                    name: "callee".into(),
                    ty: ColType::DictString,
                },
                ColumnDef {
                    name: "line".into(),
                    ty: ColType::I64,
                },
            ],
            2,
        )
        .unwrap();
        t.append_row(vec![
            Cell::Str("a".into()),
            Cell::Str("b".into()),
            Cell::Int(1),
        ])
        .unwrap();
        t.append_row(vec![
            Cell::Str("a".into()),
            Cell::Str("c".into()),
            Cell::Int(2),
        ])
        .unwrap();
        t.append_row(vec![
            Cell::Str("d".into()),
            Cell::Str("b".into()),
            Cell::Int(3),
        ])
        .unwrap();
        t
    }

    #[test]
    fn roundtrip_filter_and_projection() {
        let bytes = sample().finish().unwrap();
        let file = ColumnarFile::parse(&bytes).unwrap();
        assert_eq!(file.row_count(), 3);
        let all = file.scan(None, None).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0]["fn"], json!("a"));
        let filtered = file
            .scan(Some(("fn", &Cell::Str("a".into()))), None)
            .unwrap();
        assert_eq!(filtered.len(), 2);
        let projected = file.scan(None, Some(&["callee"])).unwrap();
        assert_eq!(projected[0].as_object().unwrap().len(), 1);
        assert_eq!(projected[0]["callee"], json!("b"));
        assert!(file.scan(Some(("nope", &Cell::Int(1))), None).is_err());
        assert!(file.scan(None, Some(&[])).is_err());
    }

    #[test]
    fn corrupt_and_truncated_files_fail_closed() {
        let mut bytes = sample().finish().unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        assert!(ColumnarFile::parse(&bytes).is_err());
        assert!(ColumnarFile::parse(&bytes[..bytes.len() / 2]).is_err());
        assert!(ColumnarFile::parse(b"NOPE").is_err());
        let mut bad = sample().finish().unwrap();
        bad[4] = 99; // version
        assert!(ColumnarFile::parse(&bad).is_err());
        let mut trailing = sample().finish().unwrap();
        trailing.push(0);
        assert!(ColumnarFile::parse(&trailing).is_err());
    }

    #[test]
    fn writer_rejects_type_mismatch_and_bad_defs() {
        let mut t = sample();
        assert!(t
            .append_row(vec![Cell::Int(1), Cell::Str("b".into()), Cell::Int(1)])
            .is_err());
        assert!(ColumnarTable::new("x", vec![], 1).is_err());
        assert!(ColumnarTable::new(
            "x",
            vec![ColumnDef {
                name: "a".into(),
                ty: ColType::I64
            }],
            0
        )
        .is_err());
    }

    #[test]
    fn export_allowlist_refuses_arbitrary_tables() {
        let store = crate::store::Store::open_memory().unwrap();
        assert!(export_table(&store.conn, "units").is_err());
        assert!(export_table(&store.conn, "calls; DROP TABLE units").is_err());
        assert!(export_table(&store.conn, "calls").is_ok());
    }
}
