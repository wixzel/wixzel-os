//! The `settings` capability provider's logic (ADR-0020): one call of
//! `settings.read`, or of one area's `settings.<area>.set`.
//!
//! `capd` has already checked the input against that capability's closed
//! schema, so a call carries only its own area's keys. It's checked again
//! here, since a provider doesn't trust its input: each area's keys are
//! unique, the keys say which area a call is for, and a call that mixes
//! areas or names anything else is refused before anything runs.
//!
//! Protected settings (permissions, agents, models and keys, accounts,
//! updates, policy, the audit log, Context, providers) have no key here at
//! all. Every set answers with what it changed and the values it replaced
//! (`before`), so the same call with `before` puts them back.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::apps::{App, Dirs};
use crate::{Run, appearance, backlight, bt, default_apps, display, hypr, sound, voice, wifi};

/// Why a call didn't happen: a short code and a plain message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    pub code: &'static str,
    pub message: String,
}

fn fail(code: &'static str, message: impl Into<String>) -> Fail {
    Fail {
        code,
        message: message.into(),
    }
}

fn bad(message: impl Into<String>) -> Fail {
    fail("bad_request", message)
}

/// Each area a set can change, and its keys. No key is in two areas.
pub const AREAS: &[(&str, &[&str])] = &[
    (
        "sound",
        &[
            "output_volume",
            "output_muted",
            "input_volume",
            "input_muted",
            "output_device",
            "input_device",
        ],
    ),
    (
        "appearance",
        &["theme", "wallpaper", "display_scale", "brightness"],
    ),
    ("wifi", &["wifi_on", "join", "forget"]),
    ("bluetooth", &["bluetooth_on"]),
    (
        "default_apps",
        &["browser", "code_editor", "music_video", "files"],
    ),
    ("voice", &["focused_text_box", "clean_up"]),
];

/// What `settings.read` reads, besides `all`.
pub const READ_AREAS: &[&str] = &[
    "sound",
    "appearance",
    "wifi",
    "bluetooth",
    "default_apps",
    "voice",
    "about",
];

/// The display scales offered, as percentages (`display::SCALES`).
pub const SCALES: &[u32] = &[100, 125, 150, 200];

/// The default-app keys, the kind each sets, and what it's called.
pub const APP_KEYS: &[(&str, &str, &str)] = &[
    ("browser", "browser", "web pages"),
    ("code_editor", "editor", "text and code"),
    ("music_video", "media", "music and video"),
    ("files", "files", "folders"),
];

/// Most devices, and choices of app, listed for one kind.
const MAX_LISTED: usize = 20;

/// Where backlights are.
const BACKLIGHTS: &str = "/sys/class/backlight";

/// Whether `id` is a plain desktop id (`firefox.desktop`,
/// `org.wixzel.Files.desktop`), as `capd`'s `x-format: desktop-id` checks.
pub fn is_desktop_id(id: &str) -> bool {
    id.len() > ".desktop".len()
        && id.len() <= 255
        && id.ends_with(".desktop")
        && id.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The area a set call is for: every key one area's, and at least one.
pub fn area_of(input: &Map<String, Value>) -> Result<&'static str, Fail> {
    let mut area = None;
    for key in input.keys() {
        let a = AREAS
            .iter()
            .find(|(_, keys)| keys.contains(&key.as_str()))
            .map(|(a, _)| *a)
            .ok_or_else(|| {
                bad(format!(
                    "{} isn't a setting agents can change",
                    clip(key, 40)
                ))
            })?;
        match area {
            None => area = Some(a),
            Some(x) if x == a => {}
            Some(_) => return Err(bad("one area's settings at a time")),
        }
    }
    area.ok_or_else(|| bad("nothing to change"))
}

