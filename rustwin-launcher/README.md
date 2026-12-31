# RustWin Launcher

What people download to have RustWin: `RustWinSetup.exe`. It is about a megabyte, shows a bar, brings the last version from the releases on GitHub and opens the installer of that version, which does the rest.

**It is published once, and every release carries the very same file.** Windows learns to trust a program file by file, so one that never changes gathers that trust, while a new installer in each version would always start from nothing.

For that reason it knows as little as possible:

1. It reads `rustwin.json` from the last release: the files there are, with the SHA-256 of each.
2. It compares them with those already installed, and brings only the ones that are missing or different. If the connection breaks, it goes on from where it was.
3. It checks each file. One that is not byte by byte the one in the list is not used.
4. It opens `rustwin-setup.exe`, the new one or the one that was there if it has not changed, with everything it was told itself:

| It passes | Meaning |
| --- | --- |
| `--from <folder>` | Where the files are, with their `rustwin.json` |
| `--at <0 to 1>` | How much of the bar is done |

These two and the format of `rustwin.json` cannot change without a new launcher. Anything else can: how RustWin is installed is in [`rustwin-setup`](../rustwin-setup/), which comes in every version.

`published.sha256` has the hash of the file that was published. From then on `installer.ps1` accepts no other. It is in `dist\launcher`, and in any release.
