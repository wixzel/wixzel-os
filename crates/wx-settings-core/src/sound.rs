//! The Sound page's reading (docs/milestones/m4-settings.md, "Sound and
//! Voice, in detail"): the outputs and microphones PipeWire has, from
//! `pw-dump`, and a device's volume, from `wpctl get-volume`.
//!
//! `pw-dump` is JSON, so it's read instead of `wpctl status`, whose tree is
//! drawn for people and changes between versions. Anything missing or of
//! the wrong kind is skipped, never guessed.

use serde_json::Value;

/// One output (a sink) or microphone (a source).
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    /// PipeWire's object id, which `wpctl set-default` takes.
    pub id: u32,
    /// `node.name`, which the default is stored as.
    pub name: String,
    /// What it's called on screen: `node.description`, else `node.nick`,
    /// else the name.
    pub label: String,
    /// The one sound goes to (or comes from) now.
    pub default: bool,
}

/// What `pw-dump` says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Devices {
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
}

impl Devices {
    pub fn default_output(&self) -> Option<&Device> {
        self.outputs.iter().find(|d| d.default)
    }

    pub fn default_input(&self) -> Option<&Device> {
        self.inputs.iter().find(|d| d.default)
    }
}

/// A node as read, before the default is known.
struct Node {
    device: Device,
    sink: bool,
    priority: i64,
}

