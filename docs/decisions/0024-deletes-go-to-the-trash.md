# 0024. Agents' and the ask bar's deletes go to the Trash

- **Status:** Accepted (Aqeel, 2026-11-30: "expand the tools first (folder delete to trash and the gaps above)")
- **Date:** 2026-11-30
- **Amends:** [m2-guardrails.md §3](../milestones/m2-guardrails.md) (snapshots stay for files a call overwrites or deletes outright; a folder is never deleted outright)

## Context
"Delete the best folder from the desktop" couldn't be done (R2.49): `fs.delete` deletes one file, after `capd` keeps a copy for `wx undo`. Copying a whole folder first would be slow and could fill the disk, so folders were left out. Meanwhile the Files app and the desktop already move things to the Trash (the freedesktop.org Trash spec, `~/.local/share/Trash`), and people know how to get things back from there.

## Decision
A new capability, **`fs.trash`**, moves one file or folder (or a symlink, itself, never what it points to) from one of the user's folders, or one folder inside it, to the Trash, the way the Files app does: a `.trashinfo` claimed first in `info/`, then a rename into `files/` that never replaces anything. It's put back from the Trash in Files, like anything else there.

- **A new resource kind, `trash`** (write, no input): `capd` opens the user's home Trash, creating it and its `files` and `info` folders (0700) if they're missing, never through a symlink, and passes it to the provider as the handle `trash`. The provider gets the location as before. It never gets a path it could open: it renames between the two handles.
- **The trash entry needs the real path** (`Path=` in the `.trashinfo`), which the provider can't learn from a handle. `capd` sends each directory handle's real path alongside the handles (`paths`), for that only.
- **Same drive only.** A rename can't cross drives; if the location is on another drive than the home, the call fails and says so. Nothing is copied.
- **The deletion date** is written in UTC: the provider's sandbox has no time zone. Files shows it a few hours off in other zones until that's passed in too.
- The ask bar's policy grants `fs.trash` like `fs.delete`. `fs.delete` stays for single files (with its snapshot); its description points at `fs.trash` for folders.

**Emptying the Trash** isn't an agent capability: it destroys for good, and only the user does it, in Files.

## Consequences
- Folder deletes work, are instant, and can be undone by the user from a place they already know. No snapshot space is used.
- A trashed item is outside the user's folders that agents are granted, so an agent can't reach it again through `fs.*`.
- A policy written before this (an existing install) doesn't grant `fs.trash`; a new image or a reset policy does.
- `capd` now creates a folder in the user's home on a provider's behalf, only this one, at a fixed path.
