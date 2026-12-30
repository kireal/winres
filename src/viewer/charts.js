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

  // Work in elapsed time, not sample indices. A rate covers the interval
  // ending at its stamp. RAM and temperature belong to the nearest poll.
  // Never stretch an isolated reading across a pause or a missing poll.
  function levels(rows,col,gap,span,n) {
    const cells=Array.from({length:n},()=>({sum:0,weight:0,peak:-1}));
    const instant=col===2 || col===8;
    for (let i=0;i<rows.length;i++) {
      const age=rows[i][0], v=rows[i][col];
      if (!Number.isFinite(v)) continue;
      const before=rows[i-1]?.[0]-age, after=age-rows[i+1]?.[0];
      const start=before<=gap && (!instant || Number.isFinite(rows[i-1][col])) ?
        age+(instant?before/2:before) : age;
      const end=instant && after<=gap && Number.isFinite(rows[i+1][col]) ? age-after/2 : age;
      // Multiply the millisecond stamps first so an exact cell boundary
      // cannot leak a sliver of a peak into its neighbor.
      const a=n-n*start/span, b=n-n*end/span;
      const first=Math.min(n-1,Math.max(0,Math.floor(a)));
      const last=Math.min(n,Math.max(first+1,Math.ceil(b)));
      for (let j=first;j<last;j++) {
        const weight=Math.max(0,Math.min(j+1,b)-Math.max(j,a)), cell=cells[j];
        cell.sum+=weight*v;
        cell.weight+=weight;
        if (v>cell.peak) { cell.peak=v; cell.age=age; }
      }
    }
    return cells;
  }

  // Rasterize once per snapshot in backing pixels. Dragging the cursor or
  // animating a sample then costs a single blit, even on a full-width plot.
  function analyzer({cols,paint},{bitmap,w,h,seconds,max,y,dpr},rows,gap) {
    const ctx=bitmap.getContext("2d"), dx=bitmap.width/w, dy=bitmap.height/h;
    const n=Math.min(176,Math.max(1,Math.round((w-4)/5.5)));
    const pitch=(w-4)*dx/n, space=Math.max(1,Math.round(.75*dpr));
    ctx.fillStyle=paint.inset;
    ctx.fillRect(0,0,bitmap.width,bitmap.height);
    return cols.map((col,i)=>{
      const zero=Math.round(y(0,col)*dy), top=Math.round(y(max,col)*dy);
      const count=Math.min(56,Math.max(1,Math.floor(Math.abs(top-zero)/Math.max(3.15*dy,space+1))));
      const height=(top-zero)/count, color=paint.colors[i];
      const ramp=ctx.createLinearGradient(0,zero,0,top);
      ramp.addColorStop(0,color+"4d"); ramp.addColorStop(1,color);
      const caps=new Path2D(), cells=levels(rows,col,gap,seconds*1000,n);
      cells.forEach(({sum,weight,peak},j)=>{
        const x=Math.round(2*dx+j*pitch+space/2), width=Math.round(2*dx+(j+1)*pitch-space/2)-x;
        const lit=weight ? Math.floor(count*sum/weight/max) : 0;
        for (let k=0;k<count;k++) {
          const a=Math.round(zero+k*height), b=Math.round(zero+(k+1)*height);
          ctx.fillStyle=k<lit ? ramp : "#10141a";
          ctx.fillRect(x,Math.min(a,b),width,Math.abs(a-b)-space);
        }
        if (peak>=0) {
          const py=Math.round(y(peak,col)*dy);
          caps.rect(x,py,width,Math.sign(height)*Math.round(1.5*dy));
        }
      });
      ctx.fillStyle=color; ctx.fill(caps);
      ctx.fillStyle="#ffffff35"; ctx.fill(caps);
      return {col,cells};
    });
  }

  // Reuse the measured geometry and vector paths through every animation
  // frame and cursor movement. Only new data, a resize or a time-range
  // change requires rebuilding them.
  function prepare(model,plot,rows,seconds,gap) {
    const {canvas,cols,cache}=model;
    const display=document.documentElement.dataset;
    const theme=display.revision || display.theme;
    const rect=canvas.getBoundingClientRect(), w=rect.width, h=rect.height;
    if (w<=0 || h<=0) return;
    const dpr=Math.min(2,window.devicePixelRatio||1);
    if (cache && cache.theme===theme && cache.plot===plot && cache.seconds===seconds && cache.w===w && cache.h===h && cache.dpr===dpr) return cache;
    // Re-read the two series and the backing surfaces only on a theme change.
    // Keep the current chart, focus and time cursor in place.
    if (!model.paint || model.paint.theme!==theme) {
      const style=getComputedStyle(canvas);
      const get=key=>style.getPropertyValue("--"+key).trim();
      model.paint={theme,colors:[get("color"),get("other")],surface:get("panel"),inset:get("inset"),ticks:get("line"),cursor:get("text")};
    }
    const {colors}=model.paint;
    const width=Math.round(w*dpr),height=Math.round(h*dpr);
    if (canvas.width!==width) canvas.width=width;
    if (canvas.height!==height) canvas.height=height;
    const ctx=canvas.getContext("2d");
    ctx.setTransform(width/w,0,0,height/h,0,0);
    const max=plot.sharedMax??ceiling(cols,rows), old=cache?.max||max;
    const x=age=>2+(w-4)*(1-age/(seconds*1000));
    // Only opposite directions can share a meter. Keep overlaid series
    // and the shared-scale cross-host replay lanes as curves.
    const pair=cols.length===2 && ((cols[0]===3 && cols[1]===4) || (cols[0]===5 && cols[1]===6));
    const led=display.graphs==="levels" && plot.sharedMax==null && (pair || cols.length===1);
    const mirrored=led && pair;
    const base=mirrored?h/2:h-2;
    const y=(v,col)=>{
      const fraction=Math.min(1,Math.max(0,v/max));
      if (mirrored) return base+(col===cols[1]?1:-1)*(2+fraction*(base-5));
      return base-fraction*(h-5);
    };
    const lines=led?[]:cols.map((col,i)=>{
      const gradient=ctx.createLinearGradient(0,0,0,h);
      gradient.addColorStop(0,colors[i]+"52"); gradient.addColorStop(1,colors[i]+"08");
      return {...trace(rows,col,gap,x,y,base),gradient};
    });
    const grid=new Path2D();
    for (let i=0;i<5;i++) {
      const py=Math.round(base*i/4)+.5;
      grid.moveTo(0,py); grid.lineTo(w,py);
    }
    if (display.theme!=="studio") {
      for (let i=1;i<6;i++) {
        const px=Math.round(w*i/6)+.5;
        grid.moveTo(px,0); grid.lineTo(px,h);
      }
    }
    let peak;
    if (seconds===60) {
      for (const [col,age] of plot.bursts) {
        if (!cols.includes(col)) continue;
        const v=rows.find(p=>p[0]===age)?.[col];
        if (Number.isFinite(v) && (!peak || v>peak.v)) peak={v,age,col};
      }
    }
    const box={ctx,w,h,base,old,max,x,y,lines,grid,peak,plot,seconds,dpr,theme,mirrored};
    if (led) {
      const bitmap=cache?.bitmap || document.createElement("canvas");
      if (bitmap.width!==width) bitmap.width=width;
      if (bitmap.height!==height) bitmap.height=height;
      box.bitmap=bitmap;
      box.meters=analyzer(model,box,rows,gap);
    }
    model.cache=box;
    return model.cache;
  }

  function paint(model,box,shift,remaining,cursor,detail,value) {
    if (!box) return;
    const {ctx,w,h,base,x,y,max,old,lines,grid,peak,plot}=box, {cols,paint:{colors,surface,ticks}}=model;
    const dot=(px,py,c,radius)=>{
      ctx.beginPath(); ctx.arc(px,py,radius,0,2*Math.PI);
      ctx.fillStyle=c; ctx.fill(); ctx.lineWidth=1.3; ctx.strokeStyle=surface; ctx.stroke();
    };
    ctx.clearRect(0,0,w,h);
    ctx.strokeStyle=ticks; ctx.lineWidth=1;
    if (box.bitmap) {
      ctx.fillStyle=model.paint.inset;
      ctx.fillRect(0,0,w,h);
    } else ctx.stroke(grid);
    ctx.save();
    // The interpolated scale stays between the previous and current bounds.
    // Keep the baseline anchored and reveal the new sample from the right.
    const scale=max/(max+(old-max)*remaining);
    const offset=x(0)-x(shift);
    ctx.translate(offset,base);
    ctx.scale(1,scale);
    ctx.translate(0,-base);
    if (box.bitmap) {
      box.offset=offset;
      box.scale=scale;
      ctx.imageSmoothingEnabled=false;
      ctx.drawImage(box.bitmap,0,0,w,h);
    }
    ctx.lineJoin="round";
    lines.forEach(({line,area,dots,gradient},i)=>{
      ctx.fillStyle=gradient;
      ctx.fill(area);
      ctx.lineWidth=(detail?2.5:1.8)/Math.max(1,scale);
      ctx.strokeStyle=colors[i]; ctx.stroke(line);
      dots.forEach(([px,py])=>dot(px,py,colors[i],2.8));
    });
    ctx.restore();
    if (box.mirrored) {
      ctx.fillStyle=ticks;
      ctx.fillRect(0,Math.floor(base),w,1);
    }
    box.label=undefined;
    if (cursor) {
      const px=Math.min(w-1,Math.max(1,x(plot.stamp-cursor.at)));
      ctx.strokeStyle=model.paint.cursor; ctx.lineWidth=1;
      ctx.beginPath(); ctx.moveTo(px,0); ctx.lineTo(px,h); ctx.stroke();
      cols.forEach((col,i)=>{
        if (Number.isFinite(cursor.row?.[col])) dot(px,y(cursor.row[col],col),colors[i],3.8);
      });
    } else if (peak) {
      // Keep the label and its touch target on the moving trace. A new
      // sample can start outside the canvas during a scale transition.
      const px=x(peak.age)+offset, py=base+(y(peak.v,peak.col)-base)*scale;
      if (px>w || py<0 || py>h) return;
      const color=colors[cols.indexOf(peak.col)];
      ctx.font="bold "+(w<235?"10":"12")+"px ui-monospace,Menlo,monospace";
      const title=peak.title??=value(peak.col,peak.v);
      const width=peak.width??=Math.ceil(ctx.measureText(title).width)+10;
      const left=Math.max(0,Math.min(w-width,px-width/2));
      const top=py>24?py-23:py+6;
      box.label={left,top,width,px,py};
      ctx.fillStyle=surface; ctx.fillRect(left,top,width,17);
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
    const dx=Math.abs(px-(label?.px??x(peak.age))), dy=Math.abs(py-(label?.py??y(peak.v,peak.col)));
    if (press ? dx*dx+dy*dy<=81 : dx<1 && dy<5) return peak.age;
  }
  // A brief peak can sit several polls away from the center of its column.
  // Only a direct hit on its cap overrides ordinary horizontal inspection.
  function capAt(box,px,py) {
    if (!box?.meters) return;
    const {col,cells}=box.meters[box.mirrored && py>box.base?1:0];
    const cell=cells[Math.floor((px-box.offset-2)/(box.w-4)*cells.length)];
    if (cell?.age===undefined) return;
    const center=box.base+(box.y(cell.peak,col)-box.base)*box.scale;
    if (Math.abs(py-center)<=2) return cell.age;
  }
  return {prepare,paint,burstAt,capAt};
})();