/// One call: a read (`{"area": …}`) or one area's set.
pub fn handle(input: &Value, run: &dyn Run) -> Result<Value, Fail> {
    let obj = input
        .as_object()
        .ok_or_else(|| bad("the input must be an object"))?;
    if let Some(area) = obj.get("area") {
        let area = area
            .as_str()
            .filter(|a| obj.len() == 1 && (*a == "all" || READ_AREAS.contains(a)))
            .ok_or_else(|| bad("area must be all or one of the areas, and nothing else"))?;
        return Ok(read(area, run));
    }
    match area_of(obj)? {
        "sound" => set_sound(obj, run),
        "appearance" => set_appearance(obj, run),
        "wifi" => set_wifi(obj, run),
        "bluetooth" => set_bluetooth(obj, run),
        "default_apps" => set_default_apps(obj),
        _ => set_voice(obj),
    }
}

// ---------------------------------------------------------------- reading

/// `text` cut to `max` characters, for outputs with bounded strings.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// A wpctl volume (0 to 1.5) as a percentage.
fn pct(v: f32) -> u32 {
    (v.clamp(0.0, 1.5) * 100.0).round() as u32
}

type Area = Result<(Value, Vec<String>), String>;

/// Reads `area` (or `all`): each area's values, the areas that couldn't be
/// read and why, and all of it as plain lines.
pub fn read(area: &str, run: &dyn Run) -> Value {
    let mut out = Map::new();
    let mut problems: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let readers: [(&str, &dyn Fn() -> Area); 7] = [
        ("sound", &|| read_sound(run)),
        ("appearance", &|| Ok(read_appearance(run))),
        ("wifi", &|| read_wifi(run)),
        ("bluetooth", &|| read_bluetooth(run)),
        ("default_apps", &|| Ok(read_default_apps())),
        ("voice", &|| Ok(read_voice())),
        ("about", &|| Ok(read_about())),
    ];
    for (name, reader) in readers {
        if area != "all" && area != name {
            continue;
        }
        match reader() {
            Ok((v, l)) => {
                out.insert(name.into(), v);
                lines.extend(l);
            }
            Err(e) => problems.push(clip(&e, 200)),
        }
    }
    lines.extend(problems.iter().cloned());
    out.insert("problems".into(), json!(problems));
    out.insert(
        "summary".into(),
        json!(clip(&(lines.join("\n") + "\n"), 4000)),
    );
    Value::Object(out)
}

fn devices(list: &[sound::Device]) -> Vec<Value> {
    list.iter()
        .take(MAX_LISTED)
        .map(|d| json!({ "name": clip(&d.name, 200), "label": clip(&d.label, 200), "default": d.default }))
        .collect()
}

fn read_sound(run: &dyn Run) -> Area {
    let r = sound::read(run)?;
    let mut v = json!({
        "outputs": devices(&r.devices.outputs),
        "inputs": devices(&r.devices.inputs),
    });
    let mut lines = Vec::new();
    let muted = |m: bool| if m { " (muted)" } else { "" };
    if let Some((vol, m)) = r.output {
        v["output_volume"] = json!(pct(vol));
        v["output_muted"] = json!(m);
        lines.push(format!("Volume: {}%{}", pct(vol), muted(m)));
    }
    if let Some(d) = r.devices.default_output() {
        v["output_device"] = json!(clip(&d.name, 200));
        lines.push(format!("Sound output: {}", clip(&d.label, 200)));
    }
    if let Some((vol, m)) = r.input {
        v["input_volume"] = json!(pct(vol));
        v["input_muted"] = json!(m);
        lines.push(format!("Microphone volume: {}%{}", pct(vol), muted(m)));
    }
    if let Some(d) = r.devices.default_input() {
        v["input_device"] = json!(clip(&d.name, 200));
        lines.push(format!("Microphone: {}", clip(&d.label, 200)));
    }
    Ok((v, lines))
}

