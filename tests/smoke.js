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
    items=Array.from({length:115},(_,i)=>({...original[2],id:"9_"+i}));
    render(true);
    $("selectPage").click(); $("next").click();
    if(pageNo!==2||chosen.size!==24||pageRows()[0].id!=="9_24")throw Error("page 2");
    $("last").click();$("selectPage").click();
    if(pageNo!==5||chosen.size!==43)throw Error("page selection");
    $("jump").value=3;$("jump").onchange({target:$("jump")});
    if(pageNo!==3)throw Error("jump");
    items=original;render(true);
    preview(index.get("1_1"));
    await wait(() => $("zoom").naturalWidth > 0);
    modal.close();
    preview(index.get("1_2"));
    await wait(() => modal.querySelector("video").videoWidth > 0);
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
    send("report",{result:"PASS",paging:true});  } catch (e) {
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
