// Wixzel app icons (mockup). Style: Fluent-like detailed objects, cut crisp like the Wixzel mark.
// Rules:
// - No tile and no shadow: the object is the icon and keeps its own silhouette.
// - Soft linear gradients inside a shape (light top-left to deeper bottom-right), one hue per part.
// - Crisp corners: radius 3 units of 100 at most. No corner cuts, no polygon stand-ins for round things.
// - Detailed: each object shows 2 or 3 real features (text lines, binding, grooves, snow caps),
//   drawn as flat parts with a highlight band on top, never outlines.
(function () {
  const g = (id, a, b, x2 = 1, y2 = 1) =>
    `<linearGradient id="${id}" x1="0" y1="0" x2="${x2}" y2="${y2}"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient>`;
  const ring = (n, f) => Array.from({ length: n }, (_, k) => f(k, k * 2 * Math.PI / n)).join("");

  const body = {
    wixzel: (dk) => `<defs>${g("wx" + dk, dk ? "#ffffff" : "#3a3a42", dk ? "#c9c9d2" : "#0b0b0e")}</defs>
      <g transform="translate(14 13) scale(.08)" fill="url(#wx${dk})"><path d="M0 142 L899 1 L0 816 Z M907 0 L907 904 L402 505 Z"/></g>`,

    terminal: (dk) => `<defs>${g("tm1", dk ? "#4d5361" : "#3f4450", "#16181d")}${g("tm2", "#6fe3ff", "#3d8bff", 1, 0)}${g("tm3", dk ? "#7b8292" : "#646b7a", dk ? "#5d6473" : "#4b515e", 0, 1)}</defs>
      <rect x="6" y="14" width="88" height="72" rx="3" fill="url(#tm1)"/>
      <path d="M9 14 H91 Q94 14 94 17 V26 H6 V17 Q6 14 9 14Z" fill="url(#tm3)"/>
      <rect x="10" y="17" width="30" height="9" rx="2" fill="url(#tm1)"/>
      <rect x="14" y="20.5" width="14" height="2.5" rx="1" fill="#8c93a3"/>
      <g fill="#59606e"><rect x="14" y="34" width="34" height="3.5" rx="1"/><rect x="52" y="34" width="16" height="3.5" rx="1"/><rect x="14" y="42" width="24" height="3.5" rx="1"/><rect x="42" y="42" width="30" height="3.5" rx="1"/></g>
      <path d="M15 53 L27 61 L15 69" fill="none" stroke="url(#tm2)" stroke-width="6" stroke-linejoin="round" stroke-linecap="round"/>
      <rect x="33" y="66" width="20" height="6" rx="1" fill="#e8ecf3"/>
      <rect x="6" y="83" width="88" height="3" fill="#000" opacity=".25"/>`,

    files: (dk) => `<defs>${g("fl1", "#2f6fe8", "#1847b8")}${g("fl2", "#62adff", "#2b74f0", 0, 1)}${g("fl3", "#ffffff", "#e3ebf7")}${g("fl4", "#f4f7fc", "#d5e0f0")}</defs>
      <path d="M9 16 H36 Q38 16 39.5 17.5 L47 25 H91 Q94 25 94 28 V82 H6 V19 Q6 16 9 16Z" fill="url(#fl1)"/>
      <rect x="14" y="26" width="58" height="40" rx="2" fill="url(#fl4)" transform="rotate(-4 43 46)"/>
      <rect x="26" y="29" width="60" height="38" rx="2" fill="url(#fl3)"/>
      <g fill="#b9c9e3"><rect x="33" y="36" width="34" height="3" rx="1"/><rect x="33" y="42" width="44" height="3" rx="1"/></g>
      <path d="M9 44 H91 Q94 44 94 47 V83 Q94 86 91 86 H9 Q6 86 6 83 V47 Q6 44 9 44Z" fill="url(#fl2)"/>
      <rect x="6" y="44" width="88" height="4" rx="2" fill="#9ccbff" opacity=".8"/>
      <rect x="38" y="60" width="24" height="9" rx="2" fill="#1f5fd0" opacity=".35"/>
      <rect x="41" y="63" width="18" height="3" rx="1" fill="#e6f0ff"/>`,

    web: (dk) => `<defs>${g("wb1", "#33d6a8", "#1b62d6")}${g("wb2", "#9ff0d3", "#5fd3c0")}<clipPath id="wbc"><circle cx="50" cy="50" r="42"/></clipPath></defs>
      <circle cx="50" cy="50" r="42" fill="url(#wb1)"/>
      <g clip-path="url(#wbc)">
        <path d="M18 26 c10 -2 16 4 24 2 s10 6 6 12 -10 2 -14 8 2 12 -6 14 -12 -10 -14 -18 -4 -16 4 -18z" fill="url(#wb2)"/>
        <path d="M58 14 c8 2 14 8 22 8 s10 12 4 16 -12 -2 -16 2 -4 10 -10 8 -6 -10 -2 -16 -6 -14 2 -18z" fill="url(#wb2)"/>
        <path d="M54 62 c6 -4 14 -2 18 4 s-2 14 -10 16 -12 -4 -12 -10 0 -8 4 -10z" fill="url(#wb2)"/>
        <g fill="none" stroke="#ffffff" stroke-width="2" opacity=".55">
          <ellipse cx="50" cy="50" rx="18" ry="42"/><line x1="50" y1="8" x2="50" y2="92"/>
          <path d="M8 50 H92"/><path d="M14 31 Q50 38 86 31 M14 69 Q50 62 86 69"/>
        </g>
        <path d="M8 50 a42 42 0 0 0 84 0 a42 30 0 0 1 -84 0z" fill="#0b3f9e" opacity=".25"/>
      </g>
      <path d="M24 22 a42 42 0 0 1 22 -12" fill="none" stroke="#ffffff" stroke-width="3" stroke-linecap="round" opacity=".7"/>`,

    notes: (dk) => `<defs>${g("nt1", "#ffffff", "#e6eaf1")}${g("nt2", "#ffd84a", "#f5a300", 0, 1)}${g("nt3", "#ffd24a", "#f09a00", 1, 0)}${g("nt4", "#c2c8d2", "#8d95a3")}</defs>
      <rect x="14" y="12" width="64" height="80" rx="3" fill="url(#nt1)"/>
      <path d="M17 12 H75 Q78 12 78 15 V26 H14 V15 Q14 12 17 12Z" fill="url(#nt2)"/>
      ${ring(5, (k) => `<rect x="${21 + k * 12}" y="7" width="4" height="13" rx="2" fill="url(#nt4)"/>`)}
      <rect x="24" y="30" width="1.8" height="58" fill="#ff8a8a"/>
      <g fill="#d5dbe5">${ring(5, (k) => `<rect x="28" y="${38 + k * 10}" width="44" height="2"/>`)}</g>
      <g fill="#3a3e48"><rect x="30" y="34.5" width="30" height="3" rx="1.5"/><rect x="30" y="44.5" width="38" height="3" rx="1.5"/><rect x="30" y="54.5" width="22" height="3" rx="1.5"/></g>
      <g transform="rotate(40 70 64)">
        <rect x="64" y="34" width="11" height="40" fill="url(#nt3)"/>
        <rect x="64" y="34" width="3.6" height="40" fill="#ffe27a"/>
        <rect x="64" y="28" width="11" height="7" rx="1.5" fill="#ff8fa3"/>
        <rect x="64" y="34" width="11" height="3" fill="#c7ccd6"/>
        <path d="M64 74 L69.5 86 L75 74Z" fill="#f2d3a8"/><path d="M67.6 81.5 L69.5 86 L71.4 81.5Z" fill="#3a3e48"/>
      </g>`,

    music: (dk) => `<defs>${g("mu1", dk ? "#4a4a58" : "#3a3a44", dk ? "#1c1c24" : "#0e0e12")}${g("mu2", "#ff7aa0", "#e2265c")}${g("mu3", "#ffd0dc", "#ff8fb0")}${g("mu4", "#ffcf4a", "#ff9a2e")}</defs>
      <circle cx="63" cy="50" r="34" fill="url(#mu1)"/>
      <g fill="none" stroke="${dk ? "#5c5c6c" : "#30303a"}" stroke-width="1.2">${ring(4, (k) => `<circle cx="63" cy="50" r="${30 - k * 4.5}"/>`)}</g>
      <path d="M63 20 a30 30 0 0 1 26 15" fill="none" stroke="#ffffff" stroke-width="2.5" stroke-linecap="round" opacity=".35"/>
      <circle cx="63" cy="50" r="10" fill="url(#mu4)"/><circle cx="63" cy="50" r="2.2" fill="#0e0e12"/>
      <rect x="6" y="16" width="56" height="68" rx="3" fill="url(#mu2)"/>
      <circle cx="34" cy="46" r="17" fill="url(#mu3)"/>
      <circle cx="34" cy="46" r="10" fill="url(#mu2)"/><circle cx="34" cy="46" r="4" fill="url(#mu3)"/>
      <g fill="#ffffff" opacity=".9"><rect x="14" y="70" width="26" height="3.5" rx="1.5"/><rect x="14" y="76" width="16" height="3" rx="1.5" opacity=".6"/></g>
      <rect x="58" y="16" width="4" height="68" fill="#b3123f" opacity=".5"/>`,

    photos: (dk) => `<defs>${g("ph0", "#eef1f7", "#c9d1df")}${g("ph1", "#9fd0ff", "#4f8df5", 0, 1)}${g("ph2", "#7b5cff", "#4b2fd0")}${g("ph3", "#b9a6ff", "#7b5cff")}${g("ph4", "#2fd0a0", "#14946e", 0, 1)}</defs>
      <rect x="14" y="8" width="78" height="62" rx="3" fill="url(#ph0)" transform="rotate(7 53 39)"/>
      <rect x="6" y="18" width="82" height="70" rx="3" fill="#ffffff"/>
      <rect x="11" y="23" width="72" height="60" rx="1.5" fill="url(#ph1)"/>
      <circle cx="66" cy="38" r="7" fill="#fff4c2"/><circle cx="66" cy="38" r="4.5" fill="#ffd84a"/>
      <path d="M11 66 L33 38 L55 66Z" fill="url(#ph3)"/>
      <path d="M33 38 L27.5 45 L31 44 L33 47 L36 44 L38.5 45Z" fill="#ffffff"/>
      <path d="M38 83 L60 50 L83 78 V83Z" fill="url(#ph2)"/>
      <path d="M60 50 L54 59 L58 57.5 L61 60.5 L64 57.5 L66 58.5Z" fill="#e9e4ff"/>
      <path d="M11 72 Q30 66 50 72 T83 72 V83 H11Z" fill="url(#ph4)"/>`,

    settings: (dk) => `<defs>${g("st1", "#b7bdc9", "#5b6270")}${g("st2", "#ffffff", "#dfe3ea")}${g("st3", "#ff8a5c", "#ff4f3a", 0, 1)}${g("st4", "#e4e7ed", "#aab1bd", 0, 1)}</defs>
      <circle cx="50" cy="50" r="44" fill="url(#st1)"/>
      <circle cx="50" cy="50" r="39" fill="#4d5361"/>
      <g fill="#e9ecf2">${ring(24, (k, a) => {
        const long = k % 6 === 0, r1 = long ? 30 : 33, r2 = 37;
        return `<line x1="${(50 + r1 * Math.cos(a)).toFixed(1)}" y1="${(50 + r1 * Math.sin(a)).toFixed(1)}" x2="${(50 + r2 * Math.cos(a)).toFixed(1)}" y2="${(50 + r2 * Math.sin(a)).toFixed(1)}" stroke="#e9ecf2" stroke-width="${long ? 3 : 1.6}" stroke-linecap="round"/>`; })}</g>
      <circle cx="50" cy="52" r="26" fill="#2b2f38" opacity=".5"/>
      <circle cx="50" cy="50" r="26" fill="url(#st4)"/>
      <circle cx="50" cy="50" r="21" fill="url(#st2)"/>
      <rect x="46" y="27" width="8" height="25" rx="3" fill="url(#st3)"/>
      <circle cx="50" cy="50" r="5" fill="#cfd4dc"/><circle cx="50" cy="50" r="2" fill="#9aa1ae"/>`,


    // ---- small drawn icons for sidebars and settings rows (shown at 20 to 24 px; bold shapes only) ----
    "m-home": () => `<defs>${g("mh1", "#ffb35c", "#f0712a")}${g("mh2", "#fff3e6", "#ffd9b3", 0, 1)}</defs>
      <rect x="20" y="46" width="60" height="46" rx="4" fill="url(#mh2)"/><path d="M50 8 L94 48 H6Z" fill="url(#mh1)"/><rect x="42" y="64" width="16" height="28" rx="2" fill="#f0712a"/>`,
    "m-desktop": () => `<defs>${g("md1", "#5fb0ff", "#2a6fe8")}</defs>
      <rect x="6" y="12" width="88" height="60" rx="5" fill="#3c4250"/><rect x="11" y="17" width="78" height="50" rx="3" fill="url(#md1)"/><rect x="40" y="72" width="20" height="12" fill="#8b93a3"/><rect x="26" y="84" width="48" height="8" rx="3" fill="#5d6473"/>`,
    "m-docs": () => `<defs>${g("mdc", "#ffffff", "#dfe5ef")}${g("mdb", "#6aa9ff", "#2f6fe8", 1, 0)}</defs>
      <path d="M20 6 H62 L84 28 V90 Q84 94 80 94 H20 Q16 94 16 90 V10 Q16 6 20 6Z" fill="url(#mdc)" stroke="#1e325a" stroke-opacity=".18" stroke-width="2"/><path d="M62 6 L84 28 H66 Q62 28 62 24Z" fill="#b9c3d2"/>
      <g fill="url(#mdb)"><rect x="28" y="42" width="44" height="7" rx="3"/><rect x="28" y="56" width="44" height="7" rx="3"/><rect x="28" y="70" width="28" height="7" rx="3"/></g>`,
    "m-down": () => `<defs>${g("mdw1", "#4fe0a5", "#14a36c")}${g("mdw2", "#6aa9ff", "#2f6fe8", 0, 1)}</defs>
      <path d="M8 62 H30 L38 74 H62 L70 62 H92 V88 Q92 94 86 94 H14 Q8 94 8 88Z" fill="url(#mdw1)"/><path d="M40 6 H60 V38 H76 L50 64 L24 38 H40Z" fill="url(#mdw2)"/>`,
    "m-pics": () => `<defs>${g("mp1", "#9fd0ff", "#4f8df5", 0, 1)}${g("mp2", "#8f74f0", "#5a3fd6")}</defs>
      <rect x="6" y="14" width="88" height="72" rx="6" fill="url(#mp1)"/><circle cx="70" cy="36" r="9" fill="#ffd84a"/><path d="M6 76 L36 40 L62 72 L74 58 L94 80 V80 Q94 86 88 86 H12 Q6 86 6 80Z" fill="url(#mp2)"/>`,
    "m-music": () => `<defs>${g("mm1", "#ff7aa0", "#e2265c")}</defs>
      <path d="M38 14 L86 4 V68" fill="none" stroke="url(#mm1)" stroke-width="10" stroke-linejoin="round"/><path d="M38 14 V78" stroke="url(#mm1)" stroke-width="10"/>
      <ellipse cx="26" cy="80" rx="16" ry="12" fill="url(#mm1)"/><ellipse cx="74" cy="70" rx="16" ry="12" fill="url(#mm1)"/>`,
    "m-drive": () => `<defs>${g("mdr", "#c4cad4", "#7d8594", 0, 1)}</defs>
      <rect x="6" y="28" width="88" height="44" rx="6" fill="url(#mdr)"/><rect x="6" y="28" width="88" height="8" rx="4" fill="#e4e8ee"/><circle cx="78" cy="56" r="6" fill="#3ddc84"/><g fill="#5d6473"><rect x="16" y="52" width="6" height="10" rx="1"/><rect x="26" y="52" width="6" height="10" rx="1"/><rect x="36" y="52" width="6" height="10" rx="1"/></g>`,
    "m-usb": () => `<defs>${g("mu", "#6aa9ff", "#2f6fe8", 0, 1)}</defs>
      <rect x="30" y="34" width="40" height="60" rx="6" fill="url(#mu)"/><rect x="36" y="6" width="28" height="30" rx="2" fill="#c4cad4"/><rect x="42" y="14" width="6" height="8" fill="#5d6473"/><rect x="52" y="14" width="6" height="8" fill="#5d6473"/><rect x="30" y="34" width="40" height="6" fill="#9cc4ff"/>`,
    "m-bin": () => `<defs>${g("mb1", "#d5dae2", "#9aa2b0", 0, 1)}</defs>
      <path d="M18 26 H82 L76 90 Q75 94 71 94 H29 Q25 94 24 90Z" fill="url(#mb1)"/><rect x="10" y="16" width="80" height="12" rx="4" fill="#6b7383"/><rect x="38" y="6" width="24" height="12" rx="3" fill="#6b7383"/>
      <g fill="#7d8594"><rect x="34" y="40" width="6" height="40" rx="3"/><rect x="47" y="40" width="6" height="40" rx="3"/><rect x="60" y="40" width="6" height="40" rx="3"/></g>`,
    "m-wifi": () => `<defs>${g("mw", "#5fb0ff", "#2a6fe8")}</defs>
      <g fill="none" stroke="url(#mw)" stroke-width="11" stroke-linecap="round"><path d="M10 40 a56 56 0 0 1 80 0"/><path d="M24 56 a36 36 0 0 1 52 0"/><path d="M38 72 a16 16 0 0 1 24 0"/></g><circle cx="50" cy="86" r="7" fill="#2a6fe8"/>`,
    "m-bt": () => `<defs>${g("mbt", "#5fb0ff", "#1f5fd0")}</defs>
      <rect x="20" y="4" width="60" height="92" rx="30" fill="url(#mbt)"/><path d="M36 32 L64 62 L50 76 V24 L64 38 L36 68" fill="none" stroke="#fff" stroke-width="7" stroke-linejoin="round" stroke-linecap="round"/>`,
    "m-palette": () => `<defs>${g("mpa", "#fff6e6", "#f2d9b0")}</defs>
      <path d="M50 6 C78 6 96 24 94 46 C92 62 74 58 68 66 C62 74 74 92 52 94 C24 96 6 76 6 50 C6 24 24 6 50 6Z" fill="url(#mpa)"/>
      <circle cx="30" cy="40" r="9" fill="#ff5a5a"/><circle cx="50" cy="24" r="9" fill="#ffc21a"/><circle cx="72" cy="34" r="9" fill="#2fbf71"/><circle cx="32" cy="66" r="9" fill="#2f6fe8"/>`,
    "m-display": () => `<defs>${g("mds", "#ffd84a", "#ff9a2e")}</defs>
      <circle cx="50" cy="50" r="22" fill="url(#mds)"/><g stroke="#ffb02e" stroke-width="8" stroke-linecap="round">${Array.from({length: 8}, (_, k) => { const a = k * Math.PI / 4; return `<line x1="${(50 + 32 * Math.cos(a)).toFixed(1)}" y1="${(50 + 32 * Math.sin(a)).toFixed(1)}" x2="${(50 + 42 * Math.cos(a)).toFixed(1)}" y2="${(50 + 42 * Math.sin(a)).toFixed(1)}"/>`; }).join("")}</g>`,
    "m-sound": () => `<defs>${g("ms", "#8b93a3", "#4b515e")}</defs>
      <path d="M8 36 H28 L52 14 V86 L28 64 H8Z" fill="url(#ms)"/><g fill="none" stroke="#2f6fe8" stroke-width="8" stroke-linecap="round"><path d="M64 34 a20 20 0 0 1 0 32"/><path d="M76 22 a36 36 0 0 1 0 56"/></g>`,
    "m-bell": () => `<defs>${g("mbe", "#ffd84a", "#f59e0b")}</defs>
      <path d="M50 8 C72 8 80 26 80 44 V64 L90 76 H10 L20 64 V44 C20 26 28 8 50 8Z" fill="url(#mbe)"/><circle cx="50" cy="86" r="9" fill="#c97f00"/>`,
    "m-agent": () => `<defs>${g("mag", "#4fe0c8", "#119c8a")}</defs>
      <rect x="44" y="4" width="12" height="16" rx="3" fill="#119c8a"/><circle cx="50" cy="6" r="6" fill="#ffc21a"/>
      <rect x="10" y="20" width="80" height="66" rx="16" fill="url(#mag)"/><rect x="20" y="34" width="60" height="32" rx="12" fill="#0b4f47"/>
      <circle cx="37" cy="50" r="7" fill="#7cf2dc"/><circle cx="63" cy="50" r="7" fill="#7cf2dc"/>`,
    "m-shield": () => `<defs>${g("msh", "#6aa9ff", "#1f4fc0")}</defs>
      <path d="M50 4 L90 18 V46 C90 72 72 88 50 96 C28 88 10 72 10 46 V18Z" fill="url(#msh)"/><path d="M30 50 L44 64 L72 36" fill="none" stroke="#fff" stroke-width="9" stroke-linecap="round" stroke-linejoin="round"/>`,
    "m-lock": () => `<defs>${g("ml", "#ffd24a", "#e89500")}</defs>
      <path d="M28 44 V30 a22 22 0 0 1 44 0 V44" fill="none" stroke="#8b93a3" stroke-width="10"/><rect x="14" y="42" width="72" height="52" rx="8" fill="url(#ml)"/><circle cx="50" cy="64" r="7" fill="#8a5300"/><rect x="47" y="66" width="6" height="14" rx="2" fill="#8a5300"/>`,
    "m-moon": () => `<defs>${g("mmo", "#8f9bff", "#4b3fd0")}</defs>
      <path d="M62 6 A44 44 0 1 0 94 64 A34 34 0 1 1 62 6Z" fill="url(#mmo)"/><circle cx="74" cy="22" r="4" fill="#ffd84a"/><circle cx="86" cy="40" r="3" fill="#ffd84a"/>`,
    "m-text": () => `<defs>${g("mtx", "#6aa9ff", "#2f6fe8", 0, 1)}</defs>
      <text x="2" y="80" font-family="Manrope" font-weight="800" font-size="66" fill="url(#mtx)">A</text><text x="50" y="80" font-family="Manrope" font-weight="800" font-size="46" fill="#3a3e48">a</text>`,
    // ---- file-type icons for Files (same style; a page with a folded corner, or a folder) ----
    folder: (dk) => `<defs>${g("fo1", "#3a7cf0", "#1d4fc0")}${g("fo2", "#6ab4ff", "#3381f5", 0, 1)}${g("fo3", "#ffffff", "#e3ebf7")}</defs>
      <path d="M9 18 H36 Q38 18 39.5 19.5 L46 26 H91 Q94 26 94 29 V80 H6 V21 Q6 18 9 18Z" fill="url(#fo1)"/>
      <rect x="16" y="30" width="68" height="34" rx="2" fill="url(#fo3)"/>
      <path d="M9 42 H91 Q94 42 94 45 V81 Q94 84 91 84 H9 Q6 84 6 81 V45 Q6 42 9 42Z" fill="url(#fo2)"/>
      <rect x="6" y="42" width="88" height="4" rx="2" fill="#a6d2ff" opacity=".8"/>`,
    doc: (dk, kind) => {
      const C = { pdf: ["#ff6b5e", "#d92d20", "PDF"], text: ["#7aa7ff", "#3b6fe0", "MD"], zip: ["#ffc94a", "#e89500", "ZIP"], video: ["#a98bff", "#6a45e6", "MP4"] }[kind];
      const id = "dc" + kind;
      let art = "";
      if (kind === "text") art = `<g fill="#c7d2e6"><rect x="28" y="30" width="36" height="4" rx="1.5"/><rect x="28" y="39" width="44" height="4" rx="1.5"/><rect x="28" y="48" width="30" height="4" rx="1.5"/><rect x="28" y="57" width="40" height="4" rx="1.5"/></g>`;
      if (kind === "pdf") art = `<rect x="28" y="28" width="44" height="22" rx="2" fill="#ffe1dd"/><path d="M28 50 L40 38 L50 46 L58 40 L72 50Z" fill="#ff9d94"/><g fill="#d5dbe5"><rect x="28" y="55" width="44" height="3.5" rx="1.5"/></g>`;
      if (kind === "zip") art = `<g fill="#e89500">${[0,1,2,3,4,5].map(k => `<rect x="${k % 2 ? 46 : 50}" y="${22 + k * 6}" width="4" height="5"/>`).join("")}</g><rect x="45" y="58" width="10" height="7" rx="1.5" fill="#c97f00"/>`;
      if (kind === "video") art = `<rect x="28" y="28" width="44" height="30" rx="3" fill="#ece6ff"/><path d="M45 35 L57 43 L45 51Z" fill="#6a45e6"/>`;
      return `<defs>${g(id, C[0], C[1], 1, 0)}${g("pg", "#ffffff", "#dde3ec")}</defs>
        <path d="M23 8 H62 L82 28 V89 Q82 92 79 92 H23 Q20 92 20 89 V11 Q20 8 23 8Z" fill="url(#pg)" stroke="#1e325a" stroke-opacity=".14" stroke-width="1"/>
        <path d="M62 8 L82 28 H65 Q62 28 62 25Z" fill="#b9c3d2"/>
        ${art}
        <rect x="14" y="68" width="${C[2].length * 11 + 14}" height="18" rx="2.5" fill="url(#${id})"/>
        <text x="21" y="81.5" font-family="Manrope" font-weight="800" font-size="12" fill="#fff">${C[2]}</text>`;
    },
  };
  window.APP = (name, dark = false, kind) => `<svg class="appicon" viewBox="0 0 100 100">${body[name](dark, kind)}</svg>`;
  window.APP_NAMES = { wixzel: "Wixzel", terminal: "Terminal", files: "Files", web: "Web", notes: "Notes", music: "Music", photos: "Photos", settings: "Settings" };
})();
