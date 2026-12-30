// Test the offline comparison in the same isolated frames as the viewer.
(() => {
  const el = id => document.getElementById(id);
  const click = selector => document.querySelector(selector).click();
  function check(ok, message) {
    if (!ok) throw new Error(message);
  }
  const screen = el("primary"), second = el("secondary");
  const fits = label => check(document.documentElement.scrollWidth <= innerWidth + 1, label + " width");
  check(innerWidth === window.expectedWidth && screen.src.endsWith("/cascade-dashboard.png"), "default");
  const choose = theme => click('#themes [data-theme="' + theme + '"]');
  const view = name => click('#views [data-view="' + name + '"]');
  const key = value => document.dispatchEvent(new KeyboardEvent("keydown", {key:value}));
  for (const pack of WinResPresets) {
    choose(pack.id);
    fits(pack.id);
    check(screen.alt.startsWith(pack.name) && screen.src.endsWith("/" + pack.id + "-dashboard.png"), pack.name);
    check(el("guide-mark").getAttribute("aria-label") === pack.guide.name, pack.id + " guide");
    check(el("guide-mark").style.backgroundImage.includes("/" + pack.id + "/" + pack.guide.portrait), "portrait");
  }
  key("6");
  check(screen.src.endsWith("/fluent-dashboard.png") && !el("install").hidden, "installable pack");
  check(el("guide-mark").classList.contains("single") && el("guide-mark").style.backgroundImage.includes("/fluent/pulse.png"), "static guide");
  check(getComputedStyle(document.querySelector('#themes [data-theme="fluent"] .art')).backgroundSize === "cover", "static card uses one image");
  view("companions");
  click('[data-pose="3"]');
  check(document.querySelector("#desks .art").style.backgroundPositionY === "center", "single pose stays centered");
  view("dashboard");
  key("4");
  check(el("install").hidden && !el("guide-mark").classList.contains("single"), "return to preset");
  key("c");
  check(!el("divider").hidden && !second.hidden && second.src !== screen.src, "comparison");
  el("split").value = 27;
  el("split").dispatchEvent(new Event("input"));
  check(el("screen").style.getPropertyValue("--pos") === "27%", "divider position");
  const prev = screen.src, oldRight = second.src;
  el("swap").click();
  check(screen.src === oldRight && second.src === prev, "swap");
  el("right-name").value = "winamp";
  el("right-name").dispatchEvent(new Event("change"));
  for (const name of ["compact", "settings", "edit", "layout", "cpu", "memory", "network", "disk", "power", "gpu"]) {
    if (name === "layout") click('[data-layout="layout"]');
    else if (["compact", "settings", "edit"].includes(name)) view(name);
    else {
      view("details");
      click('[data-panel="' + name + '"]');
    }
    fits(name);
    check(second.src.endsWith("/winamp-" + name + ".png"), name + " artwork");
    check(el("other-original").href === second.src && el("original").href === screen.src, "full size");
  }
  view("companions");
  fits("companions");
  for (let i = 0; i < 5; ++i) {
    click('[data-pose="' + i + '"]');
    check(el("desks").children.length === 2 && el("desks").textContent.includes("Riff"), "comparison guides");
    check(document.querySelector("#desks .art").style.backgroundPositionY === i * 25 + "%", "pose " + i);
  }
  key("Escape");
  check(el("desks").children.length === 1 && el("pair").hidden, "single");
  return "pass";
})()