fn read_appearance(run: &dyn Run) -> (Value, Vec<String>) {
    let theme = if appearance::is_dark() {
        "dark"
    } else {
        "light"
    };
    let wallpaper = appearance::wallpaper().unwrap_or("custom");
    let mut v = json!({
        "theme": theme,
        "wallpaper": wallpaper,
        "wallpapers": appearance::WALLPAPERS,
        "display_scales": SCALES,
    });
    let mut lines = vec![format!("Theme: {theme}"), format!("Wallpaper: {wallpaper}")];
    if let Ok(json) = hypr::hyprctl(run, &["monitors", "-j"]) {
        let monitors = display::parse_monitors(&json);
        if let Some(m) = display::focused(&monitors) {
            let scale = display::scale_percent(m.scale).min(400);
            v["display_scale"] = json!(scale);
            v["monitor"] = json!(clip(&m.name, 64));
            lines.push(format!("Display scale: {scale}%"));
        }
    }
    if let Some(b) = backlight::find(Path::new(BACKLIGHTS)) {
        v["brightness"] = json!(b.percent());
        lines.push(format!("Brightness: {}%", b.percent()));
    }
    (v, lines)
}

fn read_wifi(run: &dyn Run) -> Area {
    let s = wifi::read(run)?;
    let nearby: Vec<Value> = s
        .nearby
        .iter()
        .map(|n| {
            json!({ "ssid": n.ssid, "signal": n.signal, "secure": n.secure,
                    "saved": s.saved.contains(&n.ssid) })
        })
        .collect();
    let mut v = json!({ "wifi_on": s.on, "saved": s.saved, "nearby": nearby });
    let mut lines = vec![format!("Wi-Fi: {}", if s.on { "on" } else { "off" })];
    if let Some(c) = s.connected() {
        v["connected"] = json!(c);
        lines.push(format!("Connected to: {c}"));
    }
    if !s.saved.is_empty() {
        lines.push(format!("Saved networks: {}", s.saved.join(", ")));
    }
    Ok((v, lines))
}

fn bluetooth_on(run: &dyn Run) -> Result<bool, String> {
    let show = run
        .run("bluetoothctl", &["show"])
        .map_err(|e| format!("Bluetooth isn't available: {}", crate::first_line(&e)))?;
    bt::powered(&show).ok_or_else(|| "Bluetooth isn't available: no adapter".to_owned())
}

fn read_bluetooth(run: &dyn Run) -> Area {
    let on = bluetooth_on(run)?;
    Ok((
        json!({ "bluetooth_on": on }),
        vec![format!("Bluetooth: {}", if on { "on" } else { "off" })],
    ))
}

fn app_value(a: &App) -> Value {
    json!({ "app": clip(&a.id, 255), "name": clip(&a.name, 200) })
}

fn read_default_apps() -> (Value, Vec<String>) {
    let dirs = Dirs::from_env();
    let mut v = Map::new();
    let mut choices = Map::new();
    let mut lines = Vec::new();
    for (key, kind, words) in APP_KEYS {
        let Some(kind) = default_apps::kind(kind) else {
            continue;
        };
        let offered = default_apps::offered(&dirs, kind);
        let current = default_apps::current(&dirs, kind, &offered);
        match &current {
            Some(a) => {
                v.insert((*key).into(), app_value(a));
                lines.push(format!("Opens {words}: {}", clip(&a.name, 200)));
            }
            None => lines.push(format!("Opens {words}: not set")),
        }
        let listed: Vec<Value> = offered.iter().take(MAX_LISTED).map(app_value).collect();
        choices.insert((*key).into(), json!(listed));
    }
    v.insert("choices".into(), Value::Object(choices));
    (Value::Object(v), lines)
}

fn read_voice() -> (Value, Vec<String>) {
    let s = voice::load(&voice::file());
    let focused = if s.do_it { "do" } else { "type" };
    (
        json!({ "focused_text_box": focused, "clean_up": s.cleanup }),
        vec![
            format!("When a text box is focused: {focused}"),
            format!(
                "Clean up what I say: {}",
                if s.cleanup { "on" } else { "off" }
            ),
        ],
    )
}

