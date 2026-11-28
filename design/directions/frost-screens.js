// Mockup only: more Frost screens for directions.html (?d=h|i&s=<screen>).
// Uses the helpers in directions.html (I, NI, APP, DK, titlebar, files, settings, bar), resolved at call time.
document.head.insertAdjacentHTML("beforeend", `<style>
:is(.dir-h,.dir-i) .fb { height: 40px; padding: 0 18px; border-radius: var(--r-ctl); display: inline-flex; align-items: center; gap: 8px; font-size: 14.5px; font-weight: 700; background: var(--soft); color: var(--ink); }
:is(.dir-h,.dir-i) .fb.p { background: var(--accent); color: var(--accfg, #fff); }
:is(.dir-h,.dir-i) .fb.d { background: #d92d20; color: #fff; }
:is(.dir-h,.dir-i) .fb .i { font-size: 17px; }
:is(.dir-h,.dir-i) .pnl { position: absolute; color: var(--ink); border-radius: 10px; overflow: hidden;
  background: var(--grain), rgba(240,244,251,.86); background-size: 160px 160px, auto; backdrop-filter: blur(40px) saturate(1.6);
  box-shadow: 0 0 0 1px var(--edge), 0 8px 24px -10px var(--shadow); }
.dir-i .pnl { background: linear-gradient(rgba(22,26,35,.86), rgba(22,26,35,.86)), var(--grain), rgba(22,26,35,.9); background-size: auto, 160px 160px, auto; }
:is(.dir-h,.dir-i) .hair { height: 1px; background: rgba(20,40,80,.1); } .dir-i .hair { background: rgba(255,255,255,.07); }
:is(.dir-h,.dir-i) .mut { color: var(--ink2); } :is(.dir-h,.dir-i) .mut3 { color: var(--ink3); }
:is(.dir-h,.dir-i) .cap { font-size: 12px; font-weight: 800; letter-spacing: .07em; text-transform: uppercase; color: var(--ink3); }
:is(.dir-h,.dir-i) .mi { width: 1em; height: 1em; flex: none; }

/* approval panel */
.apv { left: 50%; top: 200px; width: 640px; transform: translateX(-50%); }
.apv .hd { display: flex; gap: 16px; align-items: center; padding: 24px 26px 18px; }
.apv .hd .mi { font-size: 48px; }
.apv .hd b { display: block; font-size: 20px; font-weight: 800; }
.apv .hd span { font-size: 14px; }
.apv .act { margin: 0 26px; padding: 16px 18px; border-radius: 6px; background: var(--pane); }
.apv .act b { font-size: 17px; font-weight: 800; display: block; margin-bottom: 10px; }
.apv .fl { display: flex; align-items: center; gap: 12px; height: 40px; font-size: 14.5px; font-weight: 600; }
.apv .fl svg.appicon { width: 30px; height: 30px; flex: none; } .apv .fl em { margin-left: auto; font-style: normal; font-size: 13px; }
.apv .facts { padding: 16px 26px 4px; display: grid; gap: 10px; font-size: 14px; font-weight: 600; }
.apv .facts div { display: flex; gap: 10px; align-items: center; } .apv .facts .i { font-size: 18px; color: var(--accent); }
.apv .ft { display: flex; align-items: center; gap: 10px; padding: 18px 26px 22px; }
.apv .ft .tr { margin-right: auto; display: flex; gap: 8px; align-items: center; font-size: 13px; font-weight: 600; }

/* control centre + notifications */
.cc { right: 520px; bottom: 102px; width: 440px; padding: 18px; }
.cc .tiles { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
.cc .tl { display: flex; align-items: center; gap: 12px; height: 64px; padding: 0 14px; border-radius: 6px; background: var(--pane); }
.cc .tl .mi { font-size: 28px; } .cc .tl b { display: block; font-size: 14.5px; font-weight: 700; } .cc .tl span { font-size: 12.5px; }
.cc .tl.on { background: var(--accent); } .cc .tl.on b { color: var(--accfg); } .cc .tl.on span { color: var(--accfg); opacity: .7; }
.cc .sl { display: flex; align-items: center; gap: 14px; height: 48px; margin-top: 6px; font-size: 20px; color: var(--ink2); }
.cc .sl .tr { flex: 1; height: 6px; border-radius: 6px; background: rgba(20,40,80,.12); position: relative; }
.dir-i .cc .sl .tr { background: rgba(255,255,255,.1); }
.cc .sl .tr i { position: absolute; left: 0; top: 0; bottom: 0; border-radius: 6px; background: var(--accent); }
.cc .sl .tr i::after { content: ""; position: absolute; right: -9px; top: -6px; width: 18px; height: 18px; border-radius: 99px; background: #fff; box-shadow: 0 1px 4px rgba(0,0,0,.3); }
.cc .bt { display: flex; align-items: center; gap: 10px; margin-top: 10px; padding-top: 14px; font-size: 14px; font-weight: 700; }
.cc .bt .i { font-size: 20px; } .cc .bt .sp { flex: 1; }
.cc .bt .ic { width: 38px; height: 38px; border-radius: 6px; display: grid; place-items: center; background: var(--pane); font-size: 18px; color: var(--ink2); }
.nt { right: 36px; width: 420px; padding: 16px 18px; }
.nt .h { display: flex; align-items: center; gap: 10px; font-size: 13px; font-weight: 700; }
.nt .h .mi { font-size: 22px; } .nt .h em { margin-left: auto; font-style: normal; font-weight: 600; color: var(--ink3); }
.nt b { display: block; font-size: 15.5px; font-weight: 800; margin-top: 10px; } .nt p { font-size: 14px; margin-top: 4px; color: var(--ink2); }
.nt .ac { display: flex; gap: 8px; margin-top: 14px; } .nt .fb { height: 34px; font-size: 13.5px; padding: 0 14px; }

/* lock */
.lock { position: absolute; inset: 0; color: #fff; text-align: center; }
.lock .tm { position: absolute; top: 210px; left: 0; right: 0; font-size: 168px; font-weight: 800; letter-spacing: -.04em; line-height: 1; text-shadow: 0 2px 16px rgba(0,20,60,.12); }
.lock .dt { position: absolute; top: 400px; left: 0; right: 0; font-size: 24px; font-weight: 700; opacity: .92; }
.lock .who { position: absolute; left: 50%; top: 640px; transform: translateX(-50%); display: flex; flex-direction: column; align-items: center; gap: 16px; }
.lock .av { width: 96px; height: 96px; border-radius: 99px; background: linear-gradient(150deg, #ffd8b0, #f08a5d); display: grid; place-items: center; font-size: 40px; font-weight: 800; color: #fff; box-shadow: 0 0 0 4px rgba(255,255,255,.4); }
.lock .nm { font-size: 22px; font-weight: 800; }
.lock .pw { position: relative; transform: none; left: auto; top: auto; width: 380px; height: 52px; display: flex; align-items: center; gap: 12px; padding: 0 8px 0 18px; text-align: left; font-size: 15px; font-weight: 600; }
.lock .pw .dots { flex: 1; letter-spacing: 4px; font-size: 18px; } .lock .pw .go { width: 38px; height: 38px; border-radius: 6px; display: grid; place-items: center; background: var(--accent); color: var(--accfg, #fff); font-size: 18px; }
.lock .hint { font-size: 14px; font-weight: 600; opacity: .85; }
.lock .st { position: absolute; right: 40px; bottom: 34px; display: flex; gap: 18px; font-size: 22px; }
.lock .ac { position: absolute; left: 40px; bottom: 34px; display: flex; gap: 10px; }
.lock .ac span { width: 48px; height: 48px; border-radius: 8px; display: grid; place-items: center; font-size: 22px; background: rgba(255,255,255,.18); backdrop-filter: blur(20px); }
.lock .ag { position: absolute; left: 50%; bottom: 40px; transform: translateX(-50%); display: flex; align-items: center; gap: 10px; font-size: 14px; font-weight: 700; padding: 0 16px; height: 40px; border-radius: 8px; background: rgba(255,255,255,.16); backdrop-filter: blur(20px); }

/* terminal */
.term .tabs { position: absolute; top: 0; left: 0; right: 150px; height: 46px; display: flex; align-items: flex-end; gap: 4px; padding: 0 10px; z-index: 2; }
.term .tab { height: 36px; padding: 0 16px; display: flex; align-items: center; gap: 10px; border-radius: 6px 6px 0 0; font-size: 13.5px; font-weight: 700; color: var(--ink2); }
.term .tab.on { background: var(--pane); color: var(--ink); } .term .tab .mi { font-size: 20px; }
.term .wbody { margin-top: 46px; }
.term .main { padding: 22px 28px; font-family: "JetBrains Mono", "SF Mono", Menlo, monospace; font-size: 15px; line-height: 1.7; }
.term .pr { color: var(--accent); font-weight: 700; } .term .ok { color: #16a34a; } .dir-i .term .ok { color: #4ade80; }
.term .ask { position: static; transform: none; width: auto; margin: 14px 0 18px; padding: 16px 18px; border-radius: 6px; background: var(--soft); font-family: Manrope, sans-serif; overflow: visible; box-shadow: none; }
.term .ask .q { font-size: 15px; font-weight: 700; display: flex; align-items: center; gap: 10px; }
.term .ask .q .i { color: var(--accent); font-size: 18px; }
.term .ask code { display: block; margin: 12px 0; padding: 12px 14px; border-radius: 5px; background: var(--pane); font-family: "JetBrains Mono", Menlo, monospace; font-size: 14.5px; box-shadow: inset 0 0 0 1px rgba(20,40,80,.08); }
.term .ask .why { font-size: 13.5px; color: var(--ink2); font-weight: 600; }
.term .ask .ac { display: flex; gap: 8px; margin-top: 14px; } .term .ask .fb { height: 34px; font-size: 13.5px; }
.term .out { color: var(--ink2); white-space: pre; }
.term .cur { display: inline-block; width: 9px; height: 19px; background: var(--accent); vertical-align: -3px; }

/* agents page */
.agl .ag { display: flex; align-items: center; gap: 16px; padding: 16px 18px; }
.agl .ag + .ag { border-top: 1px solid var(--line); }
.agl .ag .mi { font-size: 40px; }
.agl .ag .rt { flex: 1; } .agl .ag .rt b { font-size: 15.5px; font-weight: 800; display: block; } .agl .ag .rt span { font-size: 13px; color: var(--ink2); }
.agl .pill { font-size: 12.5px; font-weight: 800; padding: 5px 10px; border-radius: 5px; background: var(--accsoft); color: var(--accink); }
.agl .pill.idle { background: var(--pane); color: var(--ink2); }
.agl .grants { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 8px; }
.agl .grants i { font-style: normal; font-size: 12.5px; font-weight: 700; padding: 4px 9px; border-radius: 5px; background: var(--pane); color: var(--ink2); }
.agl .fb { height: 34px; font-size: 13.5px; padding: 0 14px; }
.tlg { margin-top: 10px; } .tlg div { display: flex; gap: 14px; align-items: baseline; padding: 9px 2px; font-size: 14px; font-weight: 600; }
.tlg em { font-style: normal; width: 54px; color: var(--ink3); font-size: 13px; } .tlg u { text-decoration: none; color: var(--accent); margin-left: auto; font-weight: 700; }

/* launcher */
.lch { left: 50%; top: 110px; width: 900px; transform: translateX(-50%); }
.lch .in { height: 68px; display: flex; align-items: center; gap: 14px; padding: 0 24px; font-size: 20px; font-weight: 600; color: var(--ink3); }
.lch .in .i { font-size: 22px; color: var(--ink2); }
.lch .sec { padding: 20px 28px 4px; }
.lch .apps { display: grid; grid-template-columns: repeat(6, 1fr); gap: 6px; padding: 8px 16px 10px; }
.lch .ap { display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 14px 4px; border-radius: 6px; font-size: 14px; font-weight: 700; }
.lch .ap.sel { background: var(--selbg); }
.lch .ap svg.appicon { width: 72px; height: 72px; }
.lch .rec { display: grid; grid-template-columns: 1fr 1fr; gap: 4px 10px; padding: 6px 16px 18px; }
.lch .rf { display: flex; align-items: center; gap: 14px; padding: 10px 12px; border-radius: 6px; font-size: 14.5px; font-weight: 700; }
.lch .rf svg.appicon { width: 40px; height: 40px; } .lch .rf span { display: block; font-size: 12.5px; font-weight: 600; color: var(--ink2); }
.lch .ph { width: 40px; height: 40px; border-radius: 4px; background-size: cover; background-position: center; flex: none; }
</style>`);

