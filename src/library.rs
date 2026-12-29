use super::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub author: String,
    pub title: String,
    pub kind: String,
    pub url: String,
    pub thumb: String,
    pub date: String,
}
pub fn open(home: &Path) -> Result<Connection> {
    let db = Connection::open(home.join("library.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(8))?;
    db.execute_batch("PRAGMA journal_mode=WAL;
 CREATE TABLE IF NOT EXISTS media(k TEXT PRIMARY KEY, item TEXT,cat TEXT DEFAULT '',state TEXT DEFAULT 'new',path TEXT DEFAULT '',bytes INTEGER DEFAULT 0,msg TEXT DEFAULT '',ord INTEGER,job INTEGER DEFAULT 0);
 CREATE TABLE IF NOT EXISTS categories(name TEXT PRIMARY KEY);
 CREATE TABLE IF NOT EXISTS settings(root TEXT);
 CREATE TABLE IF NOT EXISTS synced(k TEXT PRIMARY KEY);
 UPDATE media SET state='wait' WHERE state='busy';")?;
    if root(&db)?.is_empty() {
        db.execute(
            "INSERT INTO settings VALUES(?)",
            [std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.into())
                .join("Downloads")
                .join("X收藏")
                .to_string_lossy()],
        )?;
    }
    // Seed the first checkpoint only from a verified, complete legacy run.
    let previous = fs::read(home.join("sync-summary.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_default();
    if previous["mode"].is_null()
        && previous["stopped"] == true
        && previous["failed"] == false
        && (previous["end"] == true
            || (previous["emptyEnd"] == true && previous["repeated"] == true))
        && previous["items"].as_u64()
            == Some(db.query_row("SELECT count(*) FROM media", [], |r| r.get(0))?)
    {
        checkpoint(&db)?;
    }
    Ok(db)
}

pub fn checkpoint(db: &Connection) -> Result<()> {
    db.execute("INSERT OR IGNORE INTO synced SELECT k FROM media", [])?;
    Ok(())
}

#[derive(Default)]
pub struct SyncRun {
    pub incremental: bool,
    pub overlap: bool,
    pub done: bool,
    pub added: usize,
    order: i64,
}
impl SyncRun {
    pub fn start(db: &Connection, force: bool) -> Result<Self> {
        Ok(Self {
            incremental: !force
                && db.query_row("SELECT EXISTS(SELECT 1 FROM synced)", [], |r| r.get(0))?,
            order: db.query_row("SELECT coalesce(max(ord),0)+10000000 FROM media", [], |r| {
                r.get(0)
            })?,
            ..Self::default()
        })
    }
    pub fn batch(&mut self, db: &Connection, mut items: Vec<Item>) -> Result<()> {
        if self.done {
            return Ok(());
        }
        if self.incremental {
            let mut known = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM synced WHERE k=?)")?;
            let mut pending = Vec::new();
            let mut tail = std::collections::HashSet::new();
            let mut count = 0;
            for m in items {
                if known.query_row([&m.id], |r| r.get::<_, bool>(0))? {
                    tail.insert(m.id.split('_').next().unwrap_or("").to_owned());
                } else {
                    tail.clear();
                    pending.push(m);
                }
                count += 1;
            }
            // Ignore isolated re-bookmarks, and always ingest an entire mixed batch.
            self.overlap = count > 0 && (pending.is_empty() || tail.len() >= 3);
            items = pending;
        }
        self.added += ingest(db, items, &mut self.order)?;
        Ok(())
    }
    pub fn finish(&mut self, db: &Connection) -> Result<()> {
        checkpoint(db)?;
        self.done = true;
        Ok(())
    }
}
pub fn root(db: &Connection) -> Result<String> {
    Ok(db
        .query_row("SELECT root FROM settings", [], |r| r.get(0))
        .optional()?
        .unwrap_or_default())
}
pub fn valid_url(s: &str, video: bool) -> bool {
    let Ok(u) = reqwest::Url::parse(s) else {
        return false;
    };
    u.scheme() == "https"
        && u.port().is_none()
        && u.username() == ""
        && u.password().is_none()
        && if video {
            u.host_str() == Some("video.twimg.com") && u.path().ends_with(".mp4")
        } else {
            u.host_str() == Some("pbs.twimg.com")
        }
}
pub fn ingest(db: &Connection, items: Vec<Item>, order: &mut i64) -> Result<usize> {
    let tx = db.unchecked_transaction()?;
    let mut n = 0;
    for m in items {
        let Some((pid, idx)) = m.id.split_once('_') else {
            continue;
        };
        if pid.parse::<u64>().is_err()
            || idx.parse::<u8>().is_err()
            || m.id.len() > 25
            || !m.id.chars().all(|c| c.is_ascii_digit() || c == '_')
            || m.title.len() > 200000
            || m.author.len() > 100
            || !matches!(m.kind.as_str(), "photo" | "video" | "gif" | "text")
        {
            continue;
        }
        if !m.thumb.is_empty() && !valid_url(&m.thumb, false)
            || !m.url.is_empty() && !valid_url(&m.url, m.kind != "photo")
        {
            continue;
        }
        let data = serde_json::to_string(&m)?;
        let add = tx.execute(
            "INSERT OR IGNORE INTO media(k,item,ord) VALUES(?,?,?)",
            params![m.id, data, *order],
        )?;
        if add == 0 {
            tx.execute(
                "UPDATE media SET item=?,ord=? WHERE k=? AND (?<>'' OR json_extract(item,'$.url')='')",
                params![data, *order,m.id, m.url],
            )?;
        } else {
            n += 1;
        }
        *order -= 1;
    }
    tx.commit()?;
    Ok(n)
}
pub fn exists(p: &str, size: u64) -> bool {
    size > 0 && fs::metadata(p).is_ok_and(|x| x.is_file() && x.len() == size)
}
pub fn snapshot(db: &Connection, check: bool) -> Result<Value> {
    let mut stmt =
        db.prepare("SELECT k,item,cat,state,path,bytes,msg FROM media ORDER BY ord DESC,rowid")?;
    let mut rows = stmt.query([])?;
    let mut list = vec![];
    while let Some(r) = rows.next()? {
        let mut m: Value = serde_json::from_str(&r.get::<_, String>(1)?)?;
        let mut state: String = r.get(3)?;
        let p: String = r.get(4)?;
        if check && matches!(state.as_str(), "done" | "found" | "lost") {
            let next = if !exists(&p, r.get(5)?) {
                "lost"
            } else if state == "lost" {
                "done"
            } else {
                &state
            };
            if next != state {
                db.execute(
                    "UPDATE media SET state=? WHERE k=?",
                    params![next, r.get::<_, String>(0)?],
                )?;
                state = next.into();
            }
        }
        m["cat"] = json!(r.get::<_, String>(2)?);
        m["state"] = json!(state);
        m["path"] = json!(p);
        m["msg"] = json!(r.get::<_, String>(6)?);
        list.push(m);
    }
    let cats = db
        .prepare("SELECT name FROM categories ORDER BY rowid")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"items":list,"cats":cats,"root":root(db)?}))
}
pub fn edit(db: &Connection, v: &Value) -> Result<()> {
    let op = v["op"].as_str().unwrap_or_default();
    let name = v["cat"].as_str().unwrap_or("").trim();
    let tx = db.unchecked_transaction()?;
    if op == "create" {
        ensure!(
            name != "未分类"
                && !name.is_empty()
                && name.chars().count() <= 32
                && safe(name, 32) == name,
            "请使用有效的分类名称，不能与未分类重名"
        );
        ensure!(
            tx.execute("INSERT OR IGNORE INTO categories VALUES(?)", [name])? > 0,
            "分类已存在"
        );
    } else if op == "remove" {
        tx.execute("DELETE FROM categories WHERE name=?", [name])?;
        tx.execute("UPDATE media SET cat='' WHERE cat=?", [name])?;
    } else {
        if op == "cat" && !name.is_empty() {
            ensure!(
                tx.prepare("SELECT 1 FROM categories WHERE name=?")?
                    .exists([name])?,
                "分类不存在"
            );
        }
        let mut job: i64 =
            tx.query_row("SELECT coalesce(max(job),0) FROM media", [], |r| r.get(0))?;
        for id in v["ids"].as_array().context("请选择内容")? {
            let id = id.as_str().context("无效编号")?;
            match op {
                "cat" => {
                    tx.execute("UPDATE media SET cat=? WHERE k=?", params![name, id])?;
                }
                "mark" => {
                    tx.execute("UPDATE media SET state='manual',msg='' WHERE k=? AND state NOT IN ('busy','done','found')",[id])?;
                }
                "unmark" => {
                    tx.execute(
                        "UPDATE media SET state='new' WHERE k=? AND state='manual'",
                        [id],
                    )?;
                }
                "cancel" => {
                    tx.execute(
                        "UPDATE media SET state='new' WHERE k=? AND state='wait'",
                        [id],
                    )?;
                }
                "download" => {
                    let Some((s, p, b)) = tx
                        .query_row("SELECT state,path,bytes FROM media WHERE k=?", [id], |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, u64>(2)?,
                            ))
                        })
                        .optional()?
                    else {
                        continue;
                    };
                    if matches!(s.as_str(), "manual" | "busy" | "wait") {
                        continue;
                    }
                    if exists(&p, b) {
                        tx.execute(
                            "UPDATE media SET state='done' WHERE k=? AND state!='found'",
                            [id],
                        )?;
                        continue;
                    }
                    if b > 0 && Path::new(&p).exists() {
                        tx.execute("UPDATE media SET state='lost',msg='本地文件大小已变化。请先移走文件再下载。' WHERE k=?",[id])?;
                        continue;
                    }
                    job += 1;
                    tx.execute(
                        "UPDATE media SET state='wait',msg='',job=? WHERE k=?",
                        params![job, id],
                    )?;
                }
                _ => bail!("未知操作"),
            }
        }
    }
    tx.commit()?;
    Ok(())
}
pub fn safe(s: &str, n: usize) -> String {
    let mut t = s
        .chars()
        .take(n)
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches([' ', '.'])
        .to_owned();
    let stem = t
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if t.is_empty()
        || matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4)
    {
        t.insert(0, '_');
    }
    t
}

