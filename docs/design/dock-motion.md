# Dock motion

The small motions in the Frost dock (ADR-0016), chosen by Aqeel on 2026-11-30 from a looping browser mock of nine ("Dock Micro-motion"). He dropped two of them, the clock's rolling minutes and the Wixzel mark turning while Home is open, and kept seven.

Status: **proposed, built in code, not run.** Nothing here has been seen on the Pi 5 yet, and the timings are the mock's.

| Motion | What moves | Timing |
|---|---|---|
| Press | Every dock control scales to `Motion.press-scale` (0.96) while held and comes back when let go | `Motion.fast` (110 ms) down, `Motion.base` (150 ms) back |
| Launch | The hop the dock had (8 px), and the open dot now grows from nothing when the app's first window shows, and shrinks away when its last one closes | dot 150 ms |
| Focus dot | Each app keeps its own dot: the focused one is 14 px wide, the others 4 px. Switching grows one and shrinks the other in place; the dot never slides between apps (Aqeel, 2026-11-30) | `Motion.move` (150 ms) |
| Pin and unpin | An app that joins the dock (pinned, or a window of an unpinned app) opens its room and scales up from 0.8 as it fades in. One that leaves scales down and fades while its neighbours close the room, and only then goes from the list | room `Motion.base`, scale `Motion.enter` (270 ms) |
| Agents pill | Slides out from the right of Ask when an agent starts, and back in when the last one stops. Its count bumps to 1.12 when it changes. When an agent starts waiting on you, an amber ring pulses out once | slide `Motion.enter`, bump 150 ms, pulse 700 ms, once |
| Status icons | Wi-Fi, sound and battery icons cross-fade, the new one growing from 0.8, when what they show changes | `Motion.base` |
| Drop target | Files held over an app lift it 4 px (as before) and its two neighbours lean 3 px away | `Motion.base` |

## Rules

- Only position, size of the room an app takes, scale and opacity animate. No blur, and no shadows that change.
- Every motion runs once, for one event, and then stops. Nothing loops while the dock is idle, so an idle dock draws no frames. (The agents spinner the mock drew is not built.)
- The dock rebuilds its list of apps whenever windows or pins change, so the join and leave motions are driven from `wx-shell` (`dock_dnd.rs`): it compares the old list with the new one. Exactly one app joining or leaving animates; any bigger change is shown at once.
- A reduce-motion setting that turns these off is not built yet.