fn read_about() -> (Value, Vec<String>) {
    // A provider's / is its sandbox's own; /usr is the system's disk.
    let a = crate::about::read(Path::new("/usr"));
    let mut lines = vec![format!("Version: {}", a.version)];
    if !a.model.is_empty() {
        lines.push(format!("Model: {}", a.model));
    }
    lines.push(format!("Memory: {}", a.memory));
    lines.push(format!("Disk: {}", a.disk));
    (
        json!({ "version": clip(&a.version, 200), "model": clip(&a.model, 200),
                "memory": a.memory, "disk": a.disk }),
        lines,
    )
}

// ---------------------------------------------------------------- changing

fn str_of<'a>(o: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, Fail> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be text"))),
    }
}

fn bool_of(o: &Map<String, Value>, key: &str) -> Result<Option<bool>, Fail> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be true or false"))),
    }
}

fn int_of(o: &Map<String, Value>, key: &str, min: u64, max: u64) -> Result<Option<u64>, Fail> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| (min..=max).contains(n))
            .map(Some)
            .ok_or_else(|| bad(format!("{key} must be a whole number from {min} to {max}"))),
    }
}

fn failed(what: &str) -> impl Fn(String) -> Fail + '_ {
    move |e| {
        fail(
            "failed",
            format!("Couldn't change {what}: {}", crate::first_line(&e)),
        )
    }
}

/// The answer to a set: what changed, what it was, in plain words.
fn done(changed: Vec<&str>, before: Map<String, Value>, note: &str) -> Value {
    let mut summary = format!("Changed {}.", changed.join(", "));
    if !before.is_empty() {
        summary.push_str(" The same call with `before` puts it back.");
    }
    if !note.is_empty() {
        summary.push(' ');
        summary.push_str(note);
    }
    json!({ "changed": changed, "before": before, "summary": summary })
}

fn set_sound(o: &Map<String, Value>, run: &dyn Run) -> Result<Value, Fail> {
    let out_vol = int_of(o, "output_volume", 0, 100)?;
    let in_vol = int_of(o, "input_volume", 0, 100)?;
    let out_mute = bool_of(o, "output_muted")?;
    let in_mute = bool_of(o, "input_muted")?;
    let out_dev = str_of(o, "output_device")?;
    let in_dev = str_of(o, "input_device")?;
    let now = sound::read(run).map_err(|e| fail("unavailable", e))?;
    let mut changed = Vec::new();
    let mut before = Map::new();

    // Devices first, so a volume given with one applies to it.
    let pairs = [
        (
            "output_device",
            out_dev,
            &now.devices.outputs,
            now.devices.default_output(),
            "output",
        ),
        (
            "input_device",
            in_dev,
            &now.devices.inputs,
            now.devices.default_input(),
            "microphone",
        ),
    ];
    for (key, want, list, current, words) in pairs {
        let Some(want) = want else { continue };
        let d = sound::find(list, want).ok_or_else(|| {
            fail(
                "not_found",
                format!(
                    "there's no {words} called {}; settings.read lists them",
                    clip(want, 60)
                ),
            )
        })?;
        if let Some(c) = current {
            before.insert(key.into(), json!(clip(&c.name, 200)));
        }
        sound::set_default(run, d.id).map_err(failed("the sound device"))?;
        changed.push(key);
    }

    let volumes = [
        ("output_volume", out_vol, sound::OUTPUT, now.output),
        ("input_volume", in_vol, sound::INPUT, now.input),
    ];
    for (key, want, target, current) in volumes {
        let Some(p) = want else { continue };
        if let Some((v, _)) = current {
            before.insert(key.into(), json!(pct(v)));
        }
        sound::set_volume(run, target, p as u8).map_err(failed("the volume"))?;
        changed.push(key);
    }

    // A volume asked for is a volume heard: it unmutes too, as Settings
    // does, unless the call says otherwise.
    let out_mute = out_mute.or(out_vol.map(|_| false));
    let in_mute = in_mute.or(in_vol.map(|_| false));
    let mutes = [
        ("output_muted", out_mute, sound::OUTPUT, now.output),
        ("input_muted", in_mute, sound::INPUT, now.input),
    ];
    for (key, want, target, current) in mutes {
        let Some(m) = want else { continue };
        let was = current.map(|(_, was)| was);
        if was == Some(m) && !o.contains_key(key) {
            continue; // unmuting what wasn't muted: nothing to say
        }
        if let Some(was) = was {
            before.insert(key.into(), json!(was));
        }
        sound::set_mute(run, target, m).map_err(failed("muting"))?;
        changed.push(key);
    }
    Ok(done(changed, before, ""))
}

