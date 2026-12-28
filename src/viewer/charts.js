// Same scales and shape-preserving curve as ui/chart.rs. The recorded
// samples remain the only possible cursor readings. This module owns no
// network connections, timers, measurements or page navigation.
const WinResCharts = (() => {
  "use strict";

  function ceiling(cols,rows) {
    if (cols[0]===2) return 100;
    let high=0;
    for (const row of rows) for (const col of cols) high=Math.max(high,row[col]||0);
    if (cols[0]===8) return Math.max(100,Math.ceil(high/10)*10);
    if (cols.length===1) return [5,10,20,25,40,50,75,100].find(v=>v>=high*1.05)||100;
    const target=Math.max(1024,high*1.1);
    const unit=2**Math.floor(Math.log2(target));
    return Math.ceil(target/unit*4)*unit/4;
  }

  // Render a monotone cubic as one native canvas Bézier. Flat regions,
  // reversals and the ends of a run all have horizontal tangents.
  const slope=(a,b)=>(b[1]-a[1])/Math.max(.001,b[0]-a[0]);
  const tangent=(l,r)=>l*r<=0 ? 0 : 2*l*r/(l+r);
  function segment(line,area,points,base) {
    const start=points[0];
    line.moveTo(...start);
    area.moveTo(start[0],base); area.lineTo(...start);
    let left=0;
    for (let i=1;i<points.length;i++) {
      const a=points[i-1], b=points[i], c=points[i+1];
      const right=c?tangent(slope(a,b),slope(b,c)):0;
      const dx=(b[0]-a[0])/3;
      if (dx>.43 && Math.abs(a[1]-b[1])>.25) {
        for (const path of [line,area]) {
          path.bezierCurveTo(a[0]+dx,a[1]+dx*left,b[0]-dx,b[1]-dx*right,...b);
        }
      } else {
        line.lineTo(...b); area.lineTo(...b);
      }
      left=right;
    }
    area.lineTo(points.at(-1)[0],base); area.closePath();
  }

  function trace(rows,col,gap,x,y,base) {
    const line=new Path2D(), area=new Path2D(), dots=[], points=[];
    const finish=()=>{
      if (points.length===1) dots.push(points[0]);
      else if (points.length) segment(line,area,points,base);
      points.length=0;
    };
    let previous;
    for (const row of rows) {
      const valid=Number.isFinite(row[col]);
      if (!valid || previous-row[0]>gap) finish();
      if (valid) points.push([x(row[0]),y(row[col])]);
      previous=row[0];
    }
    finish();
    return {line,area,dots};
  }

  // Reuse the measured geometry and vector paths through every animation
  // frame and cursor movement. Only new data, a resize or a time-range
  // change requires rebuilding them.
  function prepare(model,plot,rows,seconds,gap) {
    const {canvas,cols,colors,cache}=model;
    const rect=canvas.getBoundingClientRect(), w=rect.width, h=rect.height;
    if (w<=0 || h<=0) return;
    const dpr=Math.min(2,window.devicePixelRatio||1);
    if (cache && cache.plot===plot && cache.seconds===seconds && cache.w===w && cache.h===h && cache.dpr===dpr) return cache;
    const width=Math.round(w*dpr),height=Math.round(h*dpr);
    if (canvas.width!==width) canvas.width=width;
    if (canvas.height!==height) canvas.height=height;
    const ctx=canvas.getContext("2d");
    ctx.setTransform(width/w,0,0,height/h,0,0);
    const max=plot.sharedMax??ceiling(cols,rows), old=cache?.max||max;
    const x=age=>2+(w-4)*(1-age/(seconds*1000));
    const base=h-2;
    const y=v=>base-Math.min(1,Math.max(0,v/max))*(h-5);
    const lines=cols.map((col,i)=>{
      const gradient=ctx.createLinearGradient(0,0,0,h);
      gradient.addColorStop(0,colors[i]+"52"); gradient.addColorStop(1,colors[i]+"08");
      return {...trace(rows,col,gap,x,y,base),gradient};
    });
    const grid=new Path2D();
    for (let i=0;i<5;i++) {
      const py=Math.round(base*i/4)+.5;
      grid.moveTo(0,py); grid.lineTo(w,py);
    }
    for (let i=1;i<6;i++) {
      const px=Math.round(w*i/6)+.5;
      grid.moveTo(px,0); grid.lineTo(px,h);
    }
    let peak;
    if (seconds===60) {
      for (const [col,age] of plot.bursts) {
        if (!cols.includes(col)) continue;
        const v=rows.find(p=>p[0]===age)?.[col];
        if (Number.isFinite(v) && (!peak || v>peak.v)) peak={v,age,col};
      }
    }
    model.cache={ctx,w,h,base,old,max,x,y,lines,grid,peak,plot,seconds,dpr};
    return model.cache;
  }

  function paint(model,box,shift,remaining,cursor,detail,value) {
    if (!box) return;
    const {ctx,w,h,base,x,y,max,old,lines,grid,peak,plot}=box, {cols,colors}=model;
    const dot=(px,py,c,radius)=>{
      ctx.beginPath(); ctx.arc(px,py,radius,0,2*Math.PI);
      ctx.fillStyle=c; ctx.fill(); ctx.lineWidth=1.3; ctx.strokeStyle="#0c1221"; ctx.stroke();
    };
    ctx.clearRect(0,0,w,h);
    ctx.strokeStyle="#263650"; ctx.lineWidth=1;
    ctx.stroke(grid);
    ctx.save();
    // The interpolated scale stays between the previous and current bounds.
    // Keep the baseline anchored and reveal the new sample from the right.
    const scale=max/(max+(old-max)*remaining);
    const offset=x(0)-x(shift);
    ctx.translate(offset,base);
    ctx.scale(1,scale);
    ctx.translate(0,-base);
    ctx.lineJoin="round";
    lines.forEach(({line,area,dots,gradient},i)=>{
      ctx.fillStyle=gradient;
      ctx.fill(area);
      ctx.lineWidth=(detail?2.5:1.8)/Math.max(1,scale);
      ctx.strokeStyle=colors[i]; ctx.stroke(line);
      dots.forEach(([px,py])=>dot(px,py,colors[i],2.8));
    });
    ctx.restore();
    box.label=undefined;
    if (cursor) {
      const px=Math.min(w-1,Math.max(1,x(plot.stamp-cursor.at)));
      ctx.strokeStyle="#cddbef"; ctx.lineWidth=1;
      ctx.beginPath(); ctx.moveTo(px,0); ctx.lineTo(px,h); ctx.stroke();
      cols.forEach((col,i)=>{
        if (Number.isFinite(cursor.row?.[col])) dot(px,y(cursor.row[col]),colors[i],3.8);
      });
    } else if (peak) {
      // Keep the label and its touch target on the moving trace. A new
      // sample can start outside the canvas during a scale transition.
      const px=x(peak.age)+offset, py=base+(y(peak.v)-base)*scale;
      if (px>w || py<0) return;
      const color=colors[cols.indexOf(peak.col)];
      ctx.font="bold "+(w<235?"10":"12")+"px ui-monospace,Menlo,monospace";
      const title=peak.title??=value(peak.col,peak.v);
      const width=peak.width??=Math.ceil(ctx.measureText(title).width)+10;
      const left=Math.max(0,Math.min(w-width,px-width/2));
      const top=py>24?py-23:py+6;
      box.label={left,top,width,px,py};
      ctx.fillStyle="#101826"; ctx.fillRect(left,top,width,17);
      ctx.fillStyle=color; ctx.fillText(title,left+5,top+12);
      dot(px,py,color,3.6);
    }
  }
  // On a narrow phone consecutive readings can be barely a pixel apart.
  // Tapping the marker or its visible label selects the exact burst. Allow
  // precise horizontal scrubbing anywhere else, including across gaps.
  function burstAt(box,px,py,press) {
    if (!box?.peak) return;
    const {label,peak,x,y}=box;
    if (press && label && px>=label.left && px<=label.left+label.width &&
        py>=label.top && py<=label.top+17) return peak.age;
    const dx=Math.abs(px-(label?.px??x(peak.age))), dy=Math.abs(py-(label?.py??y(peak.v)));
    if (press ? dx*dx+dy*dy<=81 : dx<1 && dy<5) return peak.age;
  }
  return {prepare,paint,burstAt};
})();
