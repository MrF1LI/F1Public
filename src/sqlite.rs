//! Read-only inspection of private device snapshots using SQLite's safe CLI mode.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};
pub const MAX_SNAPSHOT: usize = 64 * 1024 * 1024;
const ROWS: usize = 50;
#[derive(Clone, Debug, Serialize)]
pub struct Page {
    pub tables: Vec<String>,
    pub table: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub offset: usize,
    pub has_more: bool,
    pub columns_truncated: bool,
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    directory: Arc<tempfile::TempDir>,
    pub page: Page,
}
fn identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
pub fn cli() -> PathBuf {
    std::env::var_os("F1_SQLITE3")
        .map(Into::into)
        .unwrap_or_else(|| "sqlite3".into())
}
fn query(path: &std::path::Path, sql: &str, cancel: &AtomicBool) -> Result<Vec<serde_json::Value>> {
    let args = vec![
        "-batch".into(),
        "-bail".into(),
        "-safe".into(),
        "-readonly".into(),
        "-json".into(),
        "-init".into(),
        "/dev/null".into(),
        path.to_string_lossy().into_owned(),
        format!("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; {sql}"),
    ];
    let bytes = crate::device::process_output(
        &cli(),
        &args,
        cancel,
        Duration::from_secs(10),
        2 * 1024 * 1024,
        "SQLite",
    )
    .context(
        "SQLite preview needs sqlite3 with -safe/-json support; use F1_SQLITE3 to select it",
    )?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(vec![]);
    }
    serde_json::from_slice(&bytes).context(
        "SQLite returned unsupported data; encrypted databases need their own decryption tooling",
    )
}
impl Snapshot {
    pub fn capture(
        mut read: impl FnMut(bool) -> Result<Vec<u8>>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let main = read(false)?;
        let wal = read(true)?;
        ensure!(
            main.starts_with(b"SQLite format 3\0"),
            "Not a plaintext SQLite database"
        );
        ensure!(
            main.len() + wal.len() <= MAX_SNAPSHOT,
            "Combined SQLite database/WAL exceeds 64 MiB"
        );
        ensure!(
            main == read(false)? && wal == read(true)?,
            "Database changed while copying; refresh when the app is idle"
        );
        let directory = Arc::new(tempfile::tempdir()?);
        let path = directory.path().join("database.sqlite");
        std::fs::write(&path, main)?;
        if !wal.is_empty() {
            std::fs::write(directory.path().join("database.sqlite-wal"), wal)?;
        }
        let tables=query(&path,"SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name LIMIT 1001",cancel)?.into_iter().filter_map(|v|v["name"].as_str().map(str::to_owned)).collect::<Vec<_>>();
        ensure!(tables.len() <= 1000, "Database has more than 1000 tables");
        let mut result = Self {
            directory,
            page: Page {
                tables,
                table: String::new(),
                columns: vec![],
                rows: vec![],
                offset: 0,
                has_more: false,
                columns_truncated: false,
            },
        };
        if let Some(table) = result.page.tables.first().cloned() {
            result.load(&table, 0, cancel)?;
        }
        Ok(result)
    }
    pub fn load(&mut self, table: &str, offset: usize, cancel: &AtomicBool) -> Result<()> {
        ensure!(
            self.page.tables.iter().any(|t| t == table),
            "Table not found"
        );
        ensure!(
            offset <= 10_000_000,
            "SQLite row offset exceeds preview limit"
        );
        let path = self.directory.path().join("database.sqlite");
        let info = query(
            &path,
            &format!("PRAGMA table_info({})", identifier(table)),
            cancel,
        )?;
        let all = info
            .iter()
            .filter_map(|v| v["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        let truncated = all.len() > 24;
        let columns = all.into_iter().take(24).collect::<Vec<_>>();
        ensure!(
            !columns.is_empty() && columns.iter().all(|c| c.len() <= 256),
            "Unsupported SQLite columns"
        );
        let expressions=columns.iter().map(|column|{let c=identifier(column);format!("CASE WHEN {c} IS NULL THEN NULL WHEN typeof({c})='blob' THEN '0x'||hex(substr({c},1,128))||CASE WHEN length({c})>128 THEN '…' ELSE '' END ELSE substr(CAST({c} AS TEXT),1,256)||CASE WHEN length(CAST({c} AS TEXT))>256 THEN '…' ELSE '' END END AS {c}")}).collect::<Vec<_>>().join(",");
        let values = query(
            &path,
            &format!(
                "SELECT {expressions} FROM {} LIMIT {} OFFSET {offset}",
                identifier(table),
                ROWS + 1
            ),
            cancel,
        )?;
        let more = values.len() > ROWS;
        let rows = values
            .into_iter()
            .take(ROWS)
            .map(|v| {
                columns
                    .iter()
                    .map(|c| v[c].as_str().map(str::to_owned))
                    .collect()
            })
            .collect();
        self.page = Page {
            tables: self.page.tables.clone(),
            table: table.into(),
            columns,
            rows,
            offset,
            has_more: more,
            columns_truncated: truncated,
        };
        Ok(())
    }
    pub fn navigate(&mut self, table: isize, page: isize, cancel: &AtomicBool) -> Result<()> {
        if self.page.tables.is_empty() {
            return Ok(());
        }
        let index = self
            .page
            .tables
            .iter()
            .position(|t| t == &self.page.table)
            .unwrap_or(0);
        let next = (index as isize + table).rem_euclid(self.page.tables.len() as isize) as usize;
        let offset = if table != 0 {
            0
        } else if page > 0 && self.page.has_more {
            self.page.offset + ROWS
        } else if page < 0 {
            self.page.offset.saturating_sub(ROWS)
        } else {
            self.page.offset
        };
        self.load(&self.page.tables[next].clone(), offset, cancel)
    }
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(512).collect()
}
impl Page {
    pub fn preview_limited(&self) -> bool {
        self.has_more || self.columns_truncated || self.tables.len() > 1
    }
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("SQLite · {} tables · local snapshot", self.tables.len()),
            format!(
                "Table: {} · rows {}–{}{}",
                clean(&self.table),
                self.offset + usize::from(!self.rows.is_empty()),
                self.offset + self.rows.len(),
                if self.has_more { " · more rows" } else { "" }
            ),
            "[ / ] tables · PgUp / PgDn rows · refresh for device changes".into(),
            "Text values: first 256 characters; blobs: first 128 bytes as hex".into(),
        ];
        if self.table.is_empty() {
            lines.push("No user tables".into());
            return lines;
        }
        lines.push(
            self.columns
                .iter()
                .map(|c| format!("{:<24}", clean(c).chars().take(24).collect::<String>()))
                .collect::<Vec<_>>()
                .join(" │ "),
        );
        for row in &self.rows {
            lines.push(
                row.iter()
                    .map(|v| {
                        format!(
                            "{:<24}",
                            v.as_deref().map(clean).unwrap_or_else(|| "NULL".into())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" │ "),
            );
        }
        if self.columns_truncated {
            lines.push("First 24 columns shown".into());
        }
        lines
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    #[test]
    fn wal_snapshot_preserves_typed_values_paging_and_hostile_identifiers() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("source.db");
        let mut child = Command::new(cli())
            .args(["-batch"])
            .arg(&db)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("SQLite preview tests require sqlite3 with -safe/-json support");
        let mut stdin = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        writeln!(stdin,"PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE \"a'quote\" (\"id\" INTEGER,\"double\"\"quote\" TEXT, payload BLOB, absent TEXT); WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<55) INSERT INTO \"a'quote\" SELECT x, 'café', X'00FF', NULL FROM n; CREATE TABLE z(other TEXT); INSERT INTO z VALUES('second');").unwrap();
        // Dot commands need their own line.
        writeln!(stdin, "\n.print ready").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        loop {
            line.clear();
            assert!(output.read_line(&mut line).unwrap() > 0);
            if line.trim() == "ready" {
                break;
            }
        }
        let cancel = AtomicBool::new(false);
        let wal = db.with_file_name("source.db-wal");
        let snapshot = Snapshot::capture(
            |is_wal| Ok(std::fs::read(if is_wal { &wal } else { &db })?),
            &cancel,
        );
        // Ensure fixture resources are reaped even when snapshot validation fails.
        drop(stdin);
        let status = child.wait().unwrap();
        let mut error = String::new();
        use std::io::Read;
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut error)
            .unwrap();
        let mut snapshot =
            snapshot.unwrap_or_else(|e| panic!("{e:#}; fixture status={status}, {error}"));
        assert_eq!(snapshot.page.table, "a'quote");
        assert_eq!(snapshot.page.rows.len(), 50);
        assert!(snapshot.page.has_more);
        assert_eq!(
            snapshot.page.rows[0],
            vec![
                Some("1".into()),
                Some("café".into()),
                Some("0x00FF".into()),
                None
            ]
        );
        snapshot.navigate(0, 1, &cancel).unwrap();
        assert_eq!(snapshot.page.offset, 50);
        assert_eq!(snapshot.page.rows.len(), 5);
        assert!(!snapshot.page.has_more);
        snapshot.navigate(1, 0, &cancel).unwrap();
        assert_eq!(snapshot.page.rows[0][0].as_deref(), Some("second"));
        assert!(snapshot.load("z; DROP TABLE z", 0, &cancel).is_err());
        assert!(snapshot.load("z", 10_000_001, &cancel).is_err());
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(snapshot.navigate(-1, 0, &cancel).is_err());
    }
    #[test]
    fn changing_or_non_sqlite_snapshots_are_rejected_before_query() {
        let cancel = AtomicBool::new(false);
        assert!(Snapshot::capture(|_| Ok(b"encrypted".to_vec()), &cancel).is_err());
        let mut n = 0;
        let error = Snapshot::capture(
            |wal| {
                n += 1;
                let mut bytes = if wal {
                    vec![]
                } else {
                    b"SQLite format 3\0header".to_vec()
                };
                if n > 2 {
                    bytes.push(1)
                }
                Ok(bytes)
            },
            &cancel,
        )
        .unwrap_err();
        assert!(error.to_string().contains("changed while copying"));
    }
}