fn set_appearance(o: &Map<String, Value>, run: &dyn Run) -> Result<Value, Fail> {
    let theme = str_of(o, "theme")?;
    let wallpaper = str_of(o, "wallpaper")?;
    let scale = int_of(o, "display_scale", 1, 400)?;
    let brightness = int_of(o, "brightness", 1, 100)?;
    // Everything checked before anything changes.
    let dark = match theme {
        None => None,
        Some("dark") => Some(true),
        Some("light") => Some(false),
        Some(_) => return Err(bad("theme must be dark or light")),
    };
    let wallpaper_cmd = match wallpaper {
        None => None,
        Some(w) => Some(appearance::wallpaper_command(w).ok_or_else(|| {
            bad(format!(
                "wallpaper must be one of {}",
                appearance::WALLPAPERS.join(", ")
            ))
        })?),
    };
    if let Some(s) = scale
        && !SCALES.contains(&(s as u32))
    {
        return Err(bad("display_scale must be 100, 125, 150 or 200"));
    }
    let light = match brightness {
        None => None,
        Some(_) => Some(backlight::find(Path::new(BACKLIGHTS)).ok_or_else(|| {
            fail(
                "no_backlight",
                "this screen has no brightness control here (a monitor has its own buttons)",
            )
        })?),
    };

    let mut changed = Vec::new();
    let mut before = Map::new();
    if let Some(dark) = dark {
        let was = appearance::is_dark();
        before.insert("theme".into(), json!(if was { "dark" } else { "light" }));
        hypr::exec_in_session(run, appearance::theme_command(dark)).map_err(failed("the theme"))?;
        changed.push("theme");
    }
    if let Some(cmd) = wallpaper_cmd {
        if let Some(was) = appearance::wallpaper() {
            before.insert("wallpaper".into(), json!(was));
        }
        hypr::exec_in_session(run, &cmd).map_err(failed("the wallpaper"))?;
        changed.push("wallpaper");
    }
    if let Some(p) = scale {
        let was = apply_scale(run, p as u32)?;
        before.insert("display_scale".into(), json!(was));
        changed.push("display_scale");
    }
    if let (Some(p), Some(b)) = (brightness, light) {
        before.insert("brightness".into(), json!(b.percent()));
        backlight::set(run, &b, p as u8).map_err(failed("the brightness"))?;
        changed.push("brightness");
    }
    Ok(done(changed, before, ""))
}

/// Saves the focused monitor's scale as Settings does, and has Hyprland
/// read it. Returns the scale it had.
fn apply_scale(run: &dyn Run, percent: u32) -> Result<u32, Fail> {
    let json = hypr::hyprctl(run, &["monitors", "-j"]).map_err(failed("the display"))?;
    let monitors = display::parse_monitors(&json);
    let m = display::focused(&monitors).ok_or_else(|| fail("failed", "no monitor is on"))?;
    let scale = display::clean_scale(m.mode.w, m.mode.h, f64::from(percent) / 100.0);
    let saved = display::Saved {
        output: m.name.clone(),
        mode: m.mode,
        scale,
    };
    let file = display::file();
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let new = display::with_saved(&old, &saved);
    // What's written must read back as the same line, or it isn't written.
    if !display::parse_saved(&new).contains(&saved) {
        return Err(fail("failed", "the monitor's name or mode can't be saved"));
    }
    crate::write_whole(&file, &new).map_err(|e| failed("the display")(e.to_string()))?;
    hypr::hyprctl_ok(run, &["reload"]).map_err(failed("the display"))?;
    Ok(display::scale_percent(m.scale).min(400))
}

