# M4: Wixzel Store (v0)

The Store app, `wx-store`, built from the design Aqeel approved on
2026-11-29 (`docs/previews/agents/11-store.slint`: Discover, an app's page,
installing, Installed) and its icon (`ui/icons/apps/store.svg`, the white bag
with the Wixzel mark, option C). Before it, Flatpak and Flathub were on every
image but there was nothing to open (Aqeel, 2026-11-29: "i cant see the app
store").

v0 is a Wixzel window over **Flathub**. The full store of architecture §4.13
(agents, MCP servers, models and providers, a Wixzel remote) comes later; this
UI is built so a second catalogue can be added without changing it.

## What it is

- A normal window with its own frame (Frost, ADR-0016), drawn in software on
  the shell's Slint backend (`wx-platform`), like Settings. One window:
  opening it again brings that one forward.
- Opened from Home, the dock or the ask bar through its `.desktop` entry
  (`wixzel-store.desktop`, category `PackageManager`, which the shell draws
  with the Store's own icon), or as `wx-store [APP-ID]` to open an app's page.

## Where the data comes from

| What | From |
|---|---|
| Featured | Flathub's app of the day (`/api/v2/app-picks/app-of-the-day/DATE`) |
| Popular, New and updated | `/api/v2/collection/popular` and `/collection/recently-updated` |
| A category | `/api/v2/collection/category/NAME` (Work: office, Create: graphics, Develop: development, Play: game, Internet: network, Music and video: audiovideo, Learn: education, Tools: utility) |
| Search | `POST /api/v2/search` |
| An app's page | `/api/v2/appstream/ID` (name, maker, description, screenshots, version, license) and `/api/v2/summary/ID` (size, permissions) |
| Verified | the `verification_verified` field of the listings, or `/api/v2/verification/ID/status` |
| Icons and screenshots | Flathub's media server (`dl.flathub.org/media`), cached in `~/.cache/wixzel/store` |
| Installed, updates | `flatpak list --app` and `flatpak remote-ls --updates --app` |

Requests go over HTTPS with `ureq` (rustls), the same client as the model
service. Nothing about the user is sent: no account, no ID, the default
user agent.

## What it does

- **Get** installs with `flatpak install --user -y flathub ID`.
  Installs are per user (Aqeel, 2026-11-29, "no unnecessary friction"): no
  password and no polkit prompt. The Store adds the Flathub remote for the
  user first if it isn't there (`flatpak remote-add --user --if-not-exists`).
  The system-wide remote that `wixzel-flathub.service` adds stays for the
  terminal and agents.
- While installing, the button becomes the progress: the percentage flatpak
  prints for the part it is fetching, and "Installing 2 of 3" when there is
  more than one part (a runtime, its translations, the app). Not
  `--noninteractive`: that is flatpak's quiet mode, which prints no
  percentages (R2.32). `-y` answers its questions, and flatpak answers any
  it still has with "no" itself, because stdin isn't a terminal. × stops it (the install is killed; flatpak leaves
  nothing half-installed).
- **Open** starts the app with `flatpak run ID`, through the shell like any
  app.
- **Update** and **Update all**: `flatpak update --user -y [ID]`,
  for the installation each app is in (system-wide apps update with
  `--system`, which may ask for a password; the image's own apps aren't
  Flatpaks).
- **Remove** has no confirm step: it uninstalls at once and shows a toast
  with Undo, which installs it again.
- **It can use** lists an app's Flatpak permissions in plain words: folders
  (home, Downloads, Pictures, Music, Videos, Documents, the whole disk), the
  internet, the microphone and camera (`devices`), Bluetooth. Nothing else
  is shown; nothing is enforced here, Flatpak does that.

## Offline and errors

- With no network, Discover says so in one line and shows what's installed;
  it tries again when the window is focused.
- A failed install says what flatpak said, in one line on the app's page.

## Not done yet

- A Wixzel catalogue and remote (agents, MCP servers, models): later.
- Asking again when an update wants more permissions (§4.13): not yet; updates
  apply what Flathub ships.
- Ratings and reviews: Flathub has none.
- Installing an app from Ask or by an agent goes through `flatpak` as before,
  not the Store.
- Background updates: updates run when you press Update.
