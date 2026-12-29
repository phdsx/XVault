(() => {
  if (location.hostname !== "x.com" || top !== self) return;
  const send = (v) => window.ipc.postMessage(JSON.stringify(v));
  const seen = new Map(),
    full = new Set();
  const legacyPage = () => /^\/i\/bookmarks\/?$/.test(location.pathname);
  const historyPage = () => /^\/i\/history\/?$/.test(location.pathname);
  const active = () => legacyPage() || (historyPage() &&
    [...document.querySelectorAll('main [role="region"][aria-label], main [role="tab"][aria-selected=true],main h2')].some(el =>
      /^(?:时间线[：:]\s*书签|Timeline:\s*Bookmarks|書籤|書籤時間軸|Bookmarks|书签)$/i.test(el.getAttribute('aria-label') || el.innerText?.trim() || '')));
  let lastPosts=0, lastEntries=0, emptyPage=false, unavailable=0, lastCursor='', repeated=false, emptyEnd=false;
  let pages=0, terminal=false, problem="", hasNext=false, pageReady=false, stall=0;
  const summary=()=>({pages,posts:full.size,attachments:seen.size,lastPosts,lastEntries,emptyPage,unavailable,repeated,emptyEnd,terminal,hasNext,problem});
  const report=status=>send({...summary(),status});
  function fail(reason){problem=reason;paused=true;report(reason)}
  let caughtUp=false;
  window.__xvaultComplete=()=>{
    caughtUp=true;paused=true;finished=true;
    if(notice)notice.textContent="已同步到上次位置 · 增量同步完成";
    if(button)button.textContent="完成";
  };
  let idleTicks = 0,
    paused = false,
    bar,
    button,
    notice,
    finished = false;
  function emit(items) {
    const batch = [];
    for (const m of items) {
      if (!/^\d+_\d+$/.test(m.id)) continue;
      const prev = seen.get(m.id);
      if (prev && (prev.url || !m.url)) continue;
      seen.set(m.id, m);
      batch.push(m);
      idleTicks = 0;
    }
    if (batch.length) send(batch);
  }
  function parse(data) {
    if (caughtUp || (!legacyPage() && !historyPage())) return;
    if(data?.errors?.length && !data.data)return fail("X 返回错误，请稍后重试");
    let bottom=false,stop=false,entries=false,cursor="",nonCursor=0;
    const before=full.size;
    const items = [];
    function visit(x) {
      if (!x || typeof x !== "object") return;
      if(x.cursorType==="Bottom" && x.value){bottom=true;cursor=x.value;}
      if(x.type==="TimelineTerminateTimeline" && x.direction==="Bottom")stop=true;
      if(x.type==="TimelineAddEntries" && Array.isArray(x.entries)){
        entries=true;
        for(const e of x.entries){
          if(e.content?.cursorType || e.entryId?.startsWith("cursor-"))continue;
          nonCursor++;
          if(e.entryId?.startsWith("tweet-")){
            const raw=e.content?.itemContent?.tweet_results?.result;
            if(!(raw?.tweet||raw)?.legacy)unavailable++;
          }
        }
      }
      if (x.tweet_results?.result) {
        const t = x.tweet_results.result.tweet || x.tweet_results.result,
          l = t.legacy;
        if (!l || !t.rest_id) return;
        full.add(t.rest_id);
        const user = t.core?.user_results?.result;
        const author =
          user?.core?.screen_name || user?.legacy?.screen_name || "unknown";
        const media = l.extended_entities?.media || l.entities?.media || [];
        let title =
          t.note_tweet?.note_tweet_results?.result?.text || l.full_text || "";
        for (const a of media) if (a.url) title = title.replace(a.url, "");
        title = title
          .replace(/&amp;/g, "&")
          .replace(/&lt;/g, "<")
          .replace(/&gt;/g, ">")
          .trim();
        const date = isNaN(Date.parse(l.created_at))
          ? ""
          : new Date(l.created_at).toISOString().slice(0, 10);
        (media.length ? media : [null]).forEach((a, i) => {
          const kind = !a
            ? "text"
            : a.type === "photo"
              ? "photo"
              : a.type === "animated_gif"
                ? "gif"
                : "video";
          const thumb = a?.media_url_https || "";
          const url =
            kind === "photo"
              ? thumb + ":orig"
              : a?.video_info?.variants
                  ?.filter((v) => v.content_type === "video/mp4")
                  .sort((a, b) => (b.bitrate || 0) - (a.bitrate || 0))[0]
                  ?.url || "";
          items.push({
            id: t.rest_id + "_" + (i + 1),
            author,
            title,
            date,
            kind,
            thumb,
            url,
          });
        });
        return;
      }
      for (const v of Object.values(x)) visit(v);
    }
    visit(data?.data);
    emit(items);
    if(!entries && !stop && !items.length) return;
    lastPosts=full.size-before;
    lastEntries=nonCursor;
    repeated=!!cursor && cursor===lastCursor;
    lastCursor=cursor;
    emptyPage=entries && nonCursor===0 && items.length===0 && !data?.errors?.length;
    pages++;hasNext=bottom;stall=0;
    terminal=!data?.errors?.length && (stop || (emptyPage && !bottom && pages>1));
    pageReady=true;
    idleTicks=0;
    if (terminal) {finished=paused=true;report("X 已返回书签末页");}
    else send({...summary(),progress:true});
  }
  const matches = (url) => /\/Bookmarks?(?:All|Timeline|TimelineV2)?(?:\?|$)/i.test(url);
  const open = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, url, ...args) {
    if (matches(url))
      this.addEventListener(
        "load",
        () => {
          if(this.status>=400)return fail(this.status===429?"X 请求频率受限，请稍后重试":"书签请求失败 HTTP "+this.status);
          try {
            parse(
              this.responseType === "json"
                ? this.response
                : JSON.parse(this.responseText),
            );
          } catch {}
        },
        { once: true },
      );
    return open.call(this, method, url, ...args);
  };
  const fetch0 = window.fetch;
  window.fetch = async function (...args) {
    const resp = await fetch0.apply(this, args);
    if(matches(resp.url)&&!resp.ok)fail("书签请求失败 HTTP "+resp.status);
    else if (matches(resp.url))
      resp
        .clone()
        .json()
        .then(parse)
        .catch(() => {});
    return resp;
  };
  function scan() {
    const items = [];
    for (const a of document.querySelectorAll("article[data-testid=tweet]")) {
      const time = a.querySelector("time"),
        match = time?.closest("a")?.pathname.match(/^\/(\w+)\/status\/(\d+)/);
      if (
        !match ||
        full.has(match[2]) ||
        a.querySelector("[data-testid=placementTracking]")
      )
        continue;
      const [, author, pid] = match,
        title = a.querySelector("[data-testid=tweetText]")?.innerText || "",
        date = time.dateTime.slice(0, 10);
      const nodes = [
        ...a.querySelectorAll(
          'img[src*="pbs.twimg.com/media/"],video,[data-testid=videoPlayer] img[src*="twimg.com"]',
        ),
      ];
      if (!nodes.length && a.querySelector("[data-testid=videoPlayer]"))
        continue;
      (nodes.length ? nodes : [null]).forEach((el, i) => {
        let thumb = el?.poster || el?.src || "",
          url = "",
          kind = !el ? "text" : thumb.includes("/media/") ? "photo" : "video";
        if (kind === "photo") {
          const u = new URL(thumb);
          u.searchParams.set("name", "orig");
          url = u.href;
        }
        if (kind === "video" && el.src?.startsWith("https://video.twimg.com/"))
          url = el.src;
        if (thumb.startsWith("blob:")) thumb = "";
        items.push({
          id: pid + "_" + (i + 1),
          author,
          title,
          date,
          kind,
          url,
          thumb,
        });
      });
    }
    emit(items);
  }
  setInterval(() => {
    if (
      location.pathname === "/home" &&
      document.querySelector('a[href="/i/bookmarks"],a[href="/i/history"]')
    ) {
      location.replace("https://x.com/i/bookmarks");
      return;
    }
    if (!active() || !document.body) {
      bar?.remove();
      bar = null;
      return;
    }
    if (!bar) {
      idleTicks = 0;
      finished = paused = caughtUp || terminal || !!problem;
      bar = document.createElement("div");
      bar.style.cssText =
        "position:fixed;z-index:2147483647;bottom:20px;left:18px;background:#192338;color:white;padding:12px 16px;font:14px system-ui;border-radius:14px;box-shadow:0 4px 32px #0005";
      notice = document.createElement("span");
      button = document.createElement("button");
      button.style.cssText =
        "border:none;border-radius:6px;margin-left:12px;padding:6px 12px;background:#69e1bc;cursor:pointer";
      button.onclick = () => {
        if(caughtUp)return;
        if(terminal){return;}
        if(problem){location.reload();return;}
        emptyEnd=false;stall=0;paused = !paused;
        finished = false;
        idleTicks = 0;
        if (paused) report("已暂停");
      };
      bar.append(notice, button);
      document.body.append(bar);
    }
    if(caughtUp){
      notice.textContent="增量同步完成 · 已检查 "+pages+" 批";
      button.hidden=true;
      return;
    }
    if (!paused) {
      if(!pages)scan();
      // Do not time out while traversing a long page or while WebView timers are suspended.
      const scroller = document.scrollingElement;
      const bottom = !scroller || scroller.scrollTop + innerHeight >= scroller.scrollHeight - 8;
      if(pageReady && pages && hasNext && scroller && scroller.scrollHeight>innerHeight){
        // Advance the X timeline by a full loaded batch, letting X fetch the next page.
        pageReady=false;
        window.scrollTo(0,scroller.scrollHeight);
      } else if (seen.size && !bottom) {
        idleTicks = 0;
        window.scrollBy(0, Math.max(360, innerHeight * 0.85));
      } else if(++idleTicks>=12 && hasNext && stall<2){
        stall++;idleTicks=0;window.scrollBy(0,-innerHeight);
      } else if (idleTicks >= 12) {
        paused = finished = true;
        emptyEnd=emptyPage && full.size>0;
        if(emptyEnd)report("X 返回空页，重试后无新书签 · 已读取 "+full.size+" 条");
        else report(seen.size ? "页面暂无新内容，尚未确认末页" : "未读到书签，请检查登录或网络");
      }
    }
    notice.textContent =
      "X 收藏助手 · 第 "+pages+" 批 · 已读取 " +
      seen.size +
      " 项" +
      (terminal?" · 已到末页":emptyEnd?" · 已读至空页":problem?" · "+problem:finished ? " · 暂无新内容" : "");
    button.hidden=terminal;
    button.textContent = terminal||problem?"重新同步":paused ? "继续同步" : "暂停";
  }, 1550);
})();
