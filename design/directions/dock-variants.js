// Mockup only: dock directions for Frost, chosen with ?dock=<name> in directions.html.
// combined (default) · islands · edge · askleft · minimal · rail · labels
document.head.insertAdjacentHTML("beforeend", `<style>
.dir-h { --barbg: var(--grain), rgba(240,245,252,.5); } .dir-i { --barbg: var(--grain), rgba(14,14,15,.66); }

/* islands: three floating pieces, apps in the middle */
#stage.dock-islands .bar { background: none !important; box-shadow: none !important; backdrop-filter: none; padding: 0; gap: 10px; }
#stage.dock-islands .grp { display: flex; align-items: center; gap: 8px; height: 64px; padding: 0 10px; border-radius: 10px;
  background: var(--barbg); background-size: 160px 160px, auto; backdrop-filter: blur(30px) saturate(1.8);
  box-shadow: 0 0 0 1px var(--edge), 0 4px 14px -6px var(--shadow); }
#stage.dock-islands .g-ask { order: -1; } #stage.dock-islands .askbtn { margin-left: 0; }

/* edge: full-width strip on the bottom edge, Ask left, apps centred, status right */
#stage.dock-edge .bar { left: 0; right: 0; bottom: 0; transform: none; height: 60px; border-radius: 0; justify-content: center; padding: 0 14px;
  box-shadow: 0 -1px 0 var(--edge) !important; }
#stage.dock-edge .grp { display: flex; align-items: center; gap: 8px; }
#stage.dock-edge .g-ask { position: absolute; left: 14px; top: 8px; } #stage.dock-edge .askbtn { margin-left: 0; height: 44px; }
#stage.dock-edge .g-stat { position: absolute; right: 14px; top: 8px; }

/* askleft: Ask is the first and widest thing, like a search box you start from */
#stage.dock-askleft .grp { display: flex; align-items: center; gap: 8px; }
#stage.dock-askleft .g-ask { order: -1; padding-right: 6px; margin-right: 4px; border-right: 1px solid var(--edge); }
#stage.dock-askleft .askbtn { width: 340px; height: 46px; margin-left: 0; }
#stage.dock-askleft .g-ask .agent { display: none; }
#stage.dock-askleft .g-stat::before { content: ""; width: 1px; height: 30px; background: var(--edge); margin: 0 4px; }
#stage.dock-askleft .g-stat .stat { order: 0; }

/* minimal: small, icon-only. Ask is a button; status folds into the clock */
#stage.dock-minimal .bar { height: 54px; gap: 4px; padding: 0 8px; }
#stage.dock-minimal .app { width: 40px; height: 40px; }
#stage.dock-minimal .askbtn { width: 40px; height: 40px; padding: 0; justify-content: center; margin-left: 6px; }
#stage.dock-minimal .askbtn em, #stage.dock-minimal .askbtn .kbd { display: none; } #stage.dock-minimal .askbtn .i { font-size: 20px; }
#stage.dock-minimal .agent { height: 40px; padding: 0 8px; } #stage.dock-minimal .agent em { font-size: 0; } #stage.dock-minimal .agent em::after { content: "1"; font-size: 13px; }
#stage.dock-minimal .stat { display: none; } #stage.dock-minimal .clock span { display: none; }

/* rail: vertical, on the left edge */
#stage.dock-rail .bar { left: 12px; top: 50%; bottom: auto; transform: translateY(-50%); width: 64px; height: auto; flex-direction: column; padding: 10px 0; gap: 6px; }
#stage.dock-rail .grp { display: flex; flex-direction: column; height: auto; padding: 0; align-items: center; gap: 6px; }
#stage.dock-rail .g-ask { order: -1; padding-bottom: 8px; margin-bottom: 4px; border-bottom: 1px solid var(--edge); }
#stage.dock-rail .askbtn { width: 44px; height: 44px; padding: 0; justify-content: center; margin: 0; }
#stage.dock-rail .askbtn em, #stage.dock-rail .askbtn .kbd { display: none; }
#stage.dock-rail .agent { height: 44px; width: 44px; padding: 0; justify-content: center; } #stage.dock-rail .agent em { display: none; }
#stage.dock-rail .g-stat { padding-top: 8px; margin-top: 4px; border-top: 1px solid var(--edge); }
#stage.dock-rail .grp > * { flex-shrink: 0; }
#stage.dock-rail .stat { flex-direction: column; height: auto; padding: 10px 0; width: 44px; }
#stage.dock-rail .clock { text-align: center; padding: 0; } #stage.dock-rail .clock span { display: none; }

/* labels: bigger shelf with app names, Ask and status on a slimmer row to the side */
#stage.dock-labels .bar { height: 84px; align-items: center; }
#stage.dock-labels .grp { display: flex; align-items: center; gap: 4px; }
#stage.dock-labels .app { width: 70px; height: 70px; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 4px; }
#stage.dock-labels .app svg.appicon { width: 40px; height: 40px; }
#stage.dock-labels .app::before { content: attr(data-n); order: 2; font-size: 11.5px; font-weight: 700; color: var(--ink2); }
#stage.dock-labels .app.cur { background: var(--selbg); border-radius: 6px; }
</style>`);

window.dockSetup = st => {
  const v = new URLSearchParams(location.search).get("dock");
  if (!v || v === "combined") return;
  st.classList.add("dock-" + v);
  if (v === "labels") {
    const n = ["Welcome", "Terminal", "Files", "Web", "Notes", "Music", "Photos", "Settings"];
    st.querySelectorAll(".bar .app").forEach((a, k) => { a.dataset.n = n[k]; if (k === 2) a.classList.add("cur"); });
  }
  if (v === "rail") st.querySelectorAll(".window").forEach(w => { w.style.left = (parseFloat(getComputedStyle(w).left) + 60) + "px"; });
};
