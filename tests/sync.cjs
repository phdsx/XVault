const vm = require("node:vm"),
  fs = require("node:fs"),
  assert = require("node:assert/strict");
let result = [];
const win = {
  ipc: {
    postMessage(s) {
      const v=JSON.parse(s);if(Array.isArray(v))result.push(...v);
    },
  },
};
class XHR {
  open() {}
  addEventListener(_, f) {
    this.load = f;
  }
}
const context = {
  window: win,
  top: win,
  self: win,
  location: { hostname: "x.com", pathname: "/i/history" },
  XMLHttpRequest: XHR,
  setInterval() {},
};
vm.runInNewContext(fs.readFileSync("ui/sync.js", "utf8"), context);
const media = [
  {
    type: "photo",
    url: "https://t.co/s",
    media_url_https: "https://pbs.twimg.com/media/demo.jpg",
  },
  {
    type: "video",
    media_url_https: "https://pbs.twimg.com/vid.jpg",
    video_info: {
      variants: [
        {
          content_type: "video/mp4",
          bitrate: 20,
          url: "https://video.twimg.com/low.mp4",
        },
        {
          content_type: "video/mp4",
          bitrate: 300,
          url: "https://video.twimg.com/high.mp4",
        },
      ],
    },
  },
];
const post = {
  rest_id: "111",
  core: { user_results: { result: { core: { screen_name: "name" } } } },
  legacy: {
    full_text: "标题 &amp; 测试 https://t.co/s",
    extended_entities: { media },
  },
};
const req = new XHR();
req.open("GET", "https://x.com/i/api/graphql/example/Bookmarks?variables={}");
req.responseText = JSON.stringify({
  data: {
    entries: [
      { tweet_results: { result: post } },
      {
        tweet_results: {
          result: { rest_id: "222", legacy: { full_text: "文字" } },
        },
      },
    ],
  },
});
req.load();
req.load();
assert.equal(result.length, 3);
assert.equal(result[0].title, "标题 & 测试");
assert.equal(result[0].author, "name");
assert.equal(result[0].id, "111_1");
assert.equal(result[1].id, "111_2");
assert.equal(result[1].url, "https://video.twimg.com/high.mp4");
assert.equal(result[2].kind, "text");
console.log("Sync fixture passed");
let step, scrolls = 0, selected = "书签";
const doc = {
  body:{append(){}},
  scrollingElement:{scrollTop:0,scrollHeight:50000},
  querySelectorAll(selector){
    return selector.startsWith("main") ? [{getAttribute:()=>selected}] : [];
  },
  createElement(){return {style:{},append(){},remove(){}}}
};
const updates=[];
const tab = {ipc:{postMessage:s=>updates.push(JSON.parse(s))},scrollBy(){scrolls++}};
class Request {open(){} addEventListener(_,cb){this.load=cb}}
vm.runInNewContext(fs.readFileSync("ui/sync.js","utf8"),{
 window:tab,top:tab,self:tab,document:doc,innerHeight:700,location:context.location,
 XMLHttpRequest:Request,setInterval(cb){step=cb}
});
const request = new Request();
request.open("GET","https://x.com/i/api/graphql/fixture/Bookmarks");
request.responseText=req.responseText;request.load();
for(let i=0;i<25;i++)step();
assert.equal(scrolls,25);
selected="喜欢";step();assert.equal(scrolls,25);
selected="书签";doc.scrollingElement.scrollTop=49300;
for(let i=0;i<13;i++)step();
assert.ok(updates.at(-1).status.includes("暂无新内容"));
console.log("History tab, scrolling and idle pause passed");
request.responseText=JSON.stringify({data:{instructions:[{type:"TimelineAddEntries",entries:[{content:{cursorType:"Bottom",value:"next"}}]}]}});
request.load();
assert.equal(updates.at(-1).hasNext,true);
assert.equal(updates.at(-1).terminal,false);
request.responseText=JSON.stringify({data:{instructions:[{type:"TimelineTerminateTimeline",direction:"Bottom"}]}});
request.load();
assert.equal(updates.at(-1).terminal,true);
assert.equal(updates.at(-1).posts,2);
console.log("End-of-timeline signal passed");