/// Reads `pw-dump`'s output: the `Audio/Sink` and `Audio/Source` nodes, and
/// which of each is the default. The default is the `default` metadata's
/// `default.audio.sink` / `default.audio.source` (what WirePlumber chose);
/// when that's missing or names no node here, the node with the highest
/// `priority.session`, which is how WirePlumber picks one.
pub fn parse_pw_dump(json: &str) -> Devices {
    let Ok(Value::Array(objects)) = serde_json::from_str::<Value>(json) else {
        return Devices::default();
    };
    let mut nodes = Vec::new();
    let (mut default_sink, mut default_source) = (None, None);
    for o in &objects {
        match o["type"].as_str() {
            Some("PipeWire:Interface:Node") => {
                if let Some(n) = node(o) {
                    nodes.push(n);
                }
            }
            Some("PipeWire:Interface:Metadata") if metadata_name(o) == Some("default") => {
                for entry in o["metadata"].as_array().into_iter().flatten() {
                    let name = metadata_value_name(&entry["value"]);
                    match entry["key"].as_str() {
                        Some("default.audio.sink") => default_sink = name.or(default_sink),
                        Some("default.audio.source") => default_source = name.or(default_source),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let pick = |sink: bool, wanted: Option<String>| -> Vec<Device> {
        let mut list: Vec<&Node> = nodes.iter().filter(|n| n.sink == sink).collect();
        let chosen = wanted
            .filter(|w| list.iter().any(|n| &n.device.name == w))
            .or_else(|| {
                list.iter()
                    .max_by_key(|n| n.priority)
                    .map(|n| n.device.name.clone())
            });
        list.sort_by_key(|n| n.device.id);
        list.into_iter()
            .map(|n| Device {
                default: Some(&n.device.name) == chosen.as_ref(),
                ..n.device.clone()
            })
            .collect()
    };
    Devices {
        outputs: pick(true, default_sink),
        inputs: pick(false, default_source),
    }
}

fn node(o: &Value) -> Option<Node> {
    let id = u32::try_from(o["id"].as_u64()?).ok()?;
    let props = &o["info"]["props"];
    let sink = match props["media.class"].as_str()? {
        "Audio/Sink" => true,
        "Audio/Source" => false,
        _ => return None,
    };
    let name = props["node.name"].as_str()?.to_string();
    let text = |k: &str| {
        props[k]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let label = text("node.description")
        .or_else(|| text("node.nick"))
        .unwrap_or_else(|| name.clone());
    // A number, or (older versions) a number in a string.
    let priority = props["priority.session"]
        .as_i64()
        .or_else(|| props["priority.session"].as_str()?.parse().ok())
        .unwrap_or(0);
    Some(Node {
        device: Device {
            id,
            name,
            label,
            default: false,
        },
        sink,
        priority,
    })
}

fn metadata_name(o: &Value) -> Option<&str> {
    o["props"]["metadata.name"]
        .as_str()
        .or_else(|| o["info"]["props"]["metadata.name"].as_str())
}

/// `{"name": "…"}`, which pw-dump prints as JSON, or the same as a string
/// of JSON.
fn metadata_value_name(v: &Value) -> Option<String> {
    match v {
        Value::Object(_) => v["name"].as_str().map(String::from),
        Value::String(s) => serde_json::from_str::<Value>(s)
            .ok()?
            .get("name")?
            .as_str()
            .map(String::from),
        _ => None,
    }
}

/// `wpctl get-volume`'s "Volume: 0.40" or "Volume: 0.40 [MUTED]": the
/// volume and whether it's muted.
pub fn parse_volume(text: &str) -> Option<(f32, bool)> {
    let rest = text.trim().strip_prefix("Volume:")?.trim();
    let v: f32 = rest.split_whitespace().next()?.parse().ok()?;
    v.is_finite()
        .then_some((v.max(0.0), rest.contains("[MUTED]")))
}

/// A slider's value as `wpctl set-volume` takes it: 0 to 1 (100 %), two
/// places.
pub fn volume_arg(v: f32) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    format!("{:.2}", v.clamp(0.0, 1.0))
}

/// The recorder the input level listens with: the voice's own
/// (`WX_VOICE_RECORDER`, else arecord on the default microphone, 16 kHz mono
/// 16-bit samples on stdout; crates/voice/src/live.rs), as words.
pub fn recorder(env: Option<&str>) -> Vec<String> {
    env.filter(|l| !l.trim().is_empty())
        .unwrap_or("arecord -q -t raw -f S16_LE -r 16000 -c 1")
        .split_whitespace()
        .map(String::from)
        .collect()
}

/// How loud a chunk of little-endian 16-bit samples is, 0 to 1, as the
/// voice pill measures it (crates/voice/src/live.rs `level`): its RMS on a
/// log scale, -55 dBFS (room noise) as 0 and -15 dBFS (close speech) as 1.
pub fn level(bytes: &[u8]) -> f32 {
    let (pairs, _) = bytes.as_chunks::<2>();
    if pairs.is_empty() {
        return 0.0;
    }
    let mean = pairs
        .iter()
        .map(|b| {
            let s = f32::from(i16::from_le_bytes(*b)) / 32768.0;
            s * s
        })
        .sum::<f32>()
        / pairs.len() as f32;
    let db = 10.0 * mean.max(1e-12).log10();
    ((db + 55.0) / 40.0).clamp(0.0, 1.0)
}

/// What `wpctl` calls the default output and microphone.
pub const OUTPUT: &str = "@DEFAULT_AUDIO_SINK@";
pub const INPUT: &str = "@DEFAULT_AUDIO_SOURCE@";

/// The devices, and each default's volume (0 to 1) and whether it's muted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub devices: Devices,
    pub output: Option<(f32, bool)>,
    pub input: Option<(f32, bool)>,
}

/// Reads PipeWire: the devices from `pw-dump`, the volumes from `wpctl`.
pub fn read(run: &dyn crate::Run) -> Result<Reading, String> {
    let dump = run.run("pw-dump", &[]).map_err(|e| {
        format!(
            "Sound isn't answering (PipeWire: {})",
            crate::first_line(&e)
        )
    })?;
    let volume = |target: &str| {
        run.run("wpctl", &["get-volume", target])
            .ok()
            .and_then(|t| parse_volume(&t))
    };
    Ok(Reading {
        devices: parse_pw_dump(&dump),
        output: volume(OUTPUT),
        input: volume(INPUT),
    })
}

/// Sets a default device's volume, 0 to 100 %.
pub fn set_volume(run: &dyn crate::Run, target: &str, percent: u8) -> Result<(), String> {
    let v = volume_arg(f32::from(percent.min(100)) / 100.0);
    run.run("wpctl", &["set-volume", target, &v]).map(|_| ())
}

/// Mutes or unmutes a default device.
pub fn set_mute(run: &dyn crate::Run, target: &str, muted: bool) -> Result<(), String> {
    let m = if muted { "1" } else { "0" };
    run.run("wpctl", &["set-mute", target, m]).map(|_| ())
}

/// Makes a device the default, by PipeWire's id.
pub fn set_default(run: &dyn crate::Run, id: u32) -> Result<(), String> {
    run.run("wpctl", &["set-default", &id.to_string()])
        .map(|_| ())
}

/// The device named `wanted` (its `node.name` or its label, as listed).
pub fn find<'a>(list: &'a [Device], wanted: &str) -> Option<&'a Device> {
    list.iter()
        .find(|d| d.name == wanted)
        .or_else(|| list.iter().find(|d| d.label == wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_of_silence_speech_and_clipping() {
        assert_eq!(level(&[]), 0.0);
        assert_eq!(level(&[0; 3200]), 0.0);
        // Full scale is past close speech.
        let loud: Vec<u8> = (0..1600).flat_map(|_| i16::MAX.to_le_bytes()).collect();
        assert_eq!(level(&loud), 1.0);
        // -35 dBFS (amplitude ~0.0178): halfway.
        let mid: Vec<u8> = (0..1600).flat_map(|_| 583i16.to_le_bytes()).collect();
        assert!((level(&mid) - 0.5).abs() < 0.02, "{}", level(&mid));
    }

    #[test]
    fn the_recorder_is_the_voices() {
        assert_eq!(recorder(None)[0], "arecord");
        assert_eq!(recorder(Some("  ")).len(), 10);
        assert_eq!(
            recorder(Some("pw-record --rate 16000 -")),
            ["pw-record", "--rate", "16000", "-"]
        );
    }

    /// Written down from PipeWire's pw-dump format (src/tools/pw-dump.c:
    /// each object's "id", "type" and "info.props"; metadata objects with
    /// top-level "props" and a "metadata" list whose JSON values are printed
    /// as JSON), for a Pi 5 with HDMI sound, a USB headset and a Bluetooth
    /// speaker. Not captured from a device; trimmed to what's read, plus
    /// things that must be skipped (a stream, a client, a virtual source,
    /// a video source).
    const PI: &str = r#"[
      { "id": 0, "type": "PipeWire:Interface:Core", "version": 4, "info": { "name": "pipewire-0" } },
      { "id": 31, "type": "PipeWire:Interface:Client", "info": { "props": { "application.name": "WirePlumber" } } },
      { "id": 40, "type": "PipeWire:Interface:Metadata", "version": 3,
        "props": { "metadata.name": "settings" },
        "metadata": [ { "subject": 0, "key": "clock.rate", "type": "", "value": 48000 } ] },
      { "id": 41, "type": "PipeWire:Interface:Metadata", "version": 3,
        "props": { "metadata.name": "default" },
        "metadata": [
          { "subject": 0, "key": "default.configured.audio.sink", "type": "Spa:String:JSON", "value": { "name": "alsa_output.usb-Logitech_Headset-00.analog-stereo" } },
          { "subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON", "value": { "name": "alsa_output.usb-Logitech_Headset-00.analog-stereo" } },
          { "subject": 0, "key": "default.audio.source", "type": "Spa:String:JSON", "value": "{\"name\":\"alsa_input.usb-Logitech_Headset-00.mono-fallback\"}" }
        ] },
      { "id": 52, "type": "PipeWire:Interface:Node", "version": 3,
        "info": { "state": "suspended", "props": {
          "media.class": "Audio/Sink", "node.name": "alsa_output.platform-107c701400.hdmi.hdmi-stereo",
          "node.description": "Built-in Audio Digital Stereo (HDMI)", "node.nick": "vc4-hdmi-0",
          "object.id": 52, "priority.session": 616 } } },
      { "id": 47, "type": "PipeWire:Interface:Node", "version": 3,
        "info": { "state": "running", "props": {
          "media.class": "Audio/Sink", "node.name": "alsa_output.usb-Logitech_Headset-00.analog-stereo",
          "node.description": "Logitech Headset Analog Stereo", "priority.session": 1009 } } },
      { "id": 48, "type": "PipeWire:Interface:Node", "version": 3,
        "info": { "props": {
          "media.class": "Audio/Source", "node.name": "alsa_input.usb-Logitech_Headset-00.mono-fallback",
          "node.description": "Logitech Headset Mono", "priority.session": 2009 } } },
      { "id": 60, "type": "PipeWire:Interface:Node", "version": 3,
        "info": { "props": {
          "media.class": "Audio/Sink", "node.name": "bluez_output.AA_BB_CC_DD_EE_FF.1",
          "node.description": "", "node.nick": "JBL Flip 5", "priority.session": "1010" } } },
      { "id": 70, "type": "PipeWire:Interface:Node", "info": { "props": {
          "media.class": "Stream/Output/Audio", "node.name": "firefox", "application.name": "Firefox" } } },
      { "id": 71, "type": "PipeWire:Interface:Node", "info": { "props": {
          "media.class": "Audio/Source/Virtual", "node.name": "echo-cancel-source" } } },
      { "id": 72, "type": "PipeWire:Interface:Node", "info": { "props": {
          "media.class": "Video/Source", "node.name": "v4l2_input.camera" } } },
      { "id": 73, "type": "PipeWire:Interface:Node", "info": { "props": { "media.class": "Audio/Sink" } } }
    ]"#;

    #[test]
    fn lists_outputs_and_microphones_with_the_default() {
        let d = parse_pw_dump(PI);
        let outs: Vec<(u32, &str, bool)> = d
            .outputs
            .iter()
            .map(|o| (o.id, o.label.as_str(), o.default))
            .collect();
        assert_eq!(
            outs,
            [
                (47, "Logitech Headset Analog Stereo", true),
                (52, "Built-in Audio Digital Stereo (HDMI)", false),
                // No description: the nick.
                (60, "JBL Flip 5", false),
            ]
        );
        assert_eq!(d.inputs.len(), 1);
        // The default source's value came as a string of JSON.
        assert_eq!(d.default_input().unwrap().id, 48);
        assert_eq!(d.default_output().unwrap().id, 47);
    }

    #[test]
    fn without_a_default_the_highest_priority_is_used() {
        let no_meta = PI.replace("\"default.audio.sink\"", "\"other\"");
        let d = parse_pw_dump(&no_meta);
        // The Bluetooth speaker: 1010, as a string.
        assert_eq!(d.default_output().unwrap().id, 60);
    }

    #[test]
    fn a_default_naming_a_device_thats_gone_falls_back() {
        let gone = PI.replace(
            r#""key": "default.audio.sink", "type": "Spa:String:JSON", "value": { "name": "alsa_output.usb-Logitech_Headset-00.analog-stereo" }"#,
            r#""key": "default.audio.sink", "type": "Spa:String:JSON", "value": { "name": "alsa_output.unplugged" }"#,
        );
        assert_ne!(gone, PI);
        assert_eq!(parse_pw_dump(&gone).default_output().unwrap().id, 60);
    }

    #[test]
    fn nothing_readable_is_no_devices() {
        assert_eq!(parse_pw_dump(""), Devices::default());
        assert_eq!(parse_pw_dump("{}"), Devices::default());
        assert_eq!(parse_pw_dump("[1, \"x\", null]"), Devices::default());
        let d = parse_pw_dump("[]");
        assert!(d.default_output().is_none() && d.default_input().is_none());
    }

    #[test]
    fn reads_wpctl_volume() {
        assert_eq!(parse_volume("Volume: 0.40\n"), Some((0.40, false)));
        assert_eq!(parse_volume("Volume: 1.00 [MUTED]"), Some((1.0, true)));
        assert_eq!(parse_volume("Volume: x"), None);
        assert_eq!(parse_volume(""), None);
        assert_eq!(parse_volume("Volume: NaN"), None);
    }

    #[test]
    fn volume_is_held_to_0_to_100_percent() {
        assert_eq!(volume_arg(0.456), "0.46");
        assert_eq!(volume_arg(1.7), "1.00");
        assert_eq!(volume_arg(-1.0), "0.00");
        assert_eq!(volume_arg(f32::NAN), "0.00");
    }
}
