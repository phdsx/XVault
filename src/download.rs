use super::*;
use rusqlite::{params, OptionalExtension};
use std::io::{Read, Write};
use windows::{
    core::{GUID, HSTRING},
    Win32::{Foundation::PROPERTYKEY, System::Com::*, UI::Shell::PropertiesSystem::*},
};
pub fn title(path: &Path, text: &str) -> Result<()> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreFromParsingName(
            &HSTRING::from(path.as_os_str()),
            None,
            GPS_READWRITE,
        )
        .context("open")?;
        let key = PROPERTYKEY {
            fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
            pid: 2,
        };
        let value = StructuredStorage::PROPVARIANT::from(text);
        store.SetValue(&key, &value).context("set")?;
        store.Commit().context("commit")?;
        drop(store);
        let check: IPropertyStore =
            SHGetPropertyStoreFromParsingName(&HSTRING::from(path.as_os_str()), None, GPS_DEFAULT)?;
        ensure!(check.GetValue(&key)?.to_string() == text, "标题未完整保存");
    }
    Ok(())
}
pub fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(15)).timeout(Duration::from_secs(600)).user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36").build()?)
}
pub fn ext(m: &Item) -> &'static str {
    match m.kind.as_str() {
        "text" => "txt",
        "photo" => {
            if m.url.contains(".png") || m.url.contains("format=png") {
                "png"
            } else if m.url.contains("webp") {
                "webp"
            } else {
                "jpg"
            }
        }
        _ => "mp4",
    }
}
fn target(root: &Path, m: &Item, cat: &str) -> PathBuf {
    let folder = root
        .join(if cat.is_empty() { "未分类" } else { cat })
        .join(format!("@{}", safe(&m.author, 24)));
    let len = 213usize.saturating_sub(folder.as_os_str().len()) / 2;
    let name = safe(
        if m.title.is_empty() {
            &m.author
        } else {
            &m.title
        },
        len.clamp(1, 65),
    );
    folder.join(format!("{name}_{}.{}", m.id, ext(m)))
}
fn save(
    c: &reqwest::blocking::Client,
    root: &Path,
    m: &Item,
    cat: &str,
    progress: impl Fn(u64, u64),
) -> Result<(String, PathBuf, u64, String)> {
    let dest = target(root, m, cat);
    let dir = dest.parent().unwrap();
    fs::create_dir_all(dir)?;
    if dest.exists() {
        let meta = dest.metadata()?;
        ensure!(
            meta.is_file() && meta.len() > 0,
            "目标为空文件或目录，请移走后重试"
        );
        return Ok(("found".into(), dest, meta.len(), String::new()));
    }
    let tmp = dir.join(format!(".{}.{}.part.{}", m.id, std::process::id(), ext(m)));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let res = (|| -> Result<_> {
        if m.kind == "text" {
            write!(
                f,
                "{}\r\n\r\n@{} · {}\r\nhttps://x.com/i/status/{}",
                m.title,
                m.author,
                m.date,
                m.id.split('_').next().unwrap()
            )?;
        } else {
            ensure!(
                valid_url(&m.url, m.kind != "photo"),
                "未获取到媒体地址，请重新同步"
            );
            let mut resp = c.get(&m.url).send()?.error_for_status()?;
            let mime = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            ensure!(
                resp.status() == 200
                    && (mime.starts_with(if m.kind == "photo" {
                        "image/"
                    } else {
                        "video/"
                    }) || mime == "application/octet-stream"),
                "媒体响应无效"
            );
            let len = resp.content_length().unwrap_or(0);
            let mut buf = [0u8; 65536];
            let mut total = 0;
            let mut last = std::time::Instant::now();
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n])?;
                total += n as u64;
                if last.elapsed().as_millis() > 350 {
                    progress(total, len);
                    last = std::time::Instant::now();
                }
            }
            ensure!(total > 0 && (len == 0 || len == total), "文件不完整");
        }
        f.sync_all()?;
        drop(f);
        let mut note = String::new();
        if !m.title.is_empty() && m.kind != "text" && title(&tmp, &m.title).is_err() {
            let side = dest.with_extension(format!("{}.txt", ext(m)));
            if !side.exists() {
                fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(side)?
                    .write_all(m.title.as_bytes())?;
            }
            note = "系统未完整写入标题，配文另存为同名 TXT".into();
        }
        let size = tmp.metadata()?.len();
        ensure!(size > 0, "空文件");
        // Publish without replacing an existing file, including on non-NTFS drives.
        use windows::Win32::Storage::FileSystem::MoveFileW;
        unsafe {
            MoveFileW(
                &HSTRING::from(tmp.as_os_str()),
                &HSTRING::from(dest.as_os_str()),
            )?;
        }
        Ok(("done".into(), dest, size, note))
    })();
    if res.is_err() {
        let _ = fs::remove_file(tmp);
    }
    res
}
type Job = (Item, String, PathBuf);
fn next(db: &Connection) -> Result<Option<Job>> {
    let row = db
        .query_row(
            "SELECT item,cat FROM media WHERE state='wait' ORDER BY job LIMIT 1",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((data, cat)) = row {
        let m: Item = serde_json::from_str(&data)?;
        let path = root(db)?.into();
        db.execute("UPDATE media SET state='busy' WHERE k=?", [&m.id])?;
        Ok(Some((m, cat, path)))
    } else {
        Ok(None)
    }
}
pub fn worker(db: Db, proxy: Proxy, rx: std::sync::mpsc::Receiver<()>) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let c = client()?;
    while rx.recv().is_ok() {
        while let Some((m, cat, dir)) = {
            let lock = db.lock().unwrap();
            next(&lock)?
        } {
            let update = |msg: String| {
                let _ =
                    proxy.send_event(EventMsg::Data(json!({"id":m.id,"state":"busy","msg":msg})));
            };
            let mut res = Err(anyhow::anyhow!("未开始"));
            for i in 0..3 {
                update(if i == 0 {
                    "正在下载".into()
                } else {
                    format!("重试 {i}/2")
                });
                res = save(&c, &dir, &m, &cat, |n, l| {
                    update(if l > 0 {
                        format!("{}%", 100 * n / l)
                    } else {
                        format!("{:.1} MB", n as f64 / 1048576.)
                    })
                });
                if res.is_ok() || m.url.is_empty() || i == 2 {
                    break;
                }
                thread::sleep(Duration::from_secs(2 + i * 2));
            }
            let (s, p, b, msg) =
                res.unwrap_or_else(|e| ("error".into(), PathBuf::new(), 0, e.to_string()));
            db.lock().unwrap().execute(
                "UPDATE media SET state=?,path=?,bytes=?,msg=? WHERE k=?",
                params![s, p.to_string_lossy(), b, msg, m.id],
            )?;
            let _ = proxy.send_event(EventMsg::Data(
                json!({"id":m.id,"state":s,"msg":msg,"path":p}),
            ));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles() -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        for ext in ["jpg", "mp4", "png"] {
            let path =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(r"target\title.{ext}"));
            println!("{path:?}");
            {
                let result = title(&path, "春日 · 测试标题 🌸");
                println!("{ext}: {result:?}");
                result?;
            }
        }
        Ok(())
    }
    #[test]
    fn local() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("xv-test-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let db = open(&dir)?;
        let item = Item {
            id: "123_1".into(),
            author: "user".into(),
            title: "海边 / 日落".into(),
            kind: "text".into(),
            date: "".into(),
            url: "".into(),
            thumb: "".into(),
        };
        for n in [1, 0] {
            assert_eq!(ingest(&db, vec![item.clone()], &mut 100)?, n);
        }
        edit(&db, &json!({"op":"create","cat":"照片"}))?;
        for op in ["cat", "mark", "download", "unmark", "download"] {
            edit(&db, &json!({"op":op,"cat":"照片","ids":["123_1"]}))?;
            if op == "mark" {
                assert!(next(&db)?.is_none());
                assert_eq!(ingest(&db, vec![item.clone()], &mut 200)?, 0);
                assert_eq!(snapshot(&db, true)?["items"][0]["state"], "manual");
            }
        }
        let (m, cat, _) = next(&db)?.unwrap();
        assert_eq!(cat, "照片");
        let c = client()?;
        let (_, p, b, _) = save(&c, &dir, &m, &cat, |_, _| {})?;
        assert!(exists(p.to_str().unwrap(), b));
        assert_eq!(save(&c, &dir, &m, &cat, |_, _| {})?.0, "found");
        fs::remove_file(p)?;
        drop(db);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