const MI = n => APP("m-" + n).replace('class="appicon"', 'class="mi"');

window.FROST = {
  approval: () => `<div class="wall"></div>${files}${settings}<div class="scrim"></div>
<div class="pnl apv">
  <div class="hd">${MI("agent")}<div><b>Tidy Downloads wants to delete files</b><span class="mut">It asked for this while cleaning your Downloads folder.</span></div></div>
  <div class="act"><b>Delete 3 files</b>
    <div class="fl">${APP("doc", DK, "zip")}old-backup-2024.zip<em class="mut">4.2 GB</em></div>
    <div class="fl">${APP("doc", DK, "video")}screen-recording.mp4<em class="mut">1.1 GB</em></div>
    <div class="fl">${APP("doc", DK, "pdf")}invoice-copy.pdf<em class="mut">220 KB</em></div>
  </div>
  <div class="facts">
    <div>${I("check-circle")}Only these 3 files, only this once</div>
    <div>${I("clock-counter-clockwise")}They go to the Bin. Restore them for 30 days</div>
  </div>
  <div class="ft"><span class="tr mut">${I("shield-check")}Shown by Wixzel, not by the agent</span><span class="fb">Don't allow</span><span class="fb p">${I("check")}Allow once</span></div>
</div>${bar}`,

  controls: () => `<div class="wall"></div>${files}
<div class="pnl nt" style="top:36px">
  <div class="h">${MI("agent")}Tidy Downloads<em>2 min ago</em></div>
  <b>Moved 12 photos to Pictures/Beach</b><p>Nothing was deleted.</p>
  <div class="ac"><span class="fb">Show</span><span class="fb">${I("arrow-counter-clockwise")}Undo</span></div>
</div>
<div class="pnl nt" style="top:226px">
  <div class="h">${MI("bell")}Calendar<em>11:30</em></div>
  <b>Call with Sam in 15 minutes</b><p>Google Meet · 30 min</p>
</div>
<div class="pnl cc">
  <div class="tiles">
    <div class="tl on">${MI("wifi")}<div><b>Wi-Fi</b><span class="mut">Home</span></div></div>
    <div class="tl on">${MI("bt")}<div><b>Bluetooth</b><span class="mut">Buds</span></div></div>
    <div class="tl">${MI("moon")}<div><b>Dark mode</b><span class="mut">At sunset</span></div></div>
    <div class="tl">${MI("bell")}<div><b>Do not disturb</b><span class="mut">Off</span></div></div>
  </div>
  <div class="sl" style="margin-top:14px">${I("speaker-high")}<div class="tr"><i style="width:62%"></i></div></div>
  <div class="sl">${I("sun")}<div class="tr"><i style="width:78%"></i></div></div>
  <div class="hair" style="margin-top:8px"></div>
  <div class="bt">${I("battery-high")}<span>86%</span><span class="mut" style="font-weight:600">· about 7 h left</span><span class="sp"></span><span class="ic">${I("gear")}</span><span class="ic">${I("lock")}</span><span class="ic">${I("power")}</span></div>
</div>${bar}`,

  lock: () => `<div class="wall"></div>
<div class="lock">
  <div class="tm">11:42</div><div class="dt">Saturday 28 November</div>
  <div class="who"><div class="av">A</div><div class="nm">Aqeel</div>
    <div class="pnl pw"><span class="dots">••••••</span><span class="go">${I("arrow-right")}</span></div>
    <div class="hint">Or say “unlock”</div></div>
  <div class="ag">${MI("agent")}1 agent is waiting for you</div>
  <div class="ac"><span>${I("power")}</span><span>${I("user-circle")}</span></div>
  <div class="st">${I("wifi-high")}${I("battery-high")}</div>
</div>`,

  terminal: () => `<div class="wall"></div>${settings}
<div class="window term" style="left:150px; top:70px; width:1160px; height:860px">
  ${titlebar("Terminal")}
  <div class="tabs"><div class="tab on">${APP("terminal", DK).replace('class="appicon"', 'class="mi"')}~/projects/site</div><div class="tab">~</div><div class="tab">${I("plus")}</div></div>
  <div class="wbody"><div class="main">
<div><span class="pr">site ›</span> git status</div>
<div class="out">On branch main
Changes not staged for commit:
  modified:   index.html
  modified:   styles.css</div>
<div><span class="pr">site ›</span> which files here are bigger than 100 MB</div>
<div class="ask">
  <div class="q">${I("terminal-window")}This looks like a request. Run this command?</div>
  <code>find . -type f -size +100M -exec ls -lh {} +</code>
  <div class="why">Lists files larger than 100 MB in this folder and below. It only reads, nothing is changed.</div>
  <div class="ac"><span class="fb p">${I("play")}Run</span><span class="fb">${I("pencil-simple")}Edit</span><span class="fb">Cancel</span></div>
</div>
<div><span class="pr">site ›</span> <span class="cur"></span></div>
  </div></div>
</div>${bar}`,

  agents: () => `<div class="wall"></div>
<div class="window" style="left:260px; top:60px; width:1528px; height:900px">
  ${titlebar("Settings")}
  <div class="wbody">
    <div class="side">
      <div class="nav">${NI("wifi-high", "wifi")}Wi-Fi</div>
      <div class="nav">${NI("bluetooth", "bt")}Bluetooth</div>
      <div class="nav">${NI("palette", "palette")}Appearance</div>
      <div class="nav">${NI("monitor", "display")}Display</div>
      <div class="nav">${NI("speaker-high", "sound")}Sound</div>
      <div class="nav">${NI("bell", "bell")}Notifications</div>
      <h6>Agents</h6>
      <div class="nav sel">${NI("robot", "agent")}Agents</div>
      <div class="nav">${NI("shield-check", "shield")}Permissions</div>
      <div class="nav">${NI("lock", "lock")}Privacy</div>
    </div>
    <div class="main">
      <h1>Agents</h1>
      <div class="sub">What each agent may touch, and what it did.</div>
      <div class="card agl">
        <div class="ag">${MI("agent")}<div class="rt"><b>Tidy Downloads</b><span>Running · started 2 min ago</span>
          <div class="grants"><i>Read Downloads</i><i>Move files into Pictures</i><i>Delete: asks first</i></div></div>
          <span class="pill">Running</span><span class="fb">${I("stop")}Stop</span></div>
        <div class="ag">${MI("docs")}<div class="rt"><b>Weekly summary</b><span>Mondays at 9:00 · last run 5 days ago</span>
          <div class="grants"><i>Read Documents</i><i>Write Notes</i><i>No internet</i></div></div>
          <span class="pill idle">Scheduled</span><span class="fb">Edit</span></div>
        <div class="ag">${MI("shield")}<div class="rt"><b>Photo backup</b><span>Paused by you yesterday</span>
          <div class="grants"><i>Read Pictures</i><i>Upload to Drive</i></div></div>
          <span class="pill idle">Paused</span><span class="fb">${I("play")}Resume</span></div>
      </div>
      <div class="cap" style="margin-top:28px">Today</div>
      <div class="tlg">
        <div><em>11:40</em>Tidy Downloads moved 12 photos to Pictures/Beach<u>Undo</u></div>
        <div><em>11:39</em>Tidy Downloads asked to delete 3 files · you allowed once<u>Details</u></div>
        <div><em>09:00</em>Weekly summary skipped · nothing new<u>Details</u></div>
      </div>
    </div>
  </div>
</div>${bar}`,

  launcher: () => `<div class="wall"></div>${files}${settings}<div class="scrim"></div>
<div class="pnl lch">
  <div class="in">${I("magnifying-glass")}Type to search apps and files</div>
  <div class="hair"></div>
  <div class="cap sec">Apps</div>
  <div class="apps">${["wixzel", "terminal", "files", "web", "notes", "music", "photos", "settings"].map((a, k) =>
    `<div class="ap ${k == 2 ? "sel" : ""}">${APP(a, DK)}${{ wixzel: "Welcome", terminal: "Terminal", files: "Files", web: "Web", notes: "Notes", music: "Music", photos: "Photos", settings: "Settings" }[a]}</div>`).join("")}</div>
  <div class="hair"></div>
  <div class="cap sec">Recent</div>
  <div class="rec">
    <div class="rf">${APP("doc", DK, "pdf")}<div>Lease.pdf<span>Documents · yesterday</span></div></div>
    <div class="rf"><div class="ph" style="background-image:url(${W("pastel-sea")})"></div><div>beach.jpg<span>Pictures/Beach · today</span></div></div>
    <div class="rf">${APP("doc", DK, "text")}<div>Notes.md<span>Documents · today</span></div></div>
    <div class="rf">${APP("folder", DK)}<div>Wixzel<span>Documents · 2 days ago</span></div></div>
  </div>
</div>${bar}`,
};
