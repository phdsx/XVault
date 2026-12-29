window.addEventListener("load", async () => {
  const wait = async (f) => {
    for (let i = 0; i < 230; i++) {
      if (f()) return;
      await new Promise((r) => setTimeout(r, 80));
    }
    throw Error(String(f));
  };
  try {
    await wait(() => items.length === 4);
    const original=items;
    items=Array.from({length:115},(_,i)=>({...original[2],id:i+"_1"}));
    render(true);
    $("selectPage").click(); $("next").click();
    if(pageNo!==2||chosen.size!==24||pageRows()[0].id!=="24_1")throw Error("page 2");
    $("last").click();$("selectPage").click();
    if(pageNo!==5||chosen.size!==43)throw Error("page selection");
    $("jump").value=3;$("jump").onchange({target:$("jump")});
    if(pageNo!==3)throw Error("jump");
    items=Array.from({length:18},(_,i)=>({...original[i%2],id:"99_"+(i+1),kind:i%2?"video":"photo",state:"new",url:""})).reverse();
    index=new Map(items.map(m=>[m.id,m]));
    render(true);
    if(document.querySelector("article b").textContent!=="9 张图片 · 9 段视频"||document.querySelector(".extra").textContent!=="+14")throw Error("mixed counts");
    document.querySelector('[data-media="99_4"]').click();
    if($("position").textContent!=="4 / 18")throw Error("tile link");
    modal.querySelector('[data-pos="17"]').click();
    if($("position").textContent!=="18 / 18"||modal.querySelector(".current").dataset.pos!=="17")throw Error("last item");
    modal.querySelector(".primary").click();
    if(!modal.textContent.includes("18 个附件"))throw Error("whole post download");
    modal.close();
    document.querySelector('[data-kind=video]').click();
    $("selectPage").click();
    if(chosen.size!==9||posts.length!==1)throw Error("filtered group");
    document.querySelector('[data-kind=""]').click();
    items=original;index=new Map(items.map(m=>[m.id,m]));render(true);
    if(posts.length!==1||document.querySelectorAll("article .tile").length!==4)throw Error("group");
    document.querySelector("article input").click();
    if(chosen.size!==4)throw Error("select group");
    document.querySelector("article input").click();
    document.querySelector('[data-media="1_1"]').click();
    await wait(() => $("zoom").naturalWidth > 0);
    $("nextMedia").click();
    if($("position").textContent!=="2 / 4")throw Error("gallery count");
    await wait(() => modal.querySelector("video").videoWidth > 0);
    $("backMedia").click();
    if(!$("zoom"))throw Error("back");
    modal.close();
    document.querySelector("[data-op=create]").click();
    $("name").value = "旅行";
    $("act0").click();
    await wait(() => cats.includes("旅行"));
    document.querySelector("[data-kind=text]").click();
    $("all").click();
    document.querySelector("[data-op=cat]").click();
    $("category").value = "旅行";
    $("act0").click();
    await wait(() => items.filter((m) => m.cat === "旅行").length === 2);
    $("download").click();
    $("act1").click();
    await wait(() => items.every(local));
    send("report",{result:"PASS",paging:true,mixed:true,albumSize:18});  } catch (e) {
    window.ipc.postMessage(
      JSON.stringify({
        op: "report",
        error: String(e),
        stack: e.stack,
        body: document.body.innerText,
      }),
    );
  }
});
