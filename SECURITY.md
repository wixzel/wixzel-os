# Security

Wixzel OS is a developer preview. Nothing here has had an outside security review yet.

## Reporting a problem

Please don't open a public issue. Report it privately through this repository's **Security** tab ("Report a vulnerability"). Only the maintainers can see the report.

Include what you did, what happened, and the version or build number (`wx update status` prints it on the Pi). A proof of concept helps.

We'll reply within a week. Please give us 90 days to fix it before you publish, or less if it's already being exploited.

## What counts

The guardrails are what matters most: `capd`, the sandbox, `os-mcp` and the update signing. Examples:

- An agent reads, writes or sends something its grants don't allow.
- A way around an approval, or a way to fake one.
- An update or image that the device accepts without a valid signature.

[docs/threat-model.md](docs/threat-model.md) says what we defend against. What it lists under "Out of scope" and "Known residual risks" is already known. For example, trusted surfaces such as the approval panel are best-effort on Hyprland until our own compositor (phase 5). Every guardrail has an attack-suite test in [attack-suite/](attack-suite/). A report that comes with a failing test is the easiest to act on.

## Supported versions

Only the newest build gets fixes until v0.1 is released.