#[cfg(test)]
mod incremental_tests {
    use super::*;
    fn posts(ids: &[u32]) -> Vec<Item> {
        ids.iter()
            .map(|id| Item {
                id: format!("{id}_1"),
                author: "sample".into(),
                title: "text".into(),
                kind: "text".into(),
                date: String::new(),
                url: String::new(),
                thumb: String::new(),
            })
            .collect()
    }
    #[test]
    fn interrupted_batches_and_rebookmarks() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("xv-increment-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let db = open(&dir)?;
        let mut first = SyncRun::start(&db, false)?;
        assert!(!first.incremental);
        first.batch(&db, posts(&[5, 4, 3, 2, 1]))?;
        first.finish(&db)?;
        edit(&db, &json!({"op":"mark","ids":["5_1"]}))?;
        let mut interrupted = SyncRun::start(&db, false)?;
        interrupted.batch(&db, posts(&[8, 7, 3]))?;
        assert!(!interrupted.overlap);
        let mut retry = SyncRun::start(&db, false)?;
        retry.batch(&db, posts(&[8, 7, 3]))?;
        assert!(!retry.overlap);
        retry.batch(&db, posts(&[6, 5, 4, 2]))?;
        assert!(retry.overlap);
        assert_eq!(retry.added, 1);
        retry.finish(&db)?;
        let mut next = SyncRun::start(&db, false)?;
        next.batch(&db, posts(&[8, 7, 6]))?;
        assert!(next.overlap);
        assert_eq!(next.added, 0);
        let data = snapshot(&db, false)?;
        assert_eq!(data["items"].as_array().unwrap().len(), 8);
        assert_eq!(data["items"][3]["state"], "manual");
        assert!(!SyncRun::start(&db, true)?.incremental);
        drop(db);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