fn set_wifi(o: &Map<String, Value>, run: &dyn Run) -> Result<Value, Fail> {
    let on = bool_of(o, "wifi_on")?;
    let join = str_of(o, "join")?;
    let forget = str_of(o, "forget")?;
    for name in [join, forget].into_iter().flatten() {
        if !wifi::is_usable_name(name) {
            return Err(bad(
                "a network name is 1 to 32 bytes, with no control characters",
            ));
        }
    }
    if on == Some(false) && join.is_some() {
        return Err(bad("can't join a network while turning Wi-Fi off"));
    }
    let mut state = wifi::read(run).map_err(|e| fail("unavailable", e))?;
    let mut changed = Vec::new();
    let mut before = Map::new();
    let mut note = "";

    if let Some(on) = on {
        before.insert("wifi_on".into(), json!(state.on));
        let word = if on { "on" } else { "off" };
        run.run("nmcli", &["radio", "wifi", word])
            .map_err(failed("Wi-Fi"))?;
        changed.push("wifi_on");
        state = wifi::read(run).map_err(|e| fail("unavailable", e))?;
    }
    if let Some(ssid) = forget {
        let args = wifi::forget_args(&state, ssid).map_err(|_| {
            fail(
                "not_found",
                format!("there's no saved network called {ssid}"),
            )
        })?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run.run("nmcli", &args).map_err(failed("Wi-Fi"))?;
        changed.push("forget");
        note = "Its password went with it: joining it again needs the user to type it in Settings › Wi-Fi.";
    }
    if let Some(ssid) = join {
        let args = wifi::join_args(&state, ssid).map_err(|r| match r {
            wifi::Refusal::Off => {
                fail("wifi_off", "Wi-Fi is off; turn it on first (wifi_on: true)")
            }
            wifi::Refusal::NeedsPassword => fail(
                "needs_password",
                format!(
                    "{ssid} needs a password, and passwords aren't passed through agents. \
                     Ask the user to join it in Settings › Wi-Fi, where they type it."
                ),
            ),
            wifi::Refusal::NotFound => fail(
                "not_found",
                format!("there's no saved or nearby network called {ssid}"),
            ),
        })?;
        if let Some(was) = state.connected() {
            before.insert("join".into(), json!(was));
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run.run("nmcli", &args).map_err(|e| {
            fail(
                "failed",
                format!("Couldn't join {ssid}: {}", crate::first_line(&e)),
            )
        })?;
        changed.push("join");
    }
    Ok(done(changed, before, note))
}

fn set_bluetooth(o: &Map<String, Value>, run: &dyn Run) -> Result<Value, Fail> {
    let on = bool_of(o, "bluetooth_on")?.ok_or_else(|| bad("bluetooth_on is required"))?;
    let mut before = Map::new();
    if let Ok(was) = bluetooth_on(run) {
        before.insert("bluetooth_on".into(), json!(was));
    }
    let word = if on { "on" } else { "off" };
    run.run("bluetoothctl", &["power", word])
        .map_err(failed("Bluetooth"))?;
    Ok(done(vec!["bluetooth_on"], before, ""))
}

fn set_default_apps(o: &Map<String, Value>) -> Result<Value, Fail> {
    let dirs = Dirs::from_env();
    // Each choice checked before any is written.
    let mut plan = Vec::new();
    for (key, kind, words) in APP_KEYS {
        let Some(id) = str_of(o, key)? else { continue };
        if !is_desktop_id(id) {
            return Err(bad(format!(
                "{key} must be an app's desktop id, such as firefox.desktop"
            )));
        }
        let kind = default_apps::kind(kind).ok_or_else(|| bad("unknown kind"))?;
        let offered = default_apps::offered(&dirs, kind);
        let app = offered.iter().find(|a| a.id == id).cloned().ok_or_else(|| {
            fail(
                "not_installed",
                format!("no installed app called {id} opens {words}; settings.read lists the choices"),
            )
        })?;
        let current = default_apps::current(&dirs, kind, &offered);
        plan.push((*key, kind, app, current));
    }
    let mut changed = Vec::new();
    let mut before = Map::new();
    for (key, kind, app, current) in plan {
        if let Some(c) = current {
            before.insert(key.into(), json!(c.id));
        }
        let types = default_apps::types_to_set(kind, &app.mime_types);
        default_apps::set_default(&dirs, &types, &app.id).map_err(failed("the default app"))?;
        changed.push(key);
    }
    Ok(done(changed, before, ""))
}

fn set_voice(o: &Map<String, Value>) -> Result<Value, Fail> {
    let focused = match str_of(o, "focused_text_box")? {
        None => None,
        Some(v @ ("type" | "do")) => Some(v),
        Some(_) => return Err(bad("focused_text_box must be type or do")),
    };
    let clean = bool_of(o, "clean_up")?;
    let file = voice::file();
    let now = voice::load(&file);
    let mut changed = Vec::new();
    let mut before = Map::new();
    let write = |key: &str, value: &str| {
        voice::store(&file, key, value).map_err(|e| failed("the voice settings")(e.to_string()))
    };
    if let Some(v) = focused {
        before.insert(
            "focused_text_box".into(),
            json!(if now.do_it { "do" } else { "type" }),
        );
        write("focused", v)?;
        changed.push("focused_text_box");
    }
    if let Some(c) = clean {
        before.insert("clean_up".into(), json!(now.cleanup));
        write("cleanup", if c { "on" } else { "off" })?;
        changed.push("clean_up");
    }
    Ok(done(changed, before, ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Answers reads from a script and records every command.
    struct Fake {
        answers: Vec<(&'static str, &'static str)>,
        ran: RefCell<Vec<Vec<String>>>,
    }

    impl Run for Fake {
        fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
            let mut line = vec![program.to_owned()];
            line.extend(args.iter().map(|a| (*a).to_owned()));
            let joined = line.join(" ");
            self.ran.borrow_mut().push(line);
            self.answers
                .iter()
                .find(|(prefix, _)| joined.starts_with(prefix))
                .map(|(_, out)| (*out).to_owned())
                .ok_or_else(|| format!("no {program} here"))
        }
    }

    fn fake(answers: Vec<(&'static str, &'static str)>) -> Fake {
        Fake {
            answers,
            ran: RefCell::new(Vec::new()),
        }
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn keys_say_the_area_and_protected_ones_are_refused() {
        assert_eq!(area_of(&obj(json!({ "output_volume": 3 }))), Ok("sound"));
        assert_eq!(
            area_of(&obj(json!({ "theme": "dark", "wallpaper": "pink-dune" }))),
            Ok("appearance")
        );
        for protected in [
            "grants",
            "permissions",
            "policy",
            "api_key",
            "model",
            "updates",
            "password",
            "audit",
            "agents",
            "context",
            "providers",
        ] {
            let e = area_of(&obj(json!({ protected: true }))).unwrap_err();
            assert_eq!(e.code, "bad_request", "{protected}");
        }
        assert!(area_of(&obj(json!({ "theme": "dark", "join": "Home" }))).is_err());
        assert!(area_of(&Map::new()).is_err());
    }

    #[test]
    fn no_key_is_in_two_areas() {
        let mut all: Vec<&str> = AREAS.iter().flat_map(|(_, k)| k.iter().copied()).collect();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
        assert!(!all.contains(&"area"));
    }

    #[test]
    fn desktop_ids_are_plain_names() {
        assert!(is_desktop_id("firefox.desktop"));
        assert!(is_desktop_id("org.wixzel.Files.desktop"));
        for bad in [
            ".desktop",
            "-x.desktop",
            "firefox",
            "../firefox.desktop",
            "a b.desktop",
            "$(reboot).desktop",
            "firefox.desktop; rm -rf ~",
        ] {
            assert!(!is_desktop_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_read_takes_one_area_and_nothing_else() {
        let f = fake(vec![]);
        assert!(handle(&json!({ "area": "permissions" }), &f).is_err());
        assert!(handle(&json!({ "area": "voice", "theme": "dark" }), &f).is_err());
        let v = handle(&json!({ "area": "voice" }), &f).unwrap();
        assert!(v["voice"]["clean_up"].is_boolean(), "{v}");
        assert!(v.get("sound").is_none());
        assert!(f.ran.borrow().is_empty(), "reading the voice runs nothing");
    }

    const PW: &str = r#"[{"id":40,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Sink","node.name":"alsa.hdmi","node.description":"HDMI"}}},
        {"id":41,"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Sink","node.name":"bt.headphones","node.description":"Headphones"}}}]"#;

    #[test]
    fn sound_devices_go_by_pipewires_id_never_the_text() {
        let f = fake(vec![
            ("pw-dump", PW),
            ("wpctl get-volume", "Volume: 0.40 [MUTED]\n"),
            ("wpctl set-", ""),
        ]);
        let v = handle(
            &json!({ "output_device": "Headphones", "output_volume": 30 }),
            &f,
        )
        .unwrap();
        let ran = f.ran.borrow().clone();
        assert!(
            ran.contains(&vec!["wpctl".into(), "set-default".into(), "41".into()]),
            "{ran:?}"
        );
        assert!(ran.contains(&vec![
            "wpctl".into(),
            "set-volume".into(),
            sound::OUTPUT.into(),
            "0.30".into()
        ]));
        // The volume asked for is heard: it was muted, so it's unmuted.
        assert!(ran.contains(&vec![
            "wpctl".into(),
            "set-mute".into(),
            sound::OUTPUT.into(),
            "0".into()
        ]));
        assert_eq!(v["before"]["output_volume"], 40);
        assert_eq!(v["before"]["output_muted"], true);

        let e = handle(&json!({ "output_device": "$(reboot)" }), &f).unwrap_err();
        assert_eq!(e.code, "not_found");
    }

    #[test]
    fn wifi_joins_by_listed_names_and_never_takes_a_password() {
        let f = fake(vec![
            ("nmcli -t radio wifi", "enabled\n"),
            ("nmcli -t -f NAME,TYPE", "Home; rm -rf ~:802-11-wireless\n"),
            ("nmcli -t -f IN-USE", "*:Cafe:70:\n:Office:50:WPA2\n"),
            ("nmcli -w", ""),
        ]);
        let v = handle(&json!({ "join": "Home; rm -rf ~" }), &f).unwrap();
        assert_eq!(v["before"]["join"], "Cafe");
        let ran = f.ran.borrow().clone();
        assert_eq!(
            ran.last().unwrap(),
            &[
                "nmcli",
                "-w",
                wifi::WAIT,
                "connection",
                "up",
                "id",
                "Home; rm -rf ~"
            ]
        );
        let e = handle(&json!({ "join": "Office" }), &f).unwrap_err();
        assert_eq!(e.code, "needs_password");
        assert!(e.message.contains("Settings"), "{}", e.message);
        assert_eq!(
            handle(&json!({ "join": "Office", "password": "hunter2" }), &f)
                .unwrap_err()
                .code,
            "bad_request"
        );
        assert_eq!(
            handle(&json!({ "join": "--help" }), &f).unwrap_err().code,
            "bad_request"
        );
    }

    #[test]
    fn appearance_values_are_checked_before_anything_runs() {
        let f = fake(vec![]);
        for input in [
            json!({ "theme": "dark; rm -rf ~" }),
            json!({ "wallpaper": "../../etc/passwd" }),
            json!({ "display_scale": 175 }),
            json!({ "brightness": 0 }),
            json!({ "theme": "dark", "wallpaper": "nope" }),
        ] {
            assert!(handle(&input, &f).is_err(), "{input}");
        }
        assert!(f.ran.borrow().is_empty(), "{:?}", f.ran.borrow());
    }
}
