# Where things are kept

## Your photos

Graft never writes to them, moves them or renames them.

## Your edits

Each edited photo gets a small file next to it, with `.graft` added to its name:

```
R0000462.DNG
R0000462.DNG.graft
```

It appears with your first change. Move or back up the two together and the edit stays with the
photo. Delete the `.graft` file while Graft is closed, and the photo is back to unedited.

It is plain JSON, so you can read it, or keep it under version control.

## Everything else

The library (which photos, groups, stars and flags), your presets, the settings and the
thumbnails are in Graft's app data:

| | Folder |
|---|---|
| Windows | `%APPDATA%\Graft` |
| macOS | `~/Library/Application Support/Graft` |
| Linux | `~/.local/share/Graft` |

On Windows, paste that into Explorer's address bar to open it.

| File | Holds |
|---|---|
| `catalog.sqlite` | the library |
| `presets` | your presets, one file each |
| `thumbnails` | small pictures for the panels; safe to delete |
| `settings.json`, `export.json` | settings |
| `crash.log` | crashes, if there were any |

To move Graft to another computer, copy that folder. Photos have to be at the same paths there.

**To try Graft without touching your library,** start it from a terminal with `--ephemeral`.
Nothing is remembered and no edits are saved.
