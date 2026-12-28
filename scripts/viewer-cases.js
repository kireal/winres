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
  const model = {canvas:find(".cpu canvas"), cols:[1], colors:["#59efb4"]};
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
  click("#replayToggle");
  inspector.clear();
  check(!find("canvas") && !find("#rows").textContent && !find("#ranking").textContent &&
    !find("#headline").title && !find("#tracks").textContent && !find("#replayTime").textContent &&
    !slider.hasAttribute("aria-valuetext"), "private mode clears the dashboard");
  return "pass";
})()
