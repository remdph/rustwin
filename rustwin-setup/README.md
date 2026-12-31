# RustWin Setup

The installer: it puts RustWin in its place, starts it and closes. It only shows a progress bar. It does not ask for administrator rights, because everything stays in the user's folder.

It works in two ways. [`rustwin-launcher`](../rustwin-launcher/) and the updates of RustWin download what changes and open it with `--from`. And `RustWin-<version>-setup.exe` is the same program with everything inside, to install without a connection. Versions up to 0.4.0 also update with that one.

| File | What it does |
| --- | --- |
| `install.rs` | Copies, registers, starts and uninstalls |
| `payload.rs` | The programs inside the complete installer |
| `release.rs` | Prepares a version to be published |

The logo, the bar and the message if something fails are in `rustwin-core/src/progress.rs`, because the launcher shows the same.

## Preparing a version

From the repository root:

```powershell
.\installer.ps1         # for testing, in dist\dev
.\installer.ps1 -Public # for a release, in dist\public\<version>
```

| File | What it is |
| --- | --- |
| `RustWinSetup.exe` | The launcher. Always the same file |
| `rustwin.json` | The files of this version, with the size and SHA-256 of each, and where they are in the pack |
| `RustWin-<version>.pack` | The programs, compressed together and one by one. Whoever downloads takes the stretches that are the least |
| `RustWin-<version>-setup.exe` | The complete installer |

The version is `release` in `Cargo.toml`. It is not compiled into the programs: they read it from the `rustwin.json` next to them. So a program whose code does not change comes out the same in the next version, except for its date and what joins it to its symbols. `release.rs` looks at the rest, and when it has already been published it takes that copy from `dist\store`, byte by byte. The version in the properties of a file is the one in which it last changed.

A change in `rustwin-core` reaches the programs that use that part of it, which may be two or almost all.

## What it leaves on the computer

| What | Where |
| --- | --- |
| Programs | `%LOCALAPPDATA%\Programs\RustWin` |
| Entry in installed apps | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustWin` |
| Shortcut | Start menu > RustWin |

If shortcuts in administrator programs were allowed, there is also a copy of `rustwin-keys.exe` in `Program Files\RustWin` and a scheduled task. On uninstall, Windows asks for permission to remove them.

Starting with Windows (your user's `Shell` value) and the default file explorer are turned on by RustWin when it opens, according to its configuration. Uninstalling removes them.

- **Updating** replaces the files that are different. RustWin can be open: the new version takes over from the old one, and if something fails while copying, the previous one stays.
- **Uninstalling** gives the desktop back to Windows and deletes the programs and what was registered. Configuration and themes (`%LOCALAPPDATA%\RustWin`) are kept.

## Options

| Option | Effect |
| --- | --- |
| `--folder <folder>` | Installs somewhere else |
| `--no-start` | Does not start RustWin when done |
| `--quiet` | Shows nothing: whoever opened it does. It ends with 1 if something failed |
| `--uninstall` | Uninstalls. This is what Windows runs |
| `--from <folder>` | Takes what is new from a folder with its `rustwin.json`, and not from inside |
| `--at <0 to 1>` | Where the bar begins |
| `--gather`, `--publish`, `--mark` | What `installer.ps1` and `update.ps1` use to prepare a version |

`rustwin-ffmpeg.exe` and `rustwin-pdfium.dll` are not part of RustWin: each comes with its license, `rustwin-ffmpeg-license.txt` and `rustwin-pdfium-license.txt`, which are also installed. Do not remove a program without removing its license, or the other way round. The license of RustWin (`rustwin-desktop-license.txt`) and the notices of its libraries (`rustwin-libraries-license.txt`, gathered by `licenses.ps1`) go with them.

The installer refuses to package a program that needs a DLL that does not come with Windows: it would start on this computer, but not on others.

In the complete installer the programs are a resource, and are not appended to the end of the file.
