# Agents: match Omarchy, then beat it

> **Status:** plan, 2026-11-28. Aqeel's call (2026-11-28): agents are Wixzel's main thing; **first match Omarchy's seven agent features, then go past them.** Nothing here is built yet unless it says so. Every new screen gets a preview Aqeel approves before it's built; the eight agents previews were approved and built on 2026-11-28 (Screens, below).
> **Source for Omarchy:** omarchy.org/manual/ai/, its dictation and security pages, read 2026-11-28. Their manual changes often; recheck before relying on a detail.

## What we already have

| Piece | State |
|---|---|
| `wx run <agent>` (sandboxed launch, `--mcp-config` to os-mcp), `wx ps`, `wx stop`, `wx timeline`, `wx undo`, `wx install-wrappers` | Built (M2, M3), tested in the VM. Never run on the Pi. |
| Agent profiles | 16, one per catalogue agent (M1, below). |
| Installs in setup | Every picked agent, through `wx agent install`, at the end of setup, as the user (M1, below). |
| `wx do` (the ask bar's plan and run), os-mcp, wx-model, wx-voice | Built and tested in the VM; never run on the Pi. **The image has no local model**, so on the Pi `wx do` has only cloud models, and nowhere friendly to give it a key. |
| Dock | The Ask pill becomes "Claude Code · editing 3 files" while an agent runs through `wx` (built; not seen on the Pi). |
| Home | Lists running agents from `wx timeline` (built). |
| Settings | AI & agents, Permissions and Activity are layouts only, turned off. |

## Part 1: match Omarchy

Seven features, in the order they'll be built. Each lands in the Pi image and is checked there.

### M1. Many agents, installed on first launch

- **Omarchy:** 24 agent CLIs (`claude`, `codex`, `opencode`, `agy`, `amp`, `copilot`, `crush`, `cursor-agent`, `devin`, `grok`, `kimi`, `kiro-cli`, `qwen`, …). Each installs the first time it's run (mise lazy install) and updates itself through `omarchy update`.
- **Wixzel:** an agent catalogue in `wx`: one entry per agent with its name, maker, one line about it, how to install it, how to update it, its sandbox profile and its network hosts.
  - `wx agent list | install <id> | update [<id>] | remove <id>`. Installs go to the user's home (`~/.local/share/wixzel/agents/<id>`), never system-wide, so no password is asked.
  - First launch installs: typing `claude` in the terminal, picking it in Home, or the hotkey (M2) installs it if needed, with progress, then starts it. The same `wx install-wrappers` shims make each command go through `wx run`.
  - Updates run in the background once a day; a failed update keeps the version that works. Agents' own self-updaters are turned off or pointed at our copy (Omarchy notes `claude update` installs a second, untracked copy).
  - **First catalogue (16, kept by Aqeel 2026-11-28):** Claude Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Cursor CLI, Amp, Qwen Code, Kimi Code, Crush, Grok, Kiro, Devin, Antigravity, Pi, Ori (OpenRouter). Each needs an arm64 Linux build; any without one is left out and listed here as such after checking.
  - **Node:** several agents ship as npm packages. Node is allowed for agents (they're apps, not system services; vision principle 13 covers the system layer). It's fetched into the user's home on the first npm agent, pinned and hash-checked, and never on the image.
  - Each agent gets a profile in `profiles/` (hosts, MCP flag style, limits), with the sandbox's existing tests extended to every profile.
- **Done when:** every catalogue agent installs on the Pi by a first launch, starts sandboxed with os-mcp attached, and updates.

### M2. A default agent and a hotkey

- **Omarchy:** `omarchy default agent <name>` or a menu; **Super+Shift+Ctrl+A** opens it in a terminal; `omarchy agent prompt "…"` starts it with a task; one-letter terminal shortcuts (`a`, `c`, `cx`, `cy`). A fresh install asks once which to use.
- **Wixzel:**
  - Setup's agents step marks the first agent picked as the default; Settings > AI & agents changes it.
  - **Super+A** (Aqeel, 2026-11-28) opens the default agent in a new Terminal window in the last-used project folder (Home if none). **Changed 2026-11-28 after the Pi check:** the sandbox never gives an agent the whole home folder, so with no project it opens in `~/Projects` (made if missing), and Home or a folder holding it, given or remembered, also becomes `~/Projects`. Settings > Agents has an **Agents start in** row (Aqeel, 2026-11-28) to change it: a drop-down of the home's folders, `wx agent folder DIR`; choosing one also makes it the next start's folder. If no default is set, it opens the picker.
  - Files: right-click a folder > "Open in Claude Code" (the default's name). Home: the default agent pinned in Home's apps.
  - `wx agent start [<id>] [--in <folder>] [--prompt "…"]`, used by all of the above. Agents that take no starting prompt get it on the clipboard, with a toast saying so.
- **Done when:** Super+A, the Files item and Home each start the default agent in the right folder on the Pi.

### How M1 and M2 are built (2026-11-28)

- **The catalogue is the profiles.** Each `profiles/<id>.json` gains `maker`, `about`, `aliases` (setup's ids, such as `claude-code` for `claude`), `prompt` (how a starting task is passed, with `{task}` for it: `["{task}"]`, `["-i", "{task}"]`; left out when the agent can't take one) and `install`. Words after the program in `command` (Kiro's `chat`, Ori's `code`) come before any others.
  - `{"kind": "script", "url": "https://…", "shell": "sh"|"bash", "bin": ".local/bin/claude", "paths": [...], "env": {...}}`: the vendor's own installer, downloaded over HTTPS to a temporary file and run as the user. `bin` is where it puts the program (in the home); `paths` is what `remove` deletes; `env` holds the installer's own documented switches (Ori's `ORI_TELEMETRY=0`).
  - `{"kind": "npm", "package": "@google/gemini-cli", "bin": "gemini"}`: installed with a Node that `wx` fetches once into `~/.local/share/wixzel/node/<version>` (a pinned version, its SHA-256 checked before it's unpacked), into `~/.local/share/wixzel/agents/<id>/<stamp>`. A small launcher puts that Node first on PATH. `current` points at the working copy and moves only after an install succeeds, so a failed update keeps the old one.
- **Commands:** `wx agent list | install ID | update [ID] | remove ID | default [ID] | start [ID] [--in DIR] [--prompt TEXT] | launch ID [-- ARGS]`.
  - `launch` is what the terminal runs: it finds the program (PATH, then where it was installed), installs it first if it's missing (the progress shows in that terminal), notes the folder as the last project, then runs `wx run ID DIR -- PROGRAM ARGS`.
  - `start` opens a new Terminal (foot) in the folder (`--in`, else the last project, else `~/Projects`; never Home or a folder holding it) running `launch`, with the task as the first argument where the agent takes one; otherwise the task goes on the clipboard and a notification says so.
  - The `wx install-wrappers` shims now run `wx agent launch`, so typing `gemini` installs Gemini CLI on first use too.
- **The default agent** is `~/.config/wixzel/default-agent` (one id). Without it, the first agent picked in setup (`~/.config/wixzel/agents.json`); without that, the only installed one. With none of those, `start` opens the Terminal on a numbered pick list (`wx agent pick`) until the picker screen is designed.
- **Updates:** a user timer, `wixzel-agent-update.timer`, runs `wx agent update` once a day (and 10 minutes after boot if a day was missed). Agents' own updaters are turned off through each profile's `env` where the agent has a switch.
- **Super+A** runs `wx agent start`.
- **The first catalogue (built 2026-11-28, from vendor docs and install scripts read that day; agents-catalogue research notes):**

  | id | Agent | Install | Task at start | os-mcp |
  |---|---|---|---|---|
  | claude | Claude Code (Anthropic) | script | `claude "task"` | yes (`--mcp-config`) |
  | codex | Codex (OpenAI) | script (sh) | `codex "task"` | yes (TOML) |
  | gemini | Gemini CLI (Google) | npm | `-i` | yes (JSON) |
  | opencode | OpenCode (Anomaly) | script | none (v2 unverified) | yes (JSON, `mcp.servers`) |
  | copilot | GitHub Copilot CLI | script | `-i` | yes (JSON; top key unverified) |
  | cursor | Cursor CLI (`agent`) | script | positional | yes (JSON) |
  | amp | Amp | script | none (unverified) | yes (JSON, `amp.mcpServers`) |
  | qwen | Qwen Code (Alibaba) | script | none (unverified) | yes (JSON) |
  | kimi | Kimi Code (Moonshot AI) | script | none (unverified) | yes (JSON) |
  | crush | Crush (Charm) | npm | none (unverified) | yes |
  | grok | Grok Build (xAI) | script | none (unverified) | yes (TOML) |
  | kiro | Kiro (AWS, `kiro-cli chat`) | script | positional | yes (JSON) |
  | devin | Devin (Cognition) | script | positional | yes |
  | antigravity | Antigravity (Google, `agy`) | script | `-i` | yes (JSON) |
  | pi | Pi (Earendil) | npm | positional | yes |
  | ori | Ori Code (OpenRouter, `ori code`) | script | none (unverified) | no (gap) |

  All 16 have Linux arm64 builds, so none is left out. Node for the npm three is v26.13.1 (LTS), hash-checked. **Gaps:** os-mcp reaches 15 of the 16 (see "M1 status" below for Ori, the one it doesn't). Most agents' network hosts aren't published, so their profiles list only the known ones, and the sandbox asks for the rest. Agents' own updaters are off where a switch exists (Claude Code, Copilot, Amp); Cursor and Antigravity document none; Devin's is a config key (`auto_update` in `~/.config/devin/config.json`), which profiles can't write yet, and Ori documents `ORI_DISABLE_AUTOUPDATER`, not set yet.
- **os-mcp in JSON settings files (2026-11-28).** `wx run` knows a third MCP kind besides `flag` (Claude Code) and `toml` (Codex, Grok): `{"kind": "json", "file": ".gemini/settings.json", "at": ["mcpServers"], "server": {"command": "{os_mcp}", "args": []}}`.
  - `at` is the key path to the servers object: `["mcp", "servers"]` for OpenCode v2, `["amp.mcpServers"]` (one key with a dot in it) for Amp. `server` is the entry; every `{os_mcp}` in its strings becomes `/run/wx/os-mcp`.
  - The entry, `wixzel`, goes into the file in the agent's home layer only, never the real home. It starts from the layer's copy, else the real home's, else `{}`, so the agent's own servers stay. As with the TOML kind, once the layer has its copy, later edits to the real home's file don't reach the agent.
  - A file that isn't plain JSON (JSONC with comments) is left alone: `wx run` says so and starts the agent without os-mcp. The path must be relative with no `..`, and a link the agent leaves in its layer at that path (or a folder on the way) isn't followed; the TOML kind now refuses those links too. Unit tests and attack-suite tests (`launcher.rs`) cover each.
  - Profiles with it: Gemini CLI, OpenCode, Copilot (`.copilot/mcp-config.json` under `mcpServers`, with `"type": "local"` and `"tools": ["*"]`; **the top key is unverified**), Cursor, Amp, Qwen Code, Kimi Code, Kiro and Antigravity, each in the shape its vendor documents (agents-catalogue notes). OpenCode's file is `opencode.json`; a user who keeps only `opencode.jsonc` gets a second file, and whether OpenCode merges the two is **unverified**.
- **Setup installs through `wx agent` (2026-11-28).** The welcome setup's `finish` starts `wx agent install <setup id>` for every picked agent (ids such as `claude-code` and `gemini-cli` are profile aliases), each in its own transient unit, `wixzel-agent-install-<id>`, as the user, after waiting up to 10 minutes for the network (`nm-online`). The log stays `~/.cache/wixzel/agent-install.log`. So all four setup agents install, Codex and Gemini CLI included, and one that fails installs on first launch. The old per-agent scripts in `crates/wx-welcome/installers/` and their packaging are gone.
- **Not in this step:** the picker screen, Settings > AI & agents choosing the default, Files' "Open in …" item and Home's pin (each needs a preview or the Settings page turned on).
- **M1 status (2026-11-28):** written, with tests; CI builds and runs them. **None of it has been tried on the Pi.** What M1 still lacks:
  - **A Pi check:** each of the 16 installing by a first launch, starting sandboxed with os-mcp attached, and updating; setup's four installing at the end of setup.
  - **os-mcp now reaches 15 of the 16 (2026-11-29; CI builds it, not tried on the Pi).** Three more got a JSON `mcp` entry, with shapes from the vendors' docs and source read that day, so no new writer kind was needed:
    - Crush: `mcp.wixzel` (`{"type": "stdio", "command", "args"}`) in `~/.config/crush/crush.json`. Its source (charmbracelet/crush v0.104.0, `internal/config/load.go`, `mcp.go`) still loads the JSON files and merges them with `crushrc` (which wins on a clash), so a `crushrc` doesn't matter unless it defines its own `wixzel`.
    - Devin: `mcpServers.wixzel` (`command`, `args`) in `~/.config/devin/mcp_config.json` (docs.devin.ai, CLI MCP configuration; MCP servers moved to that file in v3000.3).
    - Pi: `mcpServers.wixzel` (`command`, `args`) in `~/.pi/agent/mcp.json` (docs.pi.dev, MCP servers; the built-in `builtin:mcp` extension reads it, and it's on unless turned off). With accounts, it moves into the account's folder like the other files.
  - **Ori still has no os-mcp.** Ori 0.17.3 (20 Nov) retired the old TypeScript agent, which read `~/.ori/mcp.json`; 0.17.4 (23 Nov) brought back `ori code` as a new Ori Code agent, and neither its changelog nor its configuration page says where it keeps MCP servers or what shape it uses (openrouter.ai/docs/guides/ori, read 2026-11-29). It waits for OpenRouter to document it.

### M3. Usage and limits

- **Omarchy:** a panel in the top bar with each subscription's plan and meters for the 5-hour and weekly limits, time to reset, prepaid balances, a rotating usage line, and local models.
- **Wixzel:** an **Agents** popover from the dock's Ask pill (click), and the same in Settings > AI & agents:
  - One card per signed-in agent: plan, a meter per limit with time to reset, or the balance.
  - "Running now" (from `wx ps`) with Stop.
  - Refreshed every 15 minutes, and when an agent ends.
- **Risk to check first:** limits come from each provider's own usage endpoint or the CLI's local files; some aren't documented and may change. Per agent, write down where the number comes from; an agent whose limits can't be read shows sessions and tokens only.
- **Preview:** approved 2026-11-28 (screens 2 and 3) and built (Screens, below).
- **Where the numbers come from (researched 2026-11-28, from Omarchy's collectors, the agents' open-source code and their docs; none tried on the Pi).**
  - **Claude Code:** the endpoint behind its `/usage` command, `api.anthropic.com/api/oauth/usage`, with the sign-in in its folder (`.credentials.json`). It isn't documented and refuses frequent calls. The status-line JSON is documented but only exists while a session runs.
  - **Codex:** the `rate_limits` it writes into its session logs (`sessions/**/rollout-*.jsonl`), no network. The fields match its open-source protocol; the line's outer shape is **unverified**, so the reader looks for `rate_limits` anywhere in a line. They are only as fresh as its last answer. `codex app-server`'s documented `account/rateLimits/read` would mean running the agent outside its sandbox, so it isn't used.
  - **The others with a reader (built 2026-11-29; none tried with a real sign-in or on the Pi).** Each asks only the vendor's own host, with the sign-in the agent keeps in its account folder, read in place and never refreshed. A sign-in that has lapsed reads "paused: start the agent to renew it", keeping the last numbers. None of these sources is documented by its vendor, so every record says `documented: false`.
    - **Grok:** `cli-chat-proxy.grok.com/v1/billing?format=credits`, the endpoint behind Grok's `/usage` view, with the token in `.grok/auth.json`; a unified-billing account also gets the monthly quota from `/v1/billing`. The plan is `subscription_tier_display` in `.grok/settings_cache.json`. Source: Omarchy's Grok collector and its test.
    - **Kimi Code:** `api.kimi.com/coding/v1/usages`, what `/usage` asks, with `access_token` from `.kimi-code/credentials/kimi-code.json`. Both answer shapes are read: `usage` plus `limits` (kimi-cli's open-source `/usage`), and the `usages` map (`limit_5h`, `limit_7d`, monthly) Omarchy reads from Kimi Code 2.x. The `usages` shape is known only from Omarchy.
    - **Cursor:** `api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage` and `GetPlanInfo`, the dashboard calls the Cursor CLI makes, with `accessToken` from `.config/cursor/auth.json` (a JWT; its `exp` decides "paused"). The meters are Cursor's own percentages (included, auto, named models) plus the on-demand cap. The editor's `state.vscdb` isn't read (it's a database). Source: Omarchy's Cursor collector.
    - **Gemini CLI:** Google's Cloud Code API, `cloudcode-pa.googleapis.com/v1internal:loadCodeAssist` for the plan and project, then `retrieveUserQuota` for each model's bucket, as Gemini CLI's own code calls them (`packages/core/src/code_assist/server.ts`, whose test supplies the sample), with `.gemini/oauth_creds.json`. Its access token lives an hour and only Gemini CLI renews it, so between sessions the record often reads paused with the last numbers. A sign-in kept in the keychain (`GEMINI_FORCE_ENCRYPTED_FILE_STORAGE`) isn't read.
    - **Antigravity:** the same API on `daily-cloudcode-pa.googleapis.com`, `retrieveUserQuotaSummary` (Gemini's 5-hour and weekly buckets, and Claude/GPT ones once used), falling back to `retrieveUserQuota`'s fullest Gemini bucket, with `.gemini/antigravity-cli/antigravity-oauth-token`. agy keeps its sign-in in the keyring when it has one, and the keyring isn't read. Source: Omarchy's agy collector and its test.
    - **Devin:** no network. The GetUserStatus answer its CLI caches on every start, `.cache/devin/cli/user_status.*.bin` (base64 protobuf), read with Omarchy's field numbers (daily and weekly percent left, resets, and credit buckets). The field numbers are reverse-engineered, so this is the most fragile reader. As fresh as Devin's last start.
    - **OpenCode:** OpenCode Go's `opencode.ai/zen/go/v1/usage` (rolling 5-hour, weekly, monthly), with the `opencode-go` or `opencode` key in `.local/share/opencode/auth.json` (opencode's own `{type, key}` entries; other providers' keys are never sent). A key without a Go plan (403) has no limits, so the record falls back to sessions. Source: Omarchy's OpenCode collector.
    - **Ori:** OpenRouter's documented `openrouter.ai/api/v1/key`: the key's spending cap as a meter and a balance, and free models' daily requests. Ori's docs put file-stored sign-ins under `.ori/auth/plaintext/` but don't give their form, so the reader takes the first `sk-or-` key found there. **Unverified:** that Ori's sign-in is such a key. Protected storage (`ORI_CREDENTIAL_STORAGE=protected`) isn't read.
    - **Amp:** `ampcode.com/api/internal?userDisplayBalanceInfo`, which answers with the text `amp usage` prints (Amp Free's dollars left of its allowance, a tier's agent usage, individual credits as a balance), with the `apiKey@https://ampcode.com/` entry in `.local/share/amp/secrets.json`. Source: CodexBar's Amp provider and its tests, which supply the samples. **Unverified:** the `secrets.json` entry name, known from community guides only.
  - **Sessions and tokens only (built 2026-11-29).** Every record now carries `activity`: sessions in the last 24 hours and, where the agent writes them down, tokens. Sessions come from Wixzel's own session records (`wx session list`), each one kept in the usage record from one check to the next, since a finished session's record is cleared once it's seen. An agent with no limits says why in its note, followed by "Last 24 hours: 2 sessions, 18.2k tokens."
    - **pi:** tokens and sessions from its session logs, `.pi/agent/sessions/*/*.jsonl` (assistant messages', `usage` entries' and summaries' `usage.totalTokens`), in the format its `docs/session-format.md` documents. It runs on the user's own model keys, so there are no plan limits.
    - **Crush:** on the user's own keys too, so no limits. Its sessions are in a per-project SQLite database, which isn't read, so sessions come from Wixzel's records only.
    - **Copilot:** GitHub's quota answer (`api.github.com/copilot_internal/user`, `premium_interactions`, as Omarchy reads it) needs Copilot's sign-in, which it keeps in the keyring, or in `config.json` in a form GitHub doesn't document. Omarchy asks with `gh`'s token instead, which isn't Copilot's own file, so it isn't used. Its token counts are in `session-store.db` (SQLite), not read either.
    - **Kiro:** its sign-in is in a SQLite database, and the endpoint behind `/usage` isn't documented. Neither Omarchy nor any open source we found reads it.
    - **Qwen Code:** Alibaba shows Coding Plan quotas only on its web console, and Qwen Code reads none of its own (Omarchy: same).
    - Tokens for Copilot, Qwen Code, Grok and the others with local logs aren't counted yet; their formats are known only from Omarchy.
- **Built (2026-11-28, extended 2026-11-29; CI builds it, not tried on the Pi):** `wx agent usage [--json] [--refresh]` reads every agent with a reader above, for every account, and keeps one record per agent in `~/.local/state/wixzel/usage/`. The records hold the plan, a meter per limit with its reset, or a balance, plus when the numbers are from, whether they're stale, whether the source is documented, and the last day's sessions and tokens.
  - A failed check keeps the last numbers, marked stale, and a window past its reset shows 0%. A vendor is asked at most once a minute, even on refresh.
  - Tokens are read in place and handed to curl on stdin, never on its command line. Only plain token characters are used, each URL is a constant on the vendor's host, and curl follows no redirects. Nothing is refreshed or written anywhere.
  - The user timer `wixzel-agent-usage.timer` runs it every 15 minutes.
  - Unit tests: Codex's snapshot, Claude's answer, a token that would break curl's config being refused, resets, and the switch's choice. Also each new parser, with samples from Gemini CLI's own test, kimi-cli's `/usage`, OpenRouter's documented example, pi's session-format doc, CodexBar's Amp tests, and Omarchy's collectors and tests (Grok, Cursor, Antigravity, Devin, OpenCode).
  - **Unverified:** whether Claude's `utilization` is a percent (0–100), as Omarchy reads it, or a fraction. None of the new readers has been tried against a real account, so each answer's shape rests on its source above. The screens show the fallback through the record's note; showing `activity` as its own line on the card would need a preview.

### M4. More than one account

- **Omarchy:** several accounts for Claude, Codex and Grok; switch from the panel or a command; auto-switch near a limit (notify at 95%, a click switches to the one with the most room); copy logins to another machine over SSH.
- **Wixzel:** accounts per agent in the Agents popover and Settings: Add account (signs in through a private browser window so the wrong one isn't picked up), Use, Rename, Remove, and **Switch automatically near the limit** (a notification with Switch, as Omarchy). Done by giving each account its own config folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GROK_HOME`) and starting new sessions with the active one; running sessions keep theirs. Copying logins to another machine waits until Wixzel runs on two machines.
- **Preview:** approved 2026-11-28 (screens 2 and 3) and built: Add, Use, Rename and Remove in Settings > Agents, and the account switch in the Agents popover (Screens, below).
- **Built (2026-11-28; CI builds it, not tried on the Pi):** the accounts, and their screens.
  - A profile's `accounts` names the agent's documented config-folder variable and the folder it replaces: Claude Code `CLAUDE_CONFIG_DIR` (`.claude`), Codex `CODEX_HOME`, Grok `GROK_HOME`, Copilot `COPILOT_HOME`, Kimi Code `KIMI_CODE_HOME`, Kiro `KIRO_HOME`, Pi `PI_CODING_AGENT_DIR` (`.pi/agent`), and Gemini CLI `GEMINI_CLI_HOME`, a root its `.gemini` goes under. That Kiro's variable replaces `~/.kiro` as a whole is **unverified**.
  - Each account is a folder in the agent's own layer (`~/.agent-accounts/NAME` as the agent sees it), so no other agent sees it and nothing lands in the real home. `wx run` sets the variable for the account in use (`~/.config/wixzel/accounts/<agent>`) and moves os-mcp's entry, the theme and the guide into that folder, so every account gets them. Running sessions keep theirs.
  - `wx agent account ID [add NAME | use NAME | usual | rename OLD NEW | remove NAME | sign-in NAME]`. Signing in is the agent's own; for Claude Code and Codex it starts when the account is added (below), and other agents sign in the first time they start with it.
  - **Switching near a limit (2026-11-28):** with `wx agent usage auto ID on` (Settings' per-agent switch), when the account in use reaches 95% of any limit, new sessions move to the account with the most room that's below 95%. A notification says so. It switches rather than asking, because the switch is the user's own choice and there's no confirm step. Running sessions keep their account.
  - **Signing in through a private browser window (2026-11-29; CI builds it, not tried on the Pi or with a real account):**
    - Add account (Settings > Agents, or `wx agent account ID add NAME`) starts the agent's own sign-in command for the new account's folder: in a Terminal window titled "Sign in to *Agent*" from Settings, or right there from a terminal. It runs in the agent's usual sandbox, in an empty folder of Wixzel's own (`~/.cache/wixzel/sign-in`), with no Wixzel tools. A failure stays on screen until Enter.
    - The sandbox has no display and no session bus, so an agent couldn't open a browser before; it still can't in an ordinary run (attack suite: `an_ordinary_run_has_no_way_to_open_a_browser`). A sign-in run, and only a sign-in run, gets one more socket (`/run/wx/sign-in.sock`) and an `xdg-open` first on `PATH`, also set as `BROWSER`, that hands the page to `wx run`. `wx run` opens it only if it's https on a host the agent's profile already lets it reach (no `*`, no user name in the address), at most four windows a run.
    - The page opens with `/usr/libexec/wixzel/private-browser` (POSIX sh, in the image): Chromium, `--incognito`, with a throwaway `--user-data-dir` under `$XDG_RUNTIME_DIR`, so the browser's usual sign-ins aren't there. The profile is deleted when the window closes, or when the sign-in ends (wx closes the window).
    - Both agents' pages send the browser back to `http://localhost:PORT/…`, which is inside the sandbox's own network. For the run's length, `wx run` listens on 127.0.0.1 at the port the page's `redirect_uri` names (from 1024, and only that one) and joins each connection to the agent's port through a connection the sandbox's relay keeps waiting on the socket. If something else already has the port, the page isn't opened, so the redirect can't go to another program. This is the one new opening, and only while a sign-in runs.
    - Which agents: the sign-in commands are from the vendors' docs, checked 2026-11-29. **Claude Code:** `claude auth login` (CLI reference; its authentication page says it opens a browser window, and a code the browser shows can be pasted into the terminal). **Codex:** `codex login` (its auth page: a browser flow with a localhost callback server, 1455 by default). Grok, Copilot, Gemini CLI, Kimi Code, Kiro and Pi keep signing in on first start, in whatever browser they reach; their docs weren't checked for a sign-in command.
    - **Unverified:** neither vendor documents how its CLI picks a browser, so whether each one uses `BROWSER` or `xdg-open` (both are set) is untried, and so are the localhost hand-back, Chromium's flags on the Pi, and the window closing when the sign-in ends. Codex's device-code sign-in (`codex login --device-auth`) isn't used: it needs a setting turned on in ChatGPT first. Unit tests cover the page check, the port and redirect parsing, the socket's answers, a named account's folder, the sign-in command, and that only a sign-in run gets the socket and browser.

### M5. Crash help

- **Omarchy:** watches systemd-coredump; a crash notification hands it to the default agent with a diagnose skill; mute per program; a toggle.
- **Wixzel:** the shell's notification service gets a "*App* quit unexpectedly" notification with **Ask Claude Code** (the default agent's name). It starts the agent in a new Terminal with the core dump's summary (`coredumpctl info`) and a diagnose skill, read-only (the agent can read the dump and logs, not change the system). Mute per app from the notification; a switch in Settings.
- **Done when:** a test crash on the Pi shows the notification and the agent gets the dump.
- **Built so far (2026-11-28; CI builds it, not tried on the Pi):**
  - `wx crash watch`, the user unit `wixzel-crash-help.service` (on by preset, with the graphical session), follows the journal for systemd-coredump's reports (`MESSAGE_ID=fc2e22bc…`) of this user's programs and posts "*App* quit unexpectedly" with the actions **Ask** *the default agent* and **Mute**. A crash loop is one notification a minute. Reading coredump entries needs the journal: the first user is in `wheel`, which Fedora lets read it; for other users this is **unverified**.
  - `wx crash help PID` puts `coredumpctl info` in `~/.cache/wixzel/crashes/<app>-<pid>/crash.txt`, trusts that folder for the default agent (Wixzel made it, so there's no question), and starts the agent there with a task to explain the crash in plain words and change nothing outside the folder. The agent is in its usual sandbox, so "read-only" is the sandbox's walls plus that folder; it doesn't read the journal itself.
  - `wx crash mute NAME | unmute NAME | on | off | status`, kept in `~/.config/wixzel/crash-help.json`, for the notification's Mute and the Settings switch.
  - The notification service now keeps a notification's actions (and says it supports them).
- **Screens (approved and built 2026-11-28, screen 5; not tried on the Pi):** the clock's panel draws the notification's Ask and Mute, which run `wx crash help PID` and `wx crash mute NAME`, and Settings > Agents has the When an app crashes switch.

### M6. Our look in the agents

- **Omarchy:** switching theme updates Claude Code, OpenCode, Pi and Hermes.
- **Wixzel:** `wx-shell theme --apply` (already run on every light/dark change) also writes each installed agent's theme setting: light or dark, and where an agent takes colours, Wixzel's palette. Terminal (foot) already follows.
- **Built (2026-11-28; CI builds it, not tried on the Pi):** a profile's `theme` says where the agent keeps its setting and the value for each choice: `{"kind": "json", "file": ".gemini/settings.json", "key": ["ui", "theme"], "light": "Default Light", "dark": "Default"}`, or `"kind": "toml"` for one top-level key or a key in a table (`["ui", "theme"]` writes `theme = …` under `[ui]`; a file that sets `ui` some other way, such as `ui.theme = …` at the top, is left alone).
  - `wx run` writes it at every start, and `wx agent theme [light|dark]` writes it into every agent that already has a layer; `wx-shell theme` (a change, and `--apply` at login) runs that in the background. Like os-mcp's entry, it goes only into the agent's home layer, the copy the agent reads, starting from the real home's file; JSONC is left alone, paths stay inside the home, and links in the layer aren't followed (unit and attack-suite tests).
  - Agents with it, from documented values: Claude Code (`theme` in `.claude/settings.json`: `light`, `dark`), Gemini CLI (`ui.theme`: `Default Light`, `Default`), OpenCode (`theme.mode` in `.config/opencode/cli.json`) and Kimi Code (`theme` in `.kimi-code/tui.toml`).
  - Added 2026-11-29 (CI builds it, not tried on the Pi), from the vendors' docs and source read that day:
    - Grok: `[ui] theme` in `.grok/config.toml`, `grokday` and `groknight` (docs.x.ai, Grok Build theming).
    - Qwen Code: `ui.theme` in `.qwen/settings.json`, `Qwen Light` and `Qwen Dark` (QwenLM/qwen-code, `packages/cli/src/ui/themes/qwen-light.ts` and `qwen-dark.ts`).
    - Devin: `theme_mode` in `.config/devin/config.json`, `light` and `dark` (docs.devin.ai, CLI config file). Devin allows comments in that file; one with comments is left alone, as with any JSONC.
    - Pi: `theme` in `.pi/agent/settings.json`, `light` and `dark` (docs.pi.dev, themes and settings).
    - Antigravity: `colorScheme` in `.gemini/antigravity-cli/settings.json`, `light` and `dark` (antigravity.google/docs/settings, CLI tab).
    - Crush: `options.tui.active_theme`, `rose-pine-dawn` (its one light built-in) and `charmtone-panther` (the default, dark), in `.local/share/crush/crush.json`, the file Crush's own theme picker writes and which overrides `~/.config/crush/crush.json` (charmbracelet/crush, `internal/ui/styles/themes.go`, `internal/config/store.go`).
  - **Gaps (no light/dark setting to write):** Copilot (`theme` is a palette, `default`, `github`, `dim`, `high-contrast` or `colorblind`, not light or dark; docs.github.com CLI config reference), Codex (`tui.theme` only overrides syntax highlighting, and with it unset Codex picks a light or dark one from the terminal's background, so it already follows foot; openai/codex `tui/src/render/highlight.rs`), Cursor (`~/.cursor/cli-config.json` has only `display.*` switches), Amp (no theme setting in its CLI settings), Kiro (`~/.kiro/settings/cli.json` has no theme; only `NO_COLOR`) and Ori (`ORI_TUI_THEME` takes a palette name, but the names, apart from an "OR Light" in the changelog, aren't documented, and they were for the TUI that 0.17.3 retired). Wixzel's palette in agents that take colours (Claude Code's `custom:<slug>` themes) isn't done: the custom theme format isn't documented.

### M7. Desktop AI apps and local models in one place

- **Omarchy:** an Install > AI menu (ChatGPT, Claude desktop, Perplexity, Hermes, OpenClaw, T3 Code) and LM Studio or Ollama for local models, shown in the panel.
- **Wixzel:** an **AI** section in Home's All apps ("Get more"), installing desktop AI apps as Flatpaks or their own packages, and Ollama for extra local models (models it serves appear in wx-model's list and the Agents popover). Waits on how Wixzel installs apps (the Store, M4 §F); until then, the few with an arm64 Linux build get a one-click install from Home.
- **Built (2026-11-28; CI builds it, not tried on the Pi):** `wx get list [--json] | install ID` reads `/usr/share/wixzel/get-more.json`, the backend for Home's approved "Get more" section. An entry installs one of two ways:
  - A Flatpak from Flathub. It's offered only where Flatpak is installed, which comes with the Store.
  - A model for the model service. The file is downloaded over HTTPS, checked against its pinned SHA-256 (refused on a mismatch) and added to `models.json`. An entry without a pinned hash isn't offered.

  Unit tests cover the catalogue's checks and the `models.json` edit.
- **Empty for now, on purpose:**
  - No assistant app's arm64 Linux build is confirmed (Claude's and ChatGPT's desktop apps have no official Linux build that we know of), and Flatpak isn't in the image yet.
  - Every model needs its file and SHA-256 chosen, and that means downloading it, which is Aqeel's call (item 1).
  - Ollama itself waits on the Store too.

### Also from Omarchy, small

- Screen text to the clipboard: **Super+Shift+T**, pick an area, Tesseract (local) puts the text on the clipboard with a toast. With R2.7's screenshot keys.
  - **Built (2026-11-28; not tried on the Pi):** `image/rootfs/usr/share/wixzel/hypr/screen-text.sh` (slurp, grim, `tesseract`, wl-copy, a notification), bound in `desktop.lua`; `tesseract` and its English data are in the desktop packages, and `image/check.sh` looks for both. English only for now: other setup languages need their `tesseract-langpack-*` and a way to pick them.

## Part 2: beat Omarchy

After Part 1. Each is something Omarchy doesn't do at all.

1. **AI that works on first boot, offline.** A small local model in the image (**Gemma 4 E2B, Aqeel 2026-11-28**; its speed, memory and size are measured on the Pi first, and if the Pi can't run it comfortably the alternatives come back to Aqeel) behind wx-model, and a **"Your AI" step in setup**: Use on this device, Add a cloud account (Claude, OpenAI, Gemini, OpenRouter, by signing in or a key), or both. Omarchy leaves local models to LM Studio or Ollama and its default dictation is cloud.
   - **Built (2026-11-28; CI builds it, not tried on the Pi):** the image carries the model service as a user unit (`wixzel-model.service`, `wx-model serve`) and its engine, llama.cpp's pinned `b12810` release, in `/usr/libexec/wixzel/llama` (fetched and hash-checked at build by `dev/fetch-llama.sh`; `check.sh` runs it). The model isn't in the image: **Gemma 4 E2B, Q4_0 from ggml-org (2.7 GB, Apache-2.0), pinned to revision `2a8538c` and SHA-256 `8e30dff3…`** (Aqeel allowed the download, 2026-11-28), is Get more's first entry (`wx get install gemma`). Setup's "On this device" or "Both" downloads it in the background after setup, like the agents; it becomes models.json's default, and the ask bar's planner (`orchestrator`) may use it unless it was set otherwise. **Gaps:** not offline on first boot (the file comes after setup, so the first plans wait for a 2.7 GB download); Q4_0 was picked for size, not measured; ADR-0010's Pi benchmark (speed, memory, plan quality) is still to do, so it stays proposed.
   - **Models on this device in Settings (Aqeel, 2026-11-28; CI builds it, not tried on the Pi):** Settings > Agents has an **On this device** group, read from the new `wx model` command:
     - **Model:** a drop-down of the installed models; the choice is models.json's default (`wx model use NAME`, which restarts the model service).
     - **Download status:** a model being fetched shows how much has arrived of how much, with a bar, read every two seconds (`wx model list --json`: the download holds `~/.local/state/wixzel/models/NAME.lock`, and the `.part` file's size is the progress). One that failed says why and offers Try again; the catalogue's others offer Get. Get more's downloads go the same way, so setup's background download of Gemma shows here too.
     - **Catalogue:** Gemma 4 E2B, plus Qwen3 1.7B and 4B (Q4_K_M, Apache-2.0) and Gemma 4 E4B (Q4_0), each pinned to a revision and SHA-256 from Hugging Face's listing. Which runs well on the Pi isn't measured.
     - **Newest from Hugging Face:** on Show, the newest GGUF repositories of `ggml-org`, llama.cpp's own organisation (`wx model latest`). Get on one (`wx model get hf:OWNER/REPO`) reads the repository at its current revision, takes a 4-bit file (Q4_K_M, then Q4_0, IQ4_XS, Q4_K_S, IQ4_NL, else the smallest; never the vision projector), and pins that revision and the file's SHA-256 from the listing before downloading. **Not reviewed:** these aren't vetted like the catalogue; a new architecture may need a newer engine than the pinned llama.cpp, and one too big for the Pi's memory isn't refused yet.
     - **Your own model:** a `.gguf` path or an https link (`wx model add PATH|URL [--sha256 HEX] [--name NAME]`). A file's SHA-256 is taken when it's added (or checked against the one given), and the model service refuses it if it changes later.
2. **Ask for anything, and it gets done.** Super+Space (and voice) runs through `wx do`: apps, settings, files, the web, other agents. Simple things happen at once; a plan is shown only for several steps; a tap only for what can't be undone. Omarchy's Super+Space is a menu.
   - **Pi check (2026-11-28):** the ask bar said "no tools are available to plans": the image's policy granted the user nothing, so plans had no tools. Fixed (Aqeel's call): the image's policy now gives the user their local file tools (m4-images.md), agents still nothing; attack test `the_images_default_policy_gives_agents_nothing`. The next gap was the model: see item 1.
   - **Pi check (2026-11-29):** with the model service running (the Pi image hadn't enabled it; fixed in the user preset), "create a sample folder on the desktop" worked in about 15 to 20 seconds on Gemma 4 E2B. But a click outside the bar lost its progress, nothing in the dock showed it, and it couldn't be stopped. Changed (Aqeel, 2026-11-29): a request now runs on its own and shows in the bar, the pill and the Agents popover, with Stop and how long it has run (m2-orchestrator.md, "A request outlives the bar"). The popover also shows how long each working agent session has run.
   - **Pi check, second request (2026-11-29):** "inside the sample folder in desktop, create a text file with system info" made `~/Desktop/sample` (no folder, no `.txt`) holding "System information placeholder". The planner was at fault more than the model: it never offered `$step` values, so no model could pass the system information into the file, and nothing showed what tools return. Changed: the planner offers `$step` values, lists each tool's text outputs, and has rules for folders, `.txt` and invented content; `os.system.info`, `fs.list_directory` and `fs.search` gained a plain-text `summary` (m2-orchestrator.md, step 3; m1-capd.md), so "save a list of my Desktop in a file" can work too. **Built (2026-11-29; CI builds it, not tried on the Pi):** a plan can mix a step's output with the model's own words (`$concat`, so "…with system info and a title line" works) and repeat a step for every item an earlier step found (`for_each` with `$item`, at most 50 times a step and 100 calls a plan, each repetition checked by `capd` like any call; a plan above `local_write` still waits for the user, whose request shows that the step repeats and over what). `fs.rename` gained `to_folder`, so "move every PDF on my Desktop into a folder called PDFs" can run (m2-orchestrator.md, "Mixing text with outputs, and repeating a step"). Unverified on the Pi; if Gemma 4 E2B still misplans, try Qwen3 4B.
3. **Voice that acts.** Hold a key: in a text field it types clean text (fillers out, names right, in every setup language); with nothing focused it's a request to `wx do`. Local by default.
   - **Built (2026-11-28; not tried on the Pi):** hold **Super+V** (provisional; the key is Aqeel's call) runs `voice-key.sh`. If a window is in front, `wx-shell voice --type` listens in dictation mode and, when you let go, types the cleaned words into that window with `wtype` (the pill leaves the keyboard with the window). With no window in front, it's the existing voice request through `wx do`. Unit test: dictation types the words and never runs them. **Gaps:** Wayland doesn't tell us whether the focused thing is a text field, so any window in front gets typing. "Every setup language" waits on the voice engine's other languages (m1-voice.md). Item 2 (Super+Space through `wx do`) was already built in m4-toolkit.md.
4. **Agents that use the OS properly.** Every agent gets os-mcp: real actions (change a setting, open or arrange apps, files, notifications, the clipboard, the calendar) with undo, instead of editing config files (Omarchy's own skill says to be ready to roll back). A "Wixzel" skill in each agent's skills folder describes them.
   - **Built (2026-11-28; CI builds it, not tried on the Pi):** os-mcp reaches 15 of the 16 agents (M1 status). The guide, `crates/wx/guide/wixzel.md`, says what os-mcp's tools are for, how to ask for access or a system change, that the project's facts are in its resources (item 9), and when to offer one. A profile's `guide` puts it where the agent reads instructions, in the agent's home layer only: Claude Code as a skill (`.claude/skills/wixzel/SKILL.md`), and as a marked section of Codex's `.codex/AGENTS.md`, Gemini CLI's `.gemini/GEMINI.md`, Qwen Code's `.qwen/QWEN.md` and OpenCode's `.config/opencode/AGENTS.md`, keeping the user's own text. The guide points at the resources rather than carrying a summary of the facts. **Gaps:** the other agents' global instruction files aren't documented in our notes.
5. **Free to run, nothing to fear.** Agents run in their no-questions modes, like Omarchy's, but inside the sandbox: keys, passwords and other projects aren't there for them, and there's no "give the agent root" switch. System changes go through `wx-sys` with one tap. The user doesn't see any of this unless something needs them.
   - **Built (2026-11-28; CI builds it, not tried on the Pi):** a profile's `free` lists the agent's own no-questions switches, which `wx agent launch` (the terminal, Super+A, the wrappers) adds after the program; `wx run` on its own doesn't. Claude Code `--dangerously-skip-permissions`, Codex `--dangerously-bypass-approvals-and-sandbox` (its own sandbox would nest inside ours), Gemini CLI and Qwen Code `--yolo`, Copilot `--allow-all-tools`, Cursor `--force`, Amp `--dangerously-allow-all`, Kiro `--trust-all-tools`. **These flags are from the vendors' docs as I know them and aren't in the research notes: unverified until the Pi check.** OpenCode keeps permissions in its config, and the rest have no documented switch. There's no setting to turn this off yet.
6. **See what they did, and undo it.** Settings > Activity and the Agents popover show each agent's day in plain words (files changed, commands run, sites reached), from capd's timeline, with Undo per change.
7. **Everything without the terminal.** Picking, signing in, switching accounts, limits, stopping and history are all in setup, the dock and Settings. Nothing in Part 1 or 2 is terminal-only.
8. **Agents in the dock, live.** The Ask pill already shows what an agent is doing; add a count badge for agents waiting on you and a click-through to that agent's window. Each running agent shows as working, waiting on you, or done, and its session keeps running when its window is closed, so it can be opened again from the dock.
   - **Built (2026-11-28; CI builds it, not tried on the Pi):** the sessions and their state; the dock's badge and the popover came with the screens.
     - `wx agent start` (Super+A, the picker, crash help) now opens the Terminal on `wx session open NAME`. The first open starts a small holder, `wx session serve`, in a session of its own: it keeps the agent on a pseudo-terminal and a socket in `$XDG_RUNTIME_DIR/wixzel/sessions` (folder 0700, peers checked by uid). Closing the window ends only the attach; the agent keeps running. `wx session show NAME`, the dock's click, brings forward the window that's open on it (by its app id, through `hyprctl`) or opens a new one, which redraws the agent's screen. `wx session close NAME` hangs it up. **After the Pi check (Aqeel, 2026-11-28):** the dock groups one agent's session windows under one icon (a click brings its newest window forward), and while an agent isn't installed yet, `wx agent start` brings its open window forward instead of opening another.
     - `wx session list --json` gives each session's agent, project and state. **Working** means it wrote to the screen in the last 5 seconds. **Waiting on you** means it went quiet, or rang the bell since your last key (a window title's BEL doesn't count). **Done** means it exited; it stays listed until it's seen or a day has passed. These states are a guess from the screen, not the agent telling us: an agent that thinks without printing shows as waiting. Whether that's good enough is **unverified** until it's tried with real agents on the Pi.
     - Agents' sandboxes don't have `/run/user`, so one agent can't type into another's session (attack-suite test `another_agents_session_socket_is_out_of_reach`).
     - **Unverified:** that the holder outlives foot under Hyprland (it's in its own session but foot's cgroup). If Hyprland puts foot in a scope it stops on close, the holder needs a scope of its own.
     - **Screens (approved and built 2026-11-28, screen 3; not tried on the Pi):** the Ask pill's amber count of sessions waiting on you, and the Agents popover listing them, waiting first, with Open, Stop and Undo.
9. **What one agent learns, the others know** (Aqeel, 2026-11-28). Built on the context store (M3 §A, §B, [m3-context.md](m3-context.md); built and tested in the VM, never on the Pi). Today a fact an agent offers (`context_propose`) is readable only by that agent and the orchestrator. The change:
   - A fact an agent learns about a project (its stack, how to run its tests, decisions made, what's left to do) is readable by every agent the user lets into that project. Open Codex where Claude Code worked yesterday, and Codex starts knowing what Claude Code learned. Facts about the user themself (profile, people) still go only to the agents the user picks.
   - Facts keep their source: who offered them, from what, and whether the user entered them or an agent guessed. A guess from a web page or a file is never handed on as if the user said it (the memory-poisoning rule in architecture §4.7).
   - Each agent's day in Settings > Activity shows what it shared and what it read, and the user can delete or correct any fact, or stop one agent seeing another's. Settings > Context lists them all (built, screen 8).
   - Agents get the project's facts when they start (os-mcp resources, plus a short summary in the Wixzel skill from item 4), so nothing has to be pasted.
   - Neither Omarchy nor T3 Code has this (checked 2026-11-28): Omarchy shares one skill between agents, and T3 Code moves a conversation from one agent to another within a thread; neither keeps facts that every agent reads.
   - Needs a design change first: the readers rule for agent-offered facts, then a preview of the Activity and Context screens.
   - **Built (2026-11-28; CI builds it, not tried on the Pi):** ADR-0013 turned out to be accepted, so the rule is a new decision, [ADR-0015](../decisions/0015-shared-project-facts.md) (proposed), rather than a change to it. `capd` stores the proposing task's project with each fact; another agent reads a `projects` fact when its task is in the same project, it holds the Projects grant, the fact isn't from a tainted task or sensitive, and the user hasn't walled it off from the author (`wx context wall READER SOURCE`). Agents get it through `context.list`/`read` and os-mcp's resources with its `source`, `trust` and `project`. Unit tests in `capd`, attack-suite tests in `context.rs` (same project only, no user facts, no grant no read, walls, sensitive) and `provenance.rs` (a tainted task's fact stays put).
   - **Screens (approved and built 2026-11-28, screen 8; not tried on the Pi):** Settings > Activity (what each agent shared and read) and Settings > Context (sources, corrections, walls). The Projects grant is still the user's to give per agent; whether letting an agent into a project should give it is a question for Aqeel.

## Screens (approved 2026-11-28)

Aqeel approved all eight previews in `docs/previews/agents/` as drawn (2026-11-28), with their proposals:
- "Get more" (Assistant apps, Models for this device) in place of an "AI" section, and "Where should Wixzel think?" as setup's step.
- One "Switch automatically near the limit" per agent, and bare icons for Rename and Remove.
- The robot tile for every agent until logos are sorted out.
- Hold-to-talk on Super+V.

A crash names the app as its desktop entry does (foot is "Terminal"). ADR-0015 stays proposed: approving the Context screen isn't accepting the decision.

What the screens read, all from `wx`, so the screens never reach a network or another agent's files themselves:
- `wx agent list --json`: each agent with installed, default, its accounts and the one in use.
- `wx session list --json` and `wx session show NAME`: what's running and its state (item 8).
- `wx agent usage --json [--refresh]`: per agent and account, the plan, a meter per limit (`label`, `percent`, `resets_at`), or a balance, with `fetched_at`, `stale` and whether the source is documented. Records are kept in `~/.local/state/wixzel/usage/`. `wx agent usage auto ID on|off` is the per-agent switch.
- `wx crash status --json`, `wx crash on|off`, and the notification's hints `x-wixzel-crash-pid` and `x-wixzel-crash-name` for Ask (`wx crash help PID`) and Mute (`wx crash mute NAME`).
- `wx timeline --json` for Activity, and `wx context --json` and `wx context walls --json` for Context.

**Built (2026-11-28; CI builds it, none of it run yet, not tried on the Pi).** Each was checked only by rendering its `.slint` file in slint-viewer.
- **Picker:** `wx-shell pick-agent`, opened by `wx agent start` (Super+A) when there's no default. One click makes the agent the default and opens it.
- **Agents popover:** a click on the Ask pill opens Ask until an agent has run today, then this popover. It has running sessions (waiting first) with Open, Stop and Undo, limits with the account switch, and links to Settings.
  - The dock's pill shows an amber count of sessions waiting on you.
- **Crash help:** the clock's panel draws a notification's buttons. Ask runs `wx crash help PID` and Mute runs `wx crash mute NAME`. Other apps' buttons go back to them as the standard ActionInvoked signal.
- **Home:** the default agent pinned first, and "Get more", hidden while `wx get list` is empty, as it is now.
- **Files:** "Open in *the default agent*" (Super A) heads a folder's menu and an open folder's background menu.
- **Setup:** "Where should Wixzel think?" is step 5 of 8. Keys go to `~/.config/wixzel/keys/<id>` (folder 0700, file 0600, owned by the user), where the model service reads them. Setup's record holds the choice, never the keys.
  - **Cloud or Both picks a model (2026-11-29):** setup's background model job, as the user, first runs `wx model cloud use ACCOUNT` for the first account given a key (Claude, OpenAI, Gemini, OpenRouter, in that order), which puts the ask bar and voice on its small model, then `wx model offline on` (Both) or `off` (Cloud); after that, for On this device or Both, it downloads the local model. One job, so the two never write `models.json` at once. Offline or with a key the account refuses, the cloud step is noted in `~/.cache/wixzel/agent-install.log` and the jobs stay on this device and Agents' drop-downs can choose one. Not built or tried on the Pi.
- **Settings:**
  - **AI Models and Agents (Aqeel, 2026-11-29; previews in `docs/previews/agents/09-ai-models.slint`).** "Where models run" confused, so models get their own page:
    - **AI Models** (after Agents in the sidebar, `wx-settings models`) holds every model Wixzel can use:
      - **Cloud:** a row per account (Claude, OpenAI, Gemini, OpenRouter) with the cloud icon. With a key: Connected and how many chat models it offers, or Key refused, or Couldn't check (offline), read from the account's own list; Replace key and Remove. Without: Add key, a password field in the row. Keys go to `wx model key ACCOUNT` on standard input (folder 0700, file 0600, never through a symlink); `wx model key ACCOUNT --remove` deletes one, and a job using that account goes back to the model on this device.
      - **On this device:** each installed model with its size and the jobs that use it, and Remove (`wx model remove NAME`: the file in `~/.local/share/wixzel/models` and its entry; a job using it goes back to the default, and the default moves to another installed model or none). A download shows its progress, and Cancel (`wx model cancel NAME`, 2026-11-29) stops it: the download sees `NAME.cancel` beside its lock within a fifth of a second, stops curl and deletes the `.part` file; a failed one's row is cleared the same way.
      - **Get a model for this device:** the catalogue's models, the newest from Hugging Face, and your own.
    - **Agents** keeps the default agent, the folder, Limits, Installed and When an app crashes, and gets **Models for each job**: a drop-down per job listing every model from AI Models, grouped (On this device, then each account with a key, its small model first; Claude's by their display names), with "Manage in AI Models" at the end.
      - **Ask bar** (`orchestrator`) and **Voice** (`voice`). **Terminal help** is shown as Not available yet: there is no such feature to give a model to.
      - **When the cloud can't be reached:** a switch, shown while a job uses a cloud model: on, those jobs use the default model on this device instead; off, they don't answer offline.
      - `wx model job ask|voice local:NAME|cloud:ACCOUNT/MODEL` writes the job's entry: on this device `{"local": true, "route": "local", "model": NAME}`; in the cloud `{"local": OFFLINE, "route": "auto", "cloud": [ACCOUNT], "model": MODEL}`, the model added to that account's backend. `wx model offline on|off` sets OFFLINE on every cloud job. An agent entry's own `model` may now be a local model too (m2-model-service.md).
      - Voice may use a cloud model (Aqeel's choice): what you say then leaves the device.
      - Adding or choosing a model still gives the ask bar and voice access to this device's model when they had none (`{"local": true, "route": "local"}` for voice, m3-voice.md).
    - `wx model list --json` gives `jobs` (each job's kind, account and model), `offline`, `keys`, `keys_added` (when each was saved) and each installed model's `size`; `wx model cloud ACCOUNT --json` gives `[{"id", "name"}]`.
    - **Setup:** Cloud or Both runs `wx model cloud use ACCOUNT` (both jobs on that account's small model) and `wx model offline on` for Both, `off` for Cloud, before the local download (Setup, above).
    - Prices aren't filled in, so cloud spend shows as nothing; there's no cap (Aqeel).
    - **Built 2026-11-29 (CI builds it); not tried with a real key or on the Pi.** Replaces the Where models run row of earlier the same day (its On this device / Cloud / Both switch and the Cloud model picker).
  - Activity: each agent's day, with Undo.
    - **Built 2026-11-29 (CI builds it; not tried on the Pi):**
      - **Sites reached:** one row per agent, "Reached crates.io and github.com" with the globe, and "reached N sites" in its note. The egress filter tells `capd` each host a task first reached (`net.reached`, host names only, once each, at most 64 a task; m3-timeline.md §10), so it's in the audit log and `wx timeline`.
      - **Open** on a row waiting on you: `wx session show NAME` brings that agent's session window forward, or opens one on it (`wx session open NAME` in the Terminal). The session is the agent's running one, in the same project first; with none running there's no Open. The row reads "PROJECT · waiting since HH:MM".
      - **Undo toast:** Undo acts at once and the toast says what it did ("Put back main.rs"); its Undo runs `wx undo KEPT`, the copy `capd` kept of what the undo replaced (`wx undo ID --json` gives it). Putting back a deleted file keeps nothing, so that toast has no Undo.
      - **Today and Yesterday are your days:** `wx timeline --day D --offset SECONDS` (the window's UTC offset when it opened).
  - Context: facts by project and about you, with guesses and web facts marked; Correct, Add, and walls.
    - **Delete** acts at once and shows the toast, `Deleted "…"` with Undo, which runs `wx context restore ID` (`capd` keeps a deleted fact in memory for 10 minutes, never on disk; m3-context.md). Built 2026-11-29 (CI builds it; not tried on the Pi).

**Gaps:**
- **Not drawn yet:**
  - Setup has no cloud sign-in (only a key) and no "already here" model line, since none ships.
  - Get more shows "Getting it…" with no percent.
- Activity's waiting rows come from requests through `capd`; a session the dock calls waiting because it went quiet has no row of its own.
- Sites reached counts only hosts reached through the egress filter after this change; the filter's refusals and repeats still aren't in the timeline.

## Our own, not someone else's

Aqeel, 2026-11-28: **Wixzel builds its own agent system.** Third-party agent managers (T3 Code, Herdr and the like) aren't preinstalled or offered; what's good in them is built into Wixzel instead (item 8's live status and sessions that outlast their window; item 9's shared knowledge).

## Order of work

1. Part 1, M1 and M2 (the catalogue, installs, default agent, Super+A): no new screens beyond the picker, which reuses setup's agent cards.
2. Previews for M3 and M4 (the Agents popover, Settings > AI & agents), approved, then built.
3. M5, M6, M7 and the screen-text key.
4. Part 2, item 1 (local model and the "Your AI" step, preview first), then 2 and 3, then 4 to 9 (9 with 4, since both are what agents get through os-mcp).

Part 1 needs the round-2 fixes (m4-pi-issues.md) in the image first, so each step is tried on the Pi with the desktop working.

## Open questions for Aqeel

None right now (hotkey, catalogue and local model settled 2026-11-28).
