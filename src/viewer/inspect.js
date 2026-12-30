// The dashboard consumes snapshots. All navigation, chart inspection and
// display state stay here. No keys, network requests or storage in this file.
const inspector = (() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const page = $("inspect"), cards = $("cards");
  const presets=Object.fromEntries(WinResPresets.map(pack=>[pack.id,pack]));
  const voices={
    byte:  {recap:"Recap", intro:"", peak:" jumped to "},
    vega:  {recap:"Briefing", intro:"Systems check. ", peak:" spike detected at "},
    riff:  {recap:"Highlights", intro:"Here’s the mix. ", peak:" hit a high of "},
    skye:  {recap:"Summary", intro:"Here’s what I noticed. ", peak:" climbed to "},
    quill: {recap:"Overview", intro:"Here’s the overview. ", peak:" peaked at "}
  };
  let guide;
  const artwork=[];
  function preview(bytes, fallback) {
    if (!Array.isArray(bytes) || !bytes.length || bytes.length>262144) return fallback;
    const url=URL.createObjectURL(new Blob([Uint8Array.from(bytes)],{type:"image/png"}));
    artwork.push(url);
    return 'url("'+url+'")';
  }
  function appearance(id, revision="", local) {
    const root=document.documentElement;
    const theme=Object.hasOwn(presets,id)?id:"night";
    if (root.dataset.theme===theme && (root.dataset.revision||"")===revision) return;
    const base=presets[theme];
    // Only public, bundled artwork has a route. An authenticated snapshot
    // supplies hex values, plain text and decoded image previews for a pack.
    for (const url of artwork.splice(0)) URL.revokeObjectURL(url);
    root.dataset.theme=theme;
    if (local) root.dataset.revision=revision;
    else delete root.dataset.revision;
    root.dataset.graphs=local?.graphs||base.graphs;
    const portrait=local?.guide || base.guide;
    const source=WinResPresets.find(p=>p.guide.voice===portrait.voice) || base;
    guide={...voices[source.guide.voice], ...portrait};
    if (!local) guide.waiting=guide.waiting.replaceAll("{name}",guide.name);
    for (const role of Object.keys(base.colors)) {
      const color=local?.colors[role];
      root.style.setProperty("--"+role.replaceAll("_","-"),
        /^#[0-9a-f]{6}$/i.test(color)?color:base.colors[role]);
    }
    const stock=name=>'url("/'+name+'")';
    const sky=base.header?stock(base.header):"none";
    root.style.setProperty("--sky",preview(local?.header,sky));
    root.style.setProperty("--portrait",preview(local?.portrait,stock(source.guide.portrait)));
    root.style.setProperty("--mark",preview(local?.mark,"var(--portrait)"));
    root.dataset.frames=String(guide.frames);
    root.toggleAttribute("data-mark",!!local?.mark);
    root.toggleAttribute("data-header",!!local?.header);
    $("guide").textContent=theme==="cascade" || theme==="studio"?guide.name:guide.name.toUpperCase();
    page.querySelector(".scene").setAttribute("aria-label",guide.name);
    $("prompts").firstElementChild.textContent=guide.recap;
    document.querySelector('meta[name="theme-color"]').content=getComputedStyle(root).getPropertyValue("--header").trim();
  }
  appearance("night");
  const spec = {
    cpu: ["CPU", [1], "%", "M5 5h14v14H5z M9 9h6v6H9z M8 2v3m4-3v3m4-3v3M8 19v3m4-3v3m4-3v3M2 8h3m-3 4h3m-3 4h3m14-8h3m-3 4h3m-3 4h3"],
    memory: ["Memory", [2], "%", "M2 5h20v12H2z M6 9v4m4-4v4m4-4v4m4-4v4M5 17v3m5-3v3m4-3v3m5-3v3"],
    gpu: ["GPU", [7], "%", "M3 5h18v12H3z M8 21h8m-4-4v4 M8 9h8v4H8z"],
    disk: ["Disk I/O", [3, 4], "", "M3 12l3-8h12l3 8v8H3z M3 12h18M6 16h2m2 0h2m5 0h1"],
    network: ["Network", [5, 6], "", "M2 8Q12 0 22 8 M5 12q7-6 14 0 M8 16q4-4 8 0 M11 20h2"],
    heat: ["CPU temp", [8], "°C", "M9 13V5a3 3 0 0 1 6 0v8a5 5 0 1 1-6 0z M12 9v9m6-13h3m-3 4h2"]
  };
  const names = ["", "CPU", "Memory", "Disk read", "Disk write", "Download", "Upload", "GPU", "CPU temperature"];
  const rateLabels = {3:"Read", 4:"Write", 5:"Down", 6:"Up"};
  const labels = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
  const number = v => Number.isFinite(v);
  const dash = "—";
  const percent = v => number(v) ? v.toFixed(1) + "%" : dash;
  const bytes = v => {
    if (!number(v)) return dash;
    let unit = 0;
    while (v >= 1024 && unit < labels.length - 1) { v /= 1024; unit++; }
    return v.toFixed(unit && v < 100 ? 1 : 0) + " " + labels[unit];
  };
  const rate = v => number(v) ? bytes(v) + "/s" : dash;
  const value = (k,v) => !number(v) ? dash : rateLabels[k] ? rate(v) : k === 8 ? Math.round(v) + "°C" : percent(v);
  const shortTime = seconds => seconds < 60 ? seconds + "s" : seconds / 60 + "m";
  const clock = Intl.DateTimeFormat(undefined,{hour:"numeric",minute:"2-digit",second:"2-digit"});
  const localTime = t => clock.format(t);
  const preference = matchMedia("(prefers-reduced-motion: reduce)");
  let data, machine = 0, tab = "processes", topic = "recap", range = 60, detail;
  let cursor, timer, frame, models = [], lastLines, priorStamp, replay;
  const view = () => machine < 0 ? data.swarm : data.hosts[machine];
  const current = m => m?.plot.points.at(-1);
  const visible = () => view().plot.points.filter(p => p[0] <= range * 1000);

  function select(group, attr, choice) {
    for (const item of $(group).children) {
      item.setAttribute("aria-pressed", String(item.dataset[attr] === String(choice)));
    }
  }
  function icon(el, path) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns,"svg"), shape = document.createElementNS(ns,"path");
    svg.setAttribute("viewBox","0 0 24 24");
    shape.setAttribute("d",path);
    shape.setAttribute("stroke","currentColor");
    shape.setAttribute("fill","none");
    shape.setAttribute("stroke-width","2");
    svg.append(shape);
    el.append(svg);
  }
  function go(i) {
    if (!data || (i >= 0 && !data.hosts[i])) return;
    if (replay) setReplay(false);
    clearCursor();
    machine = i;
    tab = i < 0 ? "swarm" : "processes";
    detail = undefined;
    topic = "recap";
    build();
    render();
    page.parentElement.scrollTop = 0;
  }
  function build() {
    cancelAnimationFrame(frame);
    priorStamp = undefined;
    const keys = machine === 0 ? ["cpu","memory","gpu","disk","network","heat"] : ["cpu","memory","disk","network"];
    cards.classList.toggle("quad", machine !== 0);
    cards.classList.toggle("detail", !!detail);
    cards.replaceChildren();
    models = keys.filter(key => !detail || detail === key).map(key => {
      const node = $("card").content.firstElementChild.cloneNode(true);
      const [title,cols,,path] = spec[key];
      node.classList.add(key);
      node.classList.toggle("pair",cols.length === 2);
      const heading = node.querySelector(".heading");
      heading.setAttribute("aria-expanded", String(!!detail));
      heading.title = detail ? "Back to all graphs" : "Expand " + title;
      heading.querySelector("b").textContent = title;
      icon(heading.querySelector("span"),path);
      heading.onclick = () => {
        if (!heading.isConnected || !data) return;
        detail = detail ? undefined : key;
        clearCursor(); build(); render();
        const target = cards.querySelector("." + key);
        target.querySelector(".heading").focus({preventScroll:true});
        // A lower row becomes the first row in detail. Keep its Back
        // control clear of the sticky toolbar and show the card on return.
        if (detail) page.parentElement.scrollTop=0;
        else target.scrollIntoView({block:"nearest"});
      };
      const canvas = node.querySelector("canvas");
      canvas.setAttribute("aria-label",title + " history. Use left and right arrows to inspect, Escape to resume.");
      canvas.onpointermove = e => inspect(e, key, canvas);
      canvas.onpointerdown = e => inspect(e, key, canvas);
      canvas.onpointerleave = e => { if (e.pointerType === "mouse") resume(); };
      canvas.onpointerup = e => {
        if (cursor?.hold && cursor.hold.id===e.pointerId) cursor.hold=undefined;
      };
      canvas.onpointercancel = resume;
      canvas.onkeydown = e => step(e,key);
      cards.append(node);
      return {cols,key,canvas,
        side:node.querySelector("small"), values:node.querySelector(".values").children, axis:node.querySelector(".axis").children};
    });
  }

  // Keep the cursor at a measured instant as newer samples arrive. Missing
  // values and a gap between distant endpoints never become interpolated data.
  function nearest(samples,age) {
    if (!samples.length) return;
    let idx = samples.findIndex(p => p[0] <= age);
    if (idx === -1) idx = samples.length - 1;
    const a = samples[idx - 1], b = samples[idx];
    const gap = a && age>b[0] && a[0]-b[0]>data.gap_ms;
    if (gap || age > samples[0][0] + Math.min(300,data.interval/4)) return;
    return !a || Math.abs(age-b[0]) <= Math.abs(a[0]-age) ? b : a;
  }
  function seek(key,age,touch=false) {
    if (!data || replay) return;
    const samples=visible();
    if (!samples.length) return;
    const row=nearest(samples,age);
    const at=view().plot.stamp-(row?.[0]??age);
    const same=cursor?.key===key && cursor.at===at;
    cursor = {key, at, row};
    clearTimeout(timer);
    if (touch) timer = setTimeout(resume,7000);
    if (!same) drawNow();
  }
  function inspect(e,key,canvas) {
    if (!data) return;
    // Ignore the small touch movements between tapping a marker and
    // lifting the finger. A deliberate drag takes over at normal precision.
    const hold=cursor?.hold;
    if (e.type==="pointermove" && hold && hold.id===e.pointerId && cursor.key===key &&
        Math.hypot(e.clientX-hold.x,e.clientY-hold.y)<8) return;
    const bounds = canvas.getBoundingClientRect();
    const x=e.clientX-bounds.left, y=e.clientY-bounds.top;
    const box=models.find(m=>m.key===key)?.cache;
    const peak=WinResCharts.burstAt(box,x,y,e.type==="pointerdown")??WinResCharts.capAt(box,x,y);
    const fraction=Math.max(0,Math.min(1,(x-2)/(bounds.width-4)));
    const touch=e.pointerType !== "mouse";
    seek(key,peak??(1-fraction)*range*1000,touch);
    if (cursor && peak!==undefined && touch && e.type==="pointerdown") {
      cursor.hold={id:e.pointerId,x:e.clientX,y:e.clientY};
    }
  }
  function step(e,key) {
    if (!data || !["ArrowLeft","ArrowRight","Home","End"].includes(e.key)) return;
    const rows = visible();
    if (!rows.length) return;
    e.preventDefault();
    const age = cursor ? view().plot.stamp - cursor.at : -1;
    let at = rows.findIndex(r=>r[0]<=age+5);
    if (at < 0) at = rows.length-1;
    if (e.key==="Home") at=0;
    else if (e.key==="End") at=rows.length-1;
    else at=Math.min(rows.length-1,Math.max(0,at+(e.key==="ArrowLeft"?-1:1)));
    seek(key,rows[at][0]);
  }
  function clearCursor() {
    cursor = undefined;
    clearTimeout(timer);
    page.classList.remove("scrub");
  }
  function resume() {
    if (!cursor) return;
    clearCursor();
    if (data) drawNow();
  }

  function describe(model,row,box) {
    const {key,cols,side,values,axis} = model;
    const m=view(), at=cursor?.at, first=cols[0];
    const paired=cols.length===2, shown=col=>value(col,row?.[col]);
    const used=(!cursor && m.memory) ? bytes(m.memory[0]) : "";
    const available=(!cursor && m.space) ? bytes(m.space[0])+" free" : "";
    const cores=number(m.cores) ? Number(m.cores.toFixed(2)) : null;
    const sub = {
      cpu:number(cores) ? cores+(cores===1?" core":" cores") : "",
      memory: m.memory ? bytes(m.memory[1]) : "",
      gpu: m.chip, disk:available, network:"", heat:number(row?.[9])?"CPU "+row[9].toFixed(1)+" W":""
    };
    const index={cpu:0,memory:1,disk:2,network:3}[key];
    side.textContent = machine<0 && !cursor && m.live ? data.coverage[index]+"/"+data.coverage[4]+" hosts" : sub[key];
    values[0].textContent=paired?(first===3?"R ":"↓ ")+shown(first):shown(first);
    values[1].textContent=key==="memory"?used:"";
    values[2].textContent=paired?(first===3?"W ":"↑ ")+shown(first+1):"";
    axis[0].textContent="−"+shortTime(range);
    axis[1].textContent=box ? "0–"+(paired ? rate(box.max) : box.max+spec[key][2]) : "";
    axis[2].textContent=cursor ? localTime(at) : data.paused?"Paused":m.live?"Now":"Last";
  }
  function drawNow(animate=false) {
    cancelAnimationFrame(frame);
    if (!data) return;
    if (replay) { drawReplay(); return; }
    const m=view(), rows=visible(), delta=m.plot.stamp-priorStamp;
    const moving=animate && !cursor && !preference.matches && m.live && !data.paused && delta>50 && delta<=data.gap_ms;
    priorStamp=m.plot.stamp;
    if (cursor && (priorStamp-cursor.at>range*1000 || cursor.at>priorStamp+5)) clearCursor();
    if (cursor?.row) {
      // Refresh values at the selected instant in case the native chart
      // discarded a former sensor source or invalidated old samples.
      const point=rows.find(r=>Math.abs(m.plot.stamp-r[0]-cursor.at)<=3);
      if (point) {
        cursor.row=point;
        cursor.at=m.plot.stamp-point[0];
      } else clearCursor();
    }
    page.classList.toggle("scrub",!!cursor);
    const row=cursor?cursor.row:m.live?current(m):undefined;
    const boxes=models.map(model=>WinResCharts.prepare(model,m.plot,rows,range,data.gap_ms));
    models.forEach((model,i)=>describe(model,row,boxes[i]));
    byte();
    const start=performance.now();
    function tick(now) {
      const t=moving ? Math.min(1,Math.max(0,(now-start)/215)) : 1;
      const remaining=(1-t)**3;
      const shift=t===1?0:delta*remaining;
      models.forEach((model,i)=>WinResCharts.paint(model,boxes[i],shift,remaining,cursor,detail,value));
      if (t<1) frame=requestAnimationFrame(tick);
    }
    tick(start);
  }


  function byte() {
    const m=view(), row=current(m);
    let text, pose=0;
    $("resume").hidden=!cursor;
    $("topic").textContent=cursor?localTime(cursor.at):machine<0?"Swarm guide":guide.role;
    if (cursor) {
      const cols=spec[cursor.key][1];
      const p=cursor.row;
      const peak=m.plot.bursts.find(([col,age])=>cols.includes(col) && Math.abs(m.plot.stamp-age-cursor.at)<3);
      if (!p || cols.every(col=>!number(p[col]))) text="I have no reading here. Slide along the graph to find a measured point.";
      else if (peak && number(p[peak[0]])) {
        text=names[peak[0]]+guide.peak+value(peak[0],p[peak[0]])+". Nearby quiet readings were around "+value(peak[0],peak[2])+".";
        pose=3;
      } else {
        text=cols.map(col=>names[col]+" "+value(col,p[col])).join(" · ")+".";
        if (!cols.includes(1) && number(p[1])) text+=" CPU was at "+percent(p[1])+".";
        if (!cols.includes(2) && number(p[2])) text+=" Memory was at "+percent(p[2])+".";
        pose=1;
      }
    } else if (machine===0 && !row) {
      text=guide.waiting;
      pose=2;
    } else if (!m.live || !row) {
      text=m.state==="Not monitoring"?"Swarm monitoring is off on the PC. I can only show measurements the PC is already collecting.":"Waiting for "+m.name+" to report. Unavailable readings are left blank.";
      pose=2;
    } else if (data.paused) {
      text="Sampling is paused on the PC. You can still inspect the last graph readings.";
      pose=4;
    } else if (topic==="apps") {
      const leader=m.tasks[0], host=data.hosts[leader?.host];
      text=leader ? leader.name+(host?" on "+host.name:"")+" leads the sampled processes at "+percent(leader.cpu)+(machine<0?" of Swarm CPU. "+data.process_hosts+" of "+data.coverage[4]+" hosts reported processes.":" of this host’s CPU.") : "No fresh process list is available for this view.";
      pose=1;
    } else if (topic==="io") {
      text="Disk reads "+rate(row[3])+", writes "+rate(row[4])+". Network down "+rate(row[5])+", up "+rate(row[6])+".";
      if (m.space) text+=" "+bytes(m.space[0])+" free on disk.";
      pose=4;
    } else {
      const free=number(row[1]) && number(m.cores) ? ((100-row[1])*m.cores/100).toFixed(1) : null;
      const spare=m.memory ? bytes(Math.max(0,m.memory[1]-m.memory[0])) : null;
      const coverage=machine<0?m.chip+" reporting. ":m.guest?"Guest excluded from Swarm totals. ":"";
      text=guide.intro+coverage+"CPU "+percent(row[1])+(free?", about "+free+" cores free":"")+". "+(spare?spare+" of memory available.":"Memory "+percent(row[2])+".");
      if (row[1]>85 || row[2]>90) pose=3;
    }
    const scene=page.querySelector(".scene");
    if (scene.dataset.pose!==String(pose)) scene.dataset.pose=String(pose);
    if ($("speech").textContent!==text) $("speech").textContent=text;
    for (const button of $("prompts").children) button.disabled=data.paused || !m.live || !row;
    select("prompts","answer",topic);
  }

  function cells(node,items) {
    while (node.children.length>items.length) node.lastChild.remove();
    items.forEach(([name,extra],i)=>{
      let cell=node.children[i];
      if (!cell) { cell=document.createElement("span"); node.append(cell); }
      if (cell.firstChild?.nodeValue!==name) {
        cell.replaceChildren(document.createTextNode(name));
        cell.title=name;
      }
      let sub=cell.querySelector("em");
      if (!extra) sub?.remove();
      else {
        if (!sub) { sub=document.createElement("em"); cell.append(sub); }
        if (sub.textContent!==extra) sub.textContent=extra;
      }
    });
  }
  // A pointer press or keyboard focus belongs to a host, never a rank.
  // Replace a row if its destination changes, even if a slot was reused.
  function hostRow(parent, index, host) {
    const id=data.hosts[host].id;
    let node=parent.children[index];
    if (node?.dataset.peer!==String(id)) {
      const button=document.createElement("button");
      button.type="button";
      button.dataset.peer=String(id);
      button.onclick=()=>{
        if (!button.isConnected || !data) return;
        const current=data.hosts.findIndex(h=>h.id===id);
        if (current>=0) go(current);
      };
      if (node) node.replaceWith(button);
      else parent.append(button);
      node=button;
    }
    node.dataset.host=String(host);
    return node;
  }
  function ranking() {
    const active=machine<0 && !detail && !replay;
    $("area").classList.toggle("ranked",active);
    $("leaders").hidden=!active;
    const ranking=$("ranking");
    if (!active) { ranking.replaceChildren(); return; }
    $("reporters").textContent=data.process_hosts+"/"+data.coverage[4]+" hosts";
    const tasks=data.swarm.tasks;
    if (!tasks.length) {
      ranking.textContent=data.paused?"Sampling paused":"Waiting for process readings";
      return;
    }
    if (!ranking.children.length) ranking.replaceChildren();
    while (ranking.children.length>tasks.length) ranking.lastChild.remove();
    tasks.forEach((task,i)=>{
      const node=hostRow(ranking,i,task.host);
      const cpu=percent(task.cpu);
      cells(node,[[task.name,data.hosts[task.host].name],[cpu,bytes(task.ram)]]);
      node.title=task.name+" · "+cpu+" of Swarm CPU";
    });
  }

  // Compact host traces use the same observations as the larger charts.
  // The SVG is decorative and a missing reading starts a new segment.
  function hostIndicators(node,m,row) {
    const cpu=node.children[1],memory=node.children[2];
    if (!number(row?.[1])) cpu.querySelector("svg")?.remove();
    else {
      const ns="http://www.w3.org/2000/svg";
      let svg=cpu.querySelector("svg");
      if (!svg) {
        svg=document.createElementNS(ns,"svg");
        svg.setAttribute("viewBox","0 0 96 22");
        svg.setAttribute("aria-hidden","true");
        svg.append(document.createElementNS(ns,"path"));
        cpu.append(svg);
      }
      let d="",last=Infinity;
      for (const p of m.plot.points) {
        if (p[0]>60000) continue;
        if (!number(p[1])) { last=Infinity; continue; }
        d+=(last-p[0]>data.gap_ms?"M":"L")+(96-p[0]*.0016).toFixed(1)+" "+(21-.2*p[1]).toFixed(1);
        last=p[0];
      }
      svg.firstChild.setAttribute("d",d);
    }
    let bar=memory.querySelector("meter");
    if (!number(row?.[2])) bar?.remove();
    else {
      if (!bar) {
        bar=document.createElement("meter");
        bar.max=100;
        bar.setAttribute("aria-label","Memory used, percent");
        memory.append(bar);
      }
      bar.value=row[2];
    }
  }

  // Match the native default order. Only permute the displayed rows. Task
  // links and the selected machine still refer to the original host indices.
  function machineOrder() {
    const peers=data.hosts.slice(1).map((m,i)=>({index:i+1,name:m.name.toLowerCase()}));
    peers.sort((a,b)=>a.name<b.name?-1:a.name>b.name?1:0);
    return [0,...peers.map(p=>p.index)];
  }

  // Replay only uses the plots already shared with this browser. Each
  // machine's ages are relative to its own last sample, so align by stamp.
  const slider=$("playhead"), tracks=$("tracks");
  function setReplay(open) {
    clearCursor();
    replay=open?{seconds:300,key:"cpu"}:undefined;
    $("replayToggle").setAttribute("aria-pressed",String(open));
    $("replay").hidden=!open;
    cards.hidden=$("list").hidden=$("prompts").hidden=open;
    page.querySelector("footer span+span").textContent=open?
      "Slide across a graph to compare hosts. Esc returns to the dashboard.":
      "Inspect a graph or select its title for detail.";
    if (open) {
      $("rows").replaceChildren();
      lastLines=undefined;
    } else {
      tracks.replaceChildren();
      for (const id of ["replayTime","replayScale","replayFrom"]) $(id).textContent="";
      slider.removeAttribute("aria-valuetext");
      slider.value=0;
    }
  }
  function loadReplay() {
    const r=replay, [a,b]=spec[r.key][1];
    const hosts=machineOrder().map(i=>data.hosts[i]).filter(h=>!h.guest);
    r.end=Math.max(0,...hosts.map(h=>h.plot.stamp));
    r.span=r.seconds*1000;
    if (r.at<r.end-r.span || r.at>r.end+5) r.at=undefined;
    let peak=b?1:100;
    select("metric","metric",r.key);
    tracks.className=r.key;
    while (tracks.children.length>hosts.length) tracks.lastChild.remove();
    r.lanes=hosts.map((host,i)=>{
      const points=[];
      for (const p of host.plot.points) {
        const age=r.end-host.plot.stamp+p[0];
        if (age>r.span) continue;
        const v=b?(number(p[a]) && number(p[b]) ? p[a]+p[b] : null):p[a];
        if (number(v)) peak=Math.max(peak,v);
        points.push([age,v]);
      }
      let node=tracks.children[i];
      if (!node) {
        node=document.createElement("div");
        node.className="track";
        const canvas=document.createElement("canvas");
        canvas.setAttribute("aria-hidden","true");
        canvas.onpointermove=canvas.onpointerdown=e=>{
          if (!replay) return;
          const rect=canvas.getBoundingClientRect();
          const fraction=Math.max(0,Math.min(1,(e.clientX-rect.left-2)/(rect.width-4)));
          slider.value=Math.round(fraction*slider.max);
          slider.oninput();
        };
        node.append(document.createElement("b"),canvas,document.createElement("output"));
        tracks.append(node);
      }
      node.firstChild.textContent=node.firstChild.title=host.name;
      return {host,plot:{stamp:r.end,points,bursts:[]},canvas:node.children[1],
        output:node.lastChild,cols:[1]};
    });
    r.format=b?rate:percent;
    for (const lane of r.lanes) lane.plot.sharedMax=peak;
    const title={cpu:"CPU",memory:"RAM",disk:"Read + write",network:"Down + up"}[r.key];
    $("replayScale").textContent=title+" · 0–"+(b?rate(peak):"100%");
    $("replayFrom").textContent="−"+shortTime(r.seconds);
    slider.max=r.span/data.interval;
    slider.disabled=!r.end;
    $("resume").hidden=true;
  }
  function drawReplay() {
    const r=replay, at=r.at??r.end, age=r.end-at;
    let count=0, highest, ties=0;
    for (const lane of r.lanes) {
      const {host,plot,output}=lane, rows=plot.points;
      // Never extend a disconnected host's last reading to the cursor.
      const tolerance=host.live?data.interval:0;
      const row=age+tolerance>=rows.at(-1)?.[0] ? nearest(rows,age) : undefined;
      const v=row?.[1];
      const box=WinResCharts.prepare(lane,plot,rows,r.seconds,data.gap_ms);
      WinResCharts.paint(lane,box,0,0,{at,row},false,value);
      const shown=r.format(v);
      if (output.textContent!==shown) output.textContent=shown;
      if (number(v)) {
        count++;
        if (!highest || v>highest.v) { highest={v,name:host.name}; ties=1; }
        else if (v===highest.v) ties++;
      }
    }
    slider.value=Math.round((r.span-age)/data.interval);
    const when=r.end?localTime(at):dash;
    slider.setAttribute("aria-valuetext",when);
    $("replayTime").textContent=when;
    $("latest").disabled=r.at===undefined;
    $("topic").textContent="Replay";
    const metric={cpu:"CPU use",memory:"RAM use",disk:"disk I/O",network:"network traffic"}[r.key];
    const text=highest?
      (ties>1?ties+" hosts tied for highest "+metric:highest.name+" had the highest "+metric)+
      " at "+r.format(highest.v)+". "+count+" of "+r.lanes.length+(r.lanes.length===1?" host":" hosts")+" reported.":
      "No readings here. Try another time or metric.";
    if ($("speech").textContent!==text) $("speech").textContent=text;
    page.querySelector(".scene").dataset.pose=highest?"1":"2";
  }

  function table() {
    const panel=$("list"), rows=$("rows"), m=view();
    const machines=tab==="swarm", containers=tab==="containers";
    const lines=machines?data.hosts:containers?m.containers:m.tasks;
    const hostCPU=machine<0?"CPU share":"CPU";
    const titles=machines?["Machine ↑","CPU","Memory","Read / write","Down / up"]:[containers?"Container":"Process",containers?"CPU":hostCPU,"Memory"];
    select("tabs","tab",tab);
    panel.classList.toggle("simple",!machines);
    cells($("columns"),titles.map(t=>[t]));
    const key=machine+"/"+tab;
    if (lastLines!==key) { rows.replaceChildren(); rows.scrollTop=0; lastLines=key; }
    $("counts").textContent=containers?"100% = one core":machines ? lines.length+" listed" : (lines.length ? "Top "+lines.length+" by CPU" : "");
    if (!lines?.length) {
      const message=containers ? lines ? "No running containers." : "No container data is shared here. This PC only collects it in an open Containers view or an opted-in host detail." : "No current process data for this view.";
      if (rows.textContent!==message) {
        const p=document.createElement("p"); p.textContent=message; rows.replaceChildren(p);
      }
      return;
    }
    if (rows.firstElementChild?.tagName==="P") rows.replaceChildren();
    while (rows.children.length>lines.length) rows.lastChild.remove();
    const order=machines?machineOrder():null;
    lines.forEach((item,i)=>{
      const host=machines?order[i]:item.host, actionable=Number.isInteger(host);
      const line=machines?lines[host]:item;
      let node=actionable?hostRow(rows,i,host):rows.children[i];
      if (!node) {
        node=document.createElement("div");
        rows.append(node);
      }
      node.className="columns";
      if (machines) {
        const p=line.live?current(line):undefined;
        const text=[line.chip,line.guest?"Guest":"",line.state.toLowerCase()==="live"?"":line.state].filter(Boolean).join(" · ");
        cells(node,[[line.name,text],[percent(p?.[1])],
          line.memory?[bytes(line.memory[0]),"of "+bytes(line.memory[1])]:[percent(p?.[2])],
          [rate(p?.[3]),rate(p?.[4])],[rate(p?.[5]),rate(p?.[6])]]);
        hostIndicators(node,line,p);
      } else {
        cells(node,[[line.name,data.hosts[line.host]?.name],[percent(line.cpu),containers?"per core":""],[bytes(line.ram)]]);
      }
    });
  }
  function render(animate=false) {
    const m=view();
    if (replay && m.state==="Not monitoring") setReplay(false);
    $("replayToggle").hidden=machine>=0 || m.state==="Not monitoring";
    $("scope").hidden=machine>0;
    $("back").hidden=machine<=0;
    $("headline").textContent=machine>0 ? m.name : m.chip+(m.live?"":" · "+m.state);
    $("headline").title=m.name+" · "+m.chip+" · "+m.state;
    $("foot").textContent=m.name+(machine>0 && m.chip?" · "+m.chip:"")+" · "+m.state+" · "+data.interval/1000+"s sampling";
    select("scope","scope",machine===0?"local":"swarm");
    select("range","range",replay?.seconds??range);
    ranking();
    if (replay) loadReplay();
    else table();
    drawNow(animate);
  }
  function update(next) {
    const first=!data;
    appearance(next.theme, next.theme_revision, next.appearance);
    // A saved slot can move or be reused. Follow only the same in-memory
    // peer and leave the detail if it was removed, regardless of its label.
    const selected=!first && machine>0;
    const id=selected && view().id;
    if (selected) machine=next.hosts.findIndex(m=>m.id===id);
    const changed=selected && machine<0;
    data=next;
    if (first || changed) {
      machine=changed || data.scope==="swarm" ? -1 : 0;
      tab=machine<0?"swarm":data.tab;
      detail=undefined;
      topic="recap";
      clearCursor();
      $("notice").hidden=true;
      page.hidden=false;
      build();
    }
    render(!first && !changed);
  }
  function clear() {
    cancelAnimationFrame(frame);
    if (replay) setReplay(false);
    clearCursor();
    if (!data) return;
    data=priorStamp=lastLines=undefined;
    appearance("night");
    models=[];
    page.hidden=true;
    cards.replaceChildren();
    for (const id of ["rows","columns","headline","topic","speech","foot","counts","reporters","ranking"]) $(id).replaceChildren();
    $("headline").removeAttribute("title");
    page.querySelector(".scene").removeAttribute("data-pose");
  }

  $("back").onclick=()=>go(-1);
  $("resume").onclick=resume;
  $("replayToggle").onclick=()=>{
    if (!data || machine>=0) return;
    setReplay(!replay);
    render();
    page.parentElement.scrollTop=0;
  };
  for (const b of $("metric").children) b.onclick=()=>{
    if (!replay) return;
    replay.key=b.dataset.metric;
    render();
  };
  slider.oninput=()=>{
    if (!replay) return;
    const at=replay.end-replay.span+Number(slider.value)*data.interval;
    if (replay.at===at) return;
    replay.at=at;
    drawReplay();
  };
  $("latest").onclick=()=>{
    if (!replay) return;
    replay.at=undefined;
    drawReplay();
  };
  for (const b of $("scope").children) b.onclick=()=>go(b.dataset.scope==="local"?0:-1);
  for (const b of $("range").children) b.onclick=()=>{
    if (!data) return;
    clearCursor();
    if (replay) replay.seconds=Number(b.dataset.range);
    else range=Number(b.dataset.range);
    render();
  };
  for (const b of $("tabs").children) b.onclick=()=>{
    if (!data) return;
    tab=b.dataset.tab; table();
  };
  for (const b of $("prompts").children) b.onclick=()=>{
    if (!data) return;
    clearCursor(); topic=b.dataset.answer; drawNow();
  };
  addEventListener("keydown",e=>{
    if (!data || e.key!=="Escape") return;
    if (replay) $("replayToggle").click();
    else if (cursor) resume();
    else if (detail) cards.querySelector(".heading").click();
    else if (machine>0) go(-1);
  });
  const resize=new ResizeObserver(()=>{ if (data) drawNow(); });
  resize.observe(cards);
  resize.observe(tracks);
  return {update,clear};
})();
