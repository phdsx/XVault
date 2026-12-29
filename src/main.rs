#![windows_subsystem = "windows"]
mod download;
mod library;
mod stream;
use anyhow::{bail, ensure, Context, Result};
use library::*;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Window, WindowBuilder},
};
use wry::{
    http::{Request, Response},
    WebContext, WebView, WebViewBuilder,
};
type Db = Arc<Mutex<Connection>>;
enum EventMsg {
    Action(Value),
    Data(Value),
    Sync(u64, Value),
}
type Proxy = EventLoopProxy<EventMsg>;
fn push(web: &WebView, v: Value) {
    let _ = web.evaluate_script(&format!("window.receive({v})"));
}
fn media(db: &Db, req: Request<Vec<u8>>) -> Result<Response<Vec<u8>>> {
    let id = req.uri().path().trim_start_matches('/');
    let (p, item): (String, String) =
        db.lock()
            .unwrap()
            .query_row("SELECT path,item FROM media WHERE k=?", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
    let m: Item = serde_json::from_str(&item)?;
    let mut f = fs::File::open(p)?;
    let len = f.metadata()?.len();
    ensure!(len > 0, "空文件");
    let mut head = Response::builder().header("Accept-Ranges", "bytes").header(
        "Content-Type",
        match download::ext(&m) {
            "mp4" => "video/mp4",
            "png" => "image/png",
            "webp" => "image/webp",
            _ => "image/jpeg",
        },
    );
    let mut start = 0;
    let mut end = len - 1;
    if let Some((a, b)) = req
        .headers()
        .get("Range")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("bytes="))
        .and_then(|s| s.split_once('-'))
    {
        start = a.parse()?;
        ensure!(start < len, "范围错误");
        end = end.min(b.parse().unwrap_or(end)).min(start + 4194303);
        ensure!(end >= start, "范围错误");
        head = head
            .status(206)
            .header("Content-Range", format!("bytes {start}-{end}/{len}"));
    }
    f.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![];
    f.take(end - start + 1).read_to_end(&mut bytes)?;
    Ok(head.header("Content-Length", bytes.len()).body(bytes)?)
}
fn run() -> Result<()> {
    #[cfg(not(feature = "smoke"))]
    let home = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("未找到本地应用目录")?)
        .join("XVault");
    #[cfg(feature = "smoke")]
    let home = std::env::current_dir()?
        .join("target")
        .join(format!("smoke-{}", std::process::id()));
    fs::create_dir_all(&home)?;
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("instance.lock"))?;
    guard
        .try_lock()
        .context("收藏库已被占用，请检查是否已打开 X 收藏助手")?;
    let db = Arc::new(Mutex::new(open(&home)?));
    #[cfg(feature = "smoke")]
    {
        let lock = db.lock().unwrap();
        lock.execute("UPDATE settings SET root=?", [home.to_string_lossy()])?;
        for (i, kind) in ["photo", "video", "text", "text"].iter().enumerate() {
            let m = Item {
                id: format!("1_{}", i + 1),
                title: "春日配文".into(),
                author: "test".into(),
                date: "2026-01-01".into(),
                thumb: "".into(),
                url: "".into(),
                kind: kind.to_string(),
            };
            ingest(&lock, vec![m.clone()], &mut 10)?;
            if i < 2 {
                let file = std::env::current_dir()?
                    .join("target")
                    .join(format!("title.{}", download::ext(&m)));
                lock.execute(
                    "UPDATE media SET state='done',path=?,bytes=? WHERE k=?",
                    rusqlite::params![file.to_string_lossy(), file.metadata()?.len(), m.id],
                )?;
            }
        }
    }
    let ev = EventLoopBuilder::<EventMsg>::with_user_event().build();
    let proxy = ev.create_proxy();
    let window = WindowBuilder::new()
        .with_window_icon(Some(tao::window::Icon::from_rgba(
            include_bytes!("../ui/icon.rgba").to_vec(),
            64,
            64,
        )?))
        .with_title("X 收藏助手")
        .with_inner_size(LogicalSize::new(1250., 810.))
        .with_min_inner_size(LogicalSize::new(900., 600.))
        .build(&ev)?;
    let mut ctx = WebContext::new(Some(home.join("ui")));
    let mut xctx = WebContext::new(Some(home.join("session")));
    let p = proxy.clone();
    let d = db.clone();
    let builder = WebViewBuilder::new_with_web_context(&mut ctx);
    #[cfg(feature = "smoke")]
    let builder = builder.with_initialization_script(include_str!("../tests/smoke.js"));
    let video_client = download::client()?;
    let feedback = proxy.clone();
    let web = builder
        .with_asynchronous_custom_protocol("vault".into(), move |_, req, reply| {
            if req.uri().path() == "/" {
                reply.respond(
                    Response::builder()
                        .header("Content-Type", "text/html; charset=utf-8")
                        .body(&include_bytes!("../ui/index.html")[..])
                        .unwrap(),
                );
            } else if let Some(key) = req.uri().path().strip_prefix("/stream/") {
                let key = key.to_owned();
                let db = d.clone();
                let c = video_client.clone();
                let feedback = feedback.clone();
                thread::spawn(move || {
                    let res = stream::video(&db, &c, &req).unwrap_or_else(|e| {
                        let msg = if let Some(err) = e.downcast_ref::<reqwest::Error>() {
                            if err.is_timeout() {
                                "网络超时".to_owned()
                            } else {
                                "无法连接视频服务器".to_owned()
                            }
                        } else {
                            e.to_string()
                        };
                        let _ = feedback
                            .send_event(EventMsg::Data(json!({"videoError":key,"message":msg})));
                        Response::builder().status(502).body(vec![]).unwrap()
                    });
                    reply.respond(res);
                });
            } else {
                reply.respond(
                    media(&d, req)
                        .unwrap_or_else(|_| Response::builder().status(404).body(vec![]).unwrap()),
                );
            }
        })
        .with_navigation_handler(|url| {
            url == "http://vault.localhost/" || url == "vault://localhost/"
        })
        .with_url("vault://localhost/")
        .with_ipc_handler(move |req| {
            if let Ok(v) = serde_json::from_str(req.body()) {
                let _ = p.send_event(EventMsg::Action(v));
            }
        })
        .build(&window)?;
    let (tx, rx) = mpsc::channel();
    let d = db.clone();
    let p = proxy.clone();
    thread::spawn(move || {
        if let Err(e) = download::worker(d, p.clone(), rx) {
            let _ = p.send_event(EventMsg::Data(json!({"error":e.to_string()})));
        }
    });
    tx.send(())?;
    if std::env::args().any(|a| a == "--sync") {
        let _ = proxy.send_event(EventMsg::Action(json!({"op":"sync"})));
    }
    let mut login: Option<(WebView, Window)> = None;
    let mut sync = SyncRun::default();
    let mut generation = 0u64;
    ev.run(move |event, target, flow| {
        let _keep_lock = &guard;
        *flow = ControlFlow::Wait;
        let action = || -> Result<()> {
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    window_id,
                    ..
                } => {
                    if window_id == window.id() {
                        *flow = ControlFlow::Exit
                    } else {
                        generation+=1;
                        login = None;
                        let added=sync.added;
                        push(
                            &web,
                            json!({"sync":format!("同步窗口已关闭 · 新增 {added} 项"),"end":true}),
                        );
                    }
                }
                Event::UserEvent(EventMsg::Data(v)) => push(&web, v),
                Event::UserEvent(EventMsg::Sync(session,v)) => {
                    if generation!=session||sync.done{return Ok(())}
                    let added=sync.added;
                    let reached=sync.incremental && sync.overlap && v["progress"]==true;
                    let completed=reached || v["terminal"]==true || (v["emptyEnd"]==true && v["repeated"]==true);
                    if completed {
                        sync.finish(&db.lock().unwrap())?;
                        if reached {
                            if let Some((view,_))=&login {
                                view.evaluate_script("window.__xvaultComplete?.()")?;
                            }
                            push(&web,json!({"sync":format!("增量同步完成 · 检查 {} 批 · 新增 {added} 项",v["pages"]),"end":true}));
                        }
                    }
                    if v["pages"].is_u64(){
                        let summary=json!({
                            "mode":if sync.incremental{"incremental"}else{"full"},
                            "added":added,"checkpointReached":reached,"completed":completed,
                            "lastPosts":v["lastPosts"].as_u64(),
                            "lastEntries":v["lastEntries"].as_u64(),
                            "unavailable":v["unavailable"].as_u64(),
                            "emptyPage":v["emptyPage"].as_bool(),
                            "emptyEnd":v["emptyEnd"].as_bool(),
                            "repeated":v["repeated"].as_bool(),
                            "batches":v["pages"].as_u64(),"posts":v["posts"].as_u64(),"items":v["attachments"].as_u64(),"end":v["terminal"].as_bool(),"more":v["hasNext"].as_bool(),"failed":v["problem"].as_str().is_some_and(|s|!s.is_empty()),"stopped":completed||v["status"].is_string()});
                        let _=fs::write(home.join("sync-summary.json"),summary.to_string());
                        if v["progress"]==true && !completed{
                            push(&web,json!({"sync":format!("已读取第 {} 批 · {} 条书签 · 本次新增 {added} 项",v["pages"],v["posts"])}));
                        }
                    }
                    if let Some(arr) = v.as_array() {
                        let items = arr
                            .iter()
                            .filter_map(|s| serde_json::from_value(s.clone()).ok())
                            .collect();
                        sync.batch(&db.lock().unwrap(),items)?;
                        let added=sync.added;
                        push(&web, json!({"sync":format!("正在同步 · 新增 {added} 项")}));
                    } else if let Some(msg) = v["status"].as_str() {
                        push(
                            &web,
                            json!({"sync":format!("{msg} · 新增 {added} 项"),"end":true}),
                        );
                    }
                }
                Event::UserEvent(EventMsg::Action(v)) => {
                    let op = v["op"].as_str().unwrap_or("");
                    #[cfg(feature = "smoke")]
                    if op == "report" {
                        fs::write("target/report.json", v.to_string())?;
                        *flow = ControlFlow::Exit;
                        return Ok(());
                    }
                    match op {
                        "sync" => {
                            generation+=1;
                            let session=generation;
                            drop(login.take());
                            sync=SyncRun::start(&db.lock().unwrap(),v["full"]==true)?;
                            push(&web,json!({"sync":if sync.incremental{"正在检查新增书签…"}else{"正在核对完整历史…"}}));
                            let w = WindowBuilder::new()
                                .with_title("登录 X · 打开书签页即可同步，关闭此窗口可停止")
                                .with_inner_size(LogicalSize::new(980., 760.))
                                .build(target)?;
                            let p = proxy.clone();
                            let xb=WebViewBuilder::new_with_web_context(&mut xctx);
                            #[cfg(feature="smoke")]
                            let xb=xb.with_initialization_script(r#"if(location.hostname==='x.com')setInterval(()=>{if(document.querySelector('input[autocomplete=username],input[name=text]') || /电子邮箱或用户名|Email or username/i.test(document.body?.innerText))window.ipc.postMessage(JSON.stringify({status:'login-ready'}))},500)"#);
                            let view=xb
                                .with_url("https://x.com/i/bookmarks")
                                .with_initialization_script(include_str!("../ui/sync.js"))
                                .with_ipc_handler(move |req| {
                                    if req.uri().host() == Some("x.com")
                                        && req.body().len() < 8000000
                                    {
                                        if let Ok(v) = serde_json::from_str(req.body()) {
                                            let _ = p.send_event(EventMsg::Sync(session,v));
                                        }
                                    }
                                })
                                .build(&w)?;
                            login = Some((view, w));
                            return Ok(());
                        }
                        "choose" => {
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_title("选择下载位置")
                                .pick_folder()
                            {
                                db.lock().unwrap().execute(
                                    "UPDATE settings SET root=?",
                                    [dir.to_string_lossy()],
                                )?;
                            }
                        }
                        "folder" => {
                            let lock = db.lock().unwrap();
                            let mut dir = PathBuf::from(root(&lock)?);
                            if let Some(id) = v["id"].as_str() {
                                let f: String = lock.query_row(
                                    "SELECT path FROM media WHERE k=?",
                                    [id],
                                    |r| r.get(0),
                                )?;
                                if let Some(parent) = Path::new(&f).parent() {
                                    dir = parent.to_path_buf();
                                }
                            }
                            ensure!(dir.is_absolute(), "无效目录");
                            fs::create_dir_all(&dir)?;
                            std::process::Command::new("explorer.exe")
                                .arg(dir)
                                .spawn()?;
                            return Ok(());
                        }
                        "load" | "refresh" => {}
                        _ => edit(&db.lock().unwrap(), &v)?,
                    }
                    let data = snapshot(&db.lock().unwrap(), op == "load")?;
                    push(&web, data);
                    if op == "download" {
                        tx.send(())?;
                    }
                }
                _ => {}
            }
            Ok(())
        };
        if let Err(e) = action() {
            push(&web, json!({"error":e.to_string()}));
        }
    });
}
fn main() {
    if let Err(e) = run() {
        rfd::MessageDialog::new()
            .set_title("X 收藏助手")
            .set_description(format!("{e:#}"))
            .show();
    }
}
