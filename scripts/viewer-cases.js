// Run inside Test-Viewer.ps1 using a fresh page at each width.
(() => {
  "use strict";
  const find = selector => document.querySelector(selector);
  const click = selector => find(selector).click();
  const now = Date.now();
  function check(ok, message) {
    if (!ok) throw new Error(message);
  }
  function host(id, load, name = "Twin") {
    const points = [];
    for (let t = 60000; t >= 0; t -= 500) {
      points.push([t, t === 24000 ? 83 : load, 50, 1024, null, 2000, 0, 15, 60, 10]);
    }
    return {
      id, name, chip:"Apple M4", state:"Live", guest:false, live:true, cores:10,
      memory:[12*1024**3, 24*1024**3], space:[1e11, 1e12],
      plot:{stamp:now, points, bursts:[[1, 24000, load]]},
      tasks:[{name:"Task"+load, cpu:load, ram:10000, host:null}], containers:null
    };
  }
  function data(...peers) {
    const swarm = host(0, 15, "Swarm");
    swarm.tasks = [{name:"Top", cpu:13.4, ram:20000, host:1}];
    return {
      interval:500, scope:"swarm", paused:false, coverage:[3,3,3,3,3],
      gap_ms:7500, tab:"swarm", hosts:[host(0, 10, "This PC"), ...peers], swarm, process_hosts:3
    };
  }
  // A server response always gives the renderer a new set of objects.
  const show = snapshot => inspector.update(JSON.parse(JSON.stringify(snapshot)));
  function touch(fraction, dx, dy, type="pointerdown") {
    const canvas = find(".cpu canvas"), r = canvas.getBoundingClientRect();
    check(r.width > 4 && r.height > 5, "missing chart geometry");
    canvas.dispatchEvent(new PointerEvent(type, {
      pointerType:"touch", pointerId:5, clientX:r.x+2+(r.width-4)*fraction+dx, clientY:r.y+dy(r.height)
    }));
  }

  check(innerWidth === window.expectedWidth, "unexpected viewport");
  show(data(host(7, 21, "Zeta"), host(9, 39, "alpha")));
  const ranked=find("#ranking button");
  const peer=find('#rows button[data-host="1"]');
  const changed=data(host(8,23,"alpha"), host(7,21,"Zeta"));
  changed.swarm.tasks[0].host=2;
  show(changed);
  check(!peer.isConnected || peer.dataset.host==="2", "same host after reorder");
  changed.swarm.tasks[0].host=1;
  show(changed);
  check(!ranked.isConnected, "changed rank releases a pressed row");
  ranked.click();
  check(find("#back").hidden, "removed rank cannot open a replacement host");
  const replacement=find('#rows button[data-host="1"]');
  show(data(host(6,23,"alpha"),host(7,21,"Zeta")));
  check(!replacement.isConnected, "same name and slot with a different identity");
  replacement.click();
  check(find("#back").hidden, "removed host cannot open a replacement host");
  const promptTop=find("#prompts").getBoundingClientRect().top;
  const tabsTop=find("#tabs").getBoundingClientRect().top;
  const long=data(host(7,21,"Zeta"),host(9,39,"alpha"));
  long.swarm.tasks[0].name="Long task ".repeat(24);
  show(long);
  click('[data-answer="apps"]');
  check(find("#speech").textContent.includes("Long task"),"long reply");
  check(find("#prompts").getBoundingClientRect().top===promptTop &&
    find("#tabs").getBoundingClientRect().top===tabsTop, "long replies preserve action targets");
  click('[data-answer="recap"]');
  show(data(host(7, 21, "Zeta"), host(9, 39, "alpha")));
  const order = [...document.querySelectorAll("#rows button")].map(b=>b.dataset.host);
  check(order.join() === "0,2,1", "sort by name with This PC first");
  click('#rows button[data-host="2"]');
  check(find("#rows").textContent.includes("Task39"), "sorted row opens its own detail");
  click("#back");
  click('[data-tab="processes"]');
  click("#rows button");
  check(find("#rows").textContent.includes("Task21"), "process links retain the source host");

  const a = host(7, 21), b = host(9, 39), c = host(11, 44);
  show(data(a, b));
  const model = {canvas:find(".cpu canvas"), cols:[1]};
  const box = WinResCharts.prepare(model, a.plot, a.plot.points, 60, 7500);
  WinResCharts.paint(model, box, 5000, 1, null, false, ()=>"83.0%");
  const movingX = box.x(24000)+box.x(0)-box.x(5000);
  check(box.label && Math.abs(box.label.px-movingX)<.01, "peak follows the moving trace");
  check(WinResCharts.burstAt(box, movingX+12, box.label.top+8, true)===24000,
    "moving label selects a measured sample");
  show(data(a, b));
  // Tap beside the peak and then on its label. This is intentionally
  // several sample widths away from the exact time on a narrow phone.
  const peakY = h => h-2-(h-5)*0.83;
  touch(.6, 6, peakY);
  check(find("#speech").textContent.includes("83.0%"), "touch radius");
  touch(.6, 10, peakY, "pointermove");
  check(find("#speech").textContent.includes("83.0%"), "a tap survives small movements");
  touch(.6, 23, peakY, "pointermove");
  check(!find("#speech").textContent.includes("83.0%"), "drag leaves marker");
  touch(.6, 23, peakY, "pointerup");
  click("#resume");
  const labelY = h=>peakY(h)+(peakY(h)>24 ? -15 : 13);
  touch(.6, 15, labelY);
  touch(.6, 16, labelY, "pointermove");
  touch(.6, 16, labelY, "pointerup");
  check(find("#speech").textContent.includes("jumped"), "label selects the actual burst");
  show(data(b, a));
  check(find("#rows").textContent.includes("Task21") && !find("#resume").hidden, "same name, new slot");
  show(data(b, c));
  check(find("#back").hidden && find("#resume").hidden && !find("#inspect").textContent.includes("Task21"),
    "removed detail cleared");
  click('#rows button[data-host="1"]');
  const missing = host(9, 39);
  missing.plot.points = missing.plot.points.filter(row=>row[0]>43000 || row[0]<18000);
  show(data(missing, c));
  touch(.5, 0, h=>h/2);
  check(find("#speech").textContent.includes("no reading") && find(".cpu .values b").textContent==="—",
    "a gap is not interpolated");
  click("#resume");
  const offline = {...b, state:"Delayed", live:false, tasks:[], cores:null, memory:null};
  show(data(offline, c));
  check(find(".cpu .values b").textContent==="—" && !find("#rows").textContent.includes("Task39"),
    "a delayed host hides its old readings");
  click('[data-tab="containers"]');
  check(find("#rows").textContent.includes("No container data"), "container opt-in");
  click("#back");

  const partial = data(b, c, {...offline, id:15});
  partial.coverage = [3,3,3,3,4];
  partial.process_hosts = 2;
  partial.hosts[0].cores = 1.004;
  show(partial);
  check(find("#reporters").textContent==="2/4 hosts", "expected process coverage");
  click('[data-answer="apps"]');
  check(find("#speech").textContent.includes("2 of 4 hosts"), "Byte coverage");
  click('[data-scope="local"]');
  check(find(".cpu small").textContent==="1 core", "rounded core count");
  check(find(".heat small").textContent==="CPU 10.0 W", "CPU power label");
  for (const temp of [null, 53, 50.1, 49.8, 102]) {
    partial.hosts[0].plot.points.forEach(row=>row[8]=temp);
    show(partial);
    check(find(".heat .axis span:nth-child(2)").textContent===(temp===102?"0–110°C":"0–100°C"),
      "temperature scale for "+temp);
  }
  find(".cpu canvas").dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowLeft"}));
  for (let i=0; i<6; i++) {
    partial.hosts[0].plot.stamp += 2;
    show(partial);
    check(!find("#resume").hidden, "small clock corrections keep the sample pinned");
  }
  click("#resume");
  show({...partial, paused:true});
  check([...document.querySelectorAll("#prompts button")].every(b=>b.disabled), "paused questions");

  // Replay compares absolute sample times, even when hosts report at
  // different times. Guests and missing values cannot become leaders.
  const offset=host(10,31,"Offset"), hole=host(11,44,"Hole");
  const guest={...host(12,99,"Guest"),guest:true};
  const late={...host(13,26,"Late"),live:false};
  offset.plot.stamp-=5000;
  late.plot.stamp-=8000;
  hole.plot.points=hole.plot.points.filter(p=>p[0]<18000 || p[0]>43000);
  const history=data(offset,guest,late,hole);
  history.hosts[0].plot.points.forEach(p=>p[4]=0);
  show(history);
  check(find("#replayToggle").hidden, "Replay is a Swarm view");
  click('[data-scope="swarm"]');
  click("#replayToggle");
  const slider=find("#playhead");
  const values=()=>[...document.querySelectorAll("#tracks output")].map(n=>n.textContent).join(",");
  check(find("#cards").hidden && find("#list").hidden && find("#leaders").hidden &&
    !find("#replay").hidden && slider.max==="600", "five-minute Replay replaces live tables");
  check(find("main").scrollWidth<=innerWidth, "Replay fits without horizontal scroll");
  check(values()==="10.0%,44.0%,—,—" && !find("#tracks").textContent.includes("Guest"),
    "old readings stop at their last sample and guests are excluded");
  click('[data-range="60"]');
  const track=find("#tracks canvas"), rect=track.getBoundingClientRect();
  track.dispatchEvent(new PointerEvent("pointerdown",{
    pointerType:"touch", clientX:rect.left+2+(rect.width-4)*31/60
  }));
  check(values()==="10.0%,—,26.0%,83.0%" && find("#speech").textContent.includes("3 of 4"),
    "Replay touch at a fixed instant aligns clocks and preserves gaps");
  const selected=find("#replayTime").textContent;
  history.hosts[0].plot.stamp+=500;
  show(history);
  check(find("#replayTime").textContent===selected && values().endsWith("83.0%"), "Replay time stays pinned");
  click('[data-metric="disk"]');
  check(values().endsWith(",—") && values().startsWith("1.0 KiB/s"), "disk needs both read and write");
  click('[data-metric="network"]');
  check(values().startsWith("2.0 KiB/s"), "network adds up and down");
  click('[data-metric="memory"]');
  check(values()==="50.0%,—,50.0%,50.0%", "Replay RAM coverage");
  slider.value="0"; slider.dispatchEvent(new Event("input"));
  check(!find("#latest").disabled && find("#replayTime").textContent!==selected,"slider moves Replay");
  click("#latest");
  check(find("#latest").disabled, "Latest follows the newest sample");
  show(data(hole));
  check(!find("#tracks").textContent.includes("Offset") && find("#tracks").children.length===2,
    "removed hosts leave Replay");
  const recovering=host(14,65);
  recovering.plot.points=recovering.plot.points.filter(p=>p[0]===0 || p[0]>22000);
  recovering.plot.stamp-=200;
  show(data(recovering));
  click('[data-metric="cpu"]');
  check(values()==="10.0%,65.0%", "a fresh sample after an outage appears across clock offsets");
  click('[data-range="300"]');
  slider.value="0"; slider.dispatchEvent(new Event("input"));
  check(values()==="—,—" && find("#speech").textContent.includes("No readings"),
    "Replay leaves the time before collection blank");
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}));
  check(find("#replay").hidden && !find("#cards").hidden && !find("#list").hidden &&
    !find("#tracks").children.length, "Escape returns to Swarm");
  click('[data-scope="local"]');
  click('[data-range="60"]');
  const canvas=find(".cpu canvas"), chart={canvas,cols:[1]};
  const themed=data(host(7, 21));
  const guides=[
    ["expanse","Vega","#62dfff","Flight navigator","Briefing"],
    ["winamp","Riff","#71ff40","Studio DJ","Highlights"],
    ["cascade","Skye","#0059b8","Mountain lookout","Summary"],
    ["studio","Quill","#424bd1","Librarian","Overview"],
    ["night","Byte","#59efb4","Activity guide","Recap"]
  ];
  function checkGuide([theme,name,,role,recap],topic=role) {
    const portrait=name.toLowerCase()+".png";
    const scene=find(".scene");
    const title=theme==="cascade" || theme==="studio"?name:name.toUpperCase();
    check(find("#guide").textContent===title &&
      scene.getAttribute("aria-label")===name && scene.clientWidth>0 &&
      getComputedStyle(scene).backgroundImage.includes(portrait),theme+" guide in "+topic);
    check(find("#topic").textContent===topic && find('[data-answer="recap"]').textContent===recap,
      theme+" guide labels in "+topic);
    const icon=getComputedStyle(find("header strong img")).display;
    check(icon==="none" &&
      getComputedStyle(find("header strong"),"::before").backgroundImage.includes(portrait),
      theme+" header mark");
    check(find("main").scrollWidth<=innerWidth,theme+" "+topic+" fits the viewport");
  }
  let previous;
  for (const skin of guides) {
    const [theme,name,accent]=skin;
    show({...themed,theme});
    checkGuide(skin);
    for (const selector of ["#byte","#prompts","#scope","#range","#tabs","#speech"]) {
      const el=find(selector);
      check(el.scrollWidth<=el.clientWidth+1,theme+" content fits "+selector);
    }
    const family=getComputedStyle(find(".heading b")).fontFamily;
    check(family.includes(theme==="night"?"Jersey":theme==="cascade" || theme==="studio"?"system-ui":"monospace"),
      theme+" chart typeface");
    check(canvas===find(".cpu canvas"), "theme preserves the chart");
    const next=WinResCharts.prepare(chart, a.plot, a.plot.points, 60, 7500);
    check(next && next!==previous && chart.paint.colors[0]===accent,theme+" invalidates chart colors");
    check(!!next.bitmap===(theme==="winamp"),theme+" selects its chart renderer");
    previous=next;
    show({...themed,theme,paused:true});
    check(find(".scene").dataset.pose==="4",theme+" guide pauses");
    show({...themed,theme,hosts:[{...themed.hosts[0],plot:{stamp:now,points:[],bursts:[]}}]});
    check(find("#speech").textContent.includes(name) && find(".scene").dataset.pose==="2",
      theme+" guide introduces itself before sampling");
  }
  const custom={
    graphs:"levels", colors:{accent:"#53f9c2",secondary:"url(never)"},
    guide:{name:"Lumi",role:"Arctic lookout",voice:"vega",waiting:"Waiting.",frames:1},
    portrait:[137,80,78,71],header:[137,80,78,71]
  };
  show({...themed,theme:"night",theme_revision:"one",appearance:custom});
  const scene=find(".scene");
  const localImage=getComputedStyle(scene).backgroundImage;
  check(find("#guide").textContent==="LUMI" && localImage.includes("blob:") &&
    getComputedStyle(find("header strong"),"::before").backgroundImage===localImage &&
    getComputedStyle(scene).backgroundSize==="cover","static local portrait and header mark");
  const banner=find("header .spacer");
  check(getComputedStyle(banner).backgroundImage.includes("blob:")===(innerWidth>650) &&
    banner.getBoundingClientRect().left>=find("#status").getBoundingClientRect().right &&
    banner.getBoundingClientRect().right<=find("header small").getBoundingClientRect().left,
    "custom header art stays clear of status and controls");
  check(find("#topic").textContent==="Arctic lookout" && find('[data-answer="recap"]').textContent==="Briefing",
    "local role with inherited voice");
  const bars=WinResCharts.prepare(chart, a.plot, a.plot.points, 60, 7500);
  check(!!bars.bitmap && chart.paint.colors[0]==="#53f9c2","local palette and levels on the night base");
  check(document.documentElement.style.getPropertyValue("--secondary")==="#ba98ff","only hex roles apply");
  show({...themed,theme:"night",theme_revision:"one"});
  check(getComputedStyle(scene).backgroundImage===localImage,"retains the loaded revision");
  show({...themed,theme:"night",theme_revision:"two",appearance:{...custom,graphs:"curve",colors:{accent:"#ffcc80"}}});
  const curves=WinResCharts.prepare(chart, a.plot, a.plot.points, 60, 7500);
  check(!curves.bitmap && chart.paint.colors[0]==="#ffcc80","live local edits invalidate chart caches");
  // A valid custom guide can use eight wide characters and an unbroken
  // 24-character role. Both the role and the Live control must stay visible.
  const wide={...custom,guide:{...custom.guide,name:"W".repeat(8),role:"W".repeat(24)}};
  show({...themed,theme:"night",theme_revision:"wide",appearance:wide});
  const bubble=find(".bubble");
  check(bubble.scrollWidth<=bubble.clientWidth+1,"long custom role fits the guide card");
  canvas.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowLeft"}));
  check(!find("#resume").hidden && find("#resume").getBoundingClientRect().right<=
    bubble.getBoundingClientRect().right,"Live fits beside a long custom guide");
  click("#resume");
  inspector.clear();
  check(!document.documentElement.dataset.revision && !getComputedStyle(scene).backgroundImage.includes("blob:"),
    "privacy clears the local art and revision");
  show({...themed,theme:"night",scope:"local"});
  checkGuide(guides[4]);
  // Scroll before opening a lower card. Its expanded heading moves to
  // the top of the grid, just below the sticky toolbar.
  find("main").scrollTop=100;
  click(".network .heading");
  check(find(".network .heading").getBoundingClientRect().top>=find(".tools").getBoundingClientRect().bottom,
    "expanded Back control stays below the toolbar");
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}));
  check(document.activeElement===find(".network .heading") && find("#cards").children.length===6,
    "Escape restores focus to the original chart");
  // Change appearance while a detail, a remote host or Replay is already open.
  // Each path must update both the portrait and labels without losing its place.
  click(".cpu .heading");
  for (const skin of guides) {
    show({...themed,theme:skin[0]});
    check(find(".cpu .heading").getAttribute("aria-expanded")==="true","detail stays open");
    checkGuide(skin);
    for (const answer of ["io","apps","recap"]) {
      click('[data-answer="'+answer+'"]');
      check(find('[data-answer="'+answer+'"]').getAttribute("aria-pressed")==="true",answer+" selected");
      checkGuide(skin);
    }
    for (const tab of ["containers","processes","swarm"]) {
      click('[data-tab="'+tab+'"]');
      checkGuide(skin);
    }
  }
  click(".cpu .heading");
  click('#rows button[data-host="1"]');
  for (const skin of guides) {
    show({...themed,theme:skin[0]});
    check(!find("#back").hidden && find("#rows").textContent.includes("Task21"),"same remote host");
    checkGuide(skin);
  }
  click("#back");
  click("#replayToggle");
  slider.value="596"; slider.dispatchEvent(new Event("input"));
  const pinned=find("#replayTime").textContent;
  for (const skin of guides) {
    show({...themed,theme:skin[0]});
    for (const metric of ["memory","network","disk","cpu"]) {
      click('[data-metric="'+metric+'"]');
      check(find("#replayTime").textContent===pinned && !find("#latest").disabled,"Replay stays pinned");
      checkGuide(skin,"Replay");
    }
  }
  click("#replayToggle");
  click('[data-scope="local"]');
  show({...themed,theme:"studio"});
  touch(.6,6,peakY);
  const peakTime=find("#topic").textContent;
  check(find("#speech").textContent.includes("CPU peaked at 83.0%"),"Quill inspects the exact CPU peak");
  for (const skin of guides) {
    show({...themed,theme:skin[0]});
    checkGuide(skin,peakTime);
    check(find(".scene").dataset.pose==="3" && find("#speech").textContent.includes("83.0%"),
      skin[0]+" guide keeps the selected CPU peak");
  }
  click("#resume");
  show({...themed,theme:"winamp"});
  touch(.6,6,peakY);
  check(find("#speech").textContent.includes("hit a high of 83.0%"),"Riff inspects the exact CPU peak");
  click("#resume");
  const unlabelled=data(host(7,21));
  for (const h of [...unlabelled.hosts,unlabelled.swarm]) h.plot.bursts=[];
  show({...unlabelled,theme:"winamp"});
  touch(1-24250/60000,0,peakY);
  touch(1-24250/60000,6,h=>peakY(h)+3,"pointermove");
  check(find(".cpu .values b").textContent==="83.0%","small finger movements stay on an LED peak");
  touch(1-24250/60000,18,peakY,"pointermove");
  check(find(".cpu .values b").textContent!=="83.0%","a deliberate drag leaves the peak");
  touch(1-24250/60000,18,peakY,"pointerup");
  click("#resume");
  show({...themed,theme:"winamp"});
  click('[data-range="30"]');
  click(".network .heading");
  find(".network canvas").dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowLeft"}));
  check(find(".network .axis span").textContent==="−30s" && find("#speech").textContent.includes("Upload 0 B/s"),
    "expanded 30-second meters keep their axis and keyboard readings");
  click("#resume");
  click(".network .heading");
  click('[data-range="60"]');
  function meter(cols,points,bursts=[],sharedMax) {
    const key=cols.length===2?"network":({8:"heat",7:"gpu",2:"memory"}[cols[0]]||"cpu");
    const model={canvas:find("."+key+" canvas"),cols};
    const plot={points,stamp:now,bursts,sharedMax};
    const box=WinResCharts.prepare(model,plot,points,60,7500);
    check(WinResCharts.prepare(model,plot,points,60,7500)===box,"reuse the plot when inspecting");
    WinResCharts.paint(model,box,0,0,null,false,()=>"Peak");
    return box;
  }
  // Inspect the actual rendered colors. A narrow band includes one LED
  // even when the target timestamp falls on a gap between columns.
  function brightest(box,age,py,channel) {
    const {ctx,x,w,h}=box, sx=ctx.canvas.width/w, sy=ctx.canvas.height/h;
    const pixels=ctx.getImageData(Math.floor((x(age)-3)*sx),Math.floor((py-3)*sy),
      Math.ceil(6*sx),Math.ceil(6*sy)).data;
    let high=0;
    for (let i=channel;i<pixels.length;i+=4) high=Math.max(high,pixels[i]);
    return high;
  }
  const sparse=meter([1],[[60000,10],[55000,10],[50000,90],[45000,null],[40000,0],[5000,null],[0,60]]);
  check(brightest(sparse,52500,sparse.y(90),1)>200 &&
    brightest(sparse,52500,sparse.y(10),1)<150,"bright peak and darker base across a measured interval");
  check(brightest(sparse,30000,sparse.y(0),1)<60 && brightest(sparse,42500,sparse.y(0),1)>200,
    "a sampling gap is dark and measured zero has a cap");
  const spike=meter([1],[[30500,10],[30000,90],[29500,10]]);
  check(WinResCharts.capAt(spike,spike.x(30250),spike.y(90))===30000 &&
    WinResCharts.capAt(spike,spike.x(30250),spike.y(10))===undefined,
    "a brief cap selects its own reading and leaves horizontal scrubbing intact");
  const temp=new Array(9).fill(null);
  temp[0]=30000; temp[8]=70;
  const gauge=meter([8],[[35000],temp,[25000]]);
  check(brightest(gauge,30000,gauge.y(70),1)>200 && brightest(gauge,30000,gauge.y(15),1)<60,
    "an isolated temperature reading contributes a cap without filling adjacent holes");
  const pair=meter([5,6],a.plot.points.map(row=>[row[0],0,0,0,0,4000,8000]));
  check(pair.mirrored && pair.y(4000,5)<pair.h/2 && pair.y(8000,6)>pair.h/2 &&
    brightest(pair,30000,pair.y(4000,5),1)>200 && brightest(pair,30000,pair.y(8000,6),0)>200,
    "receive and send have distinct peak ticks on opposite sides of zero");
  const write=meter([3,4],a.plot.points.map(row=>[row[0],0,0,300,700]),[[4,24000,100]]);
  check(write.label.py>write.h/2 && WinResCharts.burstAt(write,write.label.left+5,write.label.top+5,true)===24000,
    "a write burst is selectable on the lower meter");
  check(!meter([1,2],a.plot.points).bitmap && !meter([1],a.plot.points,[],100).bitmap,
    "overlaid series and cross-host Replay retain curves");
  show({...themed,theme:"unrecognized"});
  check(document.documentElement.dataset.theme==="night", "unknown themes fall back to Night Pixel");
  checkGuide(guides.find(([theme])=>theme==="night"));
  click('[data-scope="swarm"]');
  click("#replayToggle");
  inspector.clear();
  check(!find("canvas") && !find("#rows").textContent && !find("#ranking").textContent &&
    !find("#headline").title && !find("#tracks").textContent && !find("#replayTime").textContent &&
    !slider.hasAttribute("aria-valuetext"), "private mode clears the dashboard");
  return "pass";
})()
