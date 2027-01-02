# Changelog

What changes in each version of RustWin. The newest one is first.

## 0.11.1 — 2027-01-02

- **The last games you played are in the game bar**, to go back to one or to open it as its store does: Steam, Epic, Riot, Xbox or on its own. With the mouse over one, its cross takes it out of the list. It is a card like the others, which you can move or put away. The list stays in your computer.
- **The Xbox button works with controllers by Bluetooth.** With some of them Windows did not tell that it was pressed.
- **The Xbox button of a controller always opens the game bar**, also without a game in front, and then with the last game ready to be opened with A. Before, without a game, it offered to go to the Windows desktop for the Xbox application. It does it again if you turn off *The Xbox button of a controller opens it* in *Settings → Games*.
- **All of the game bar can be used with a controller.** The cross or the left stick go through it, A chooses and B closes it. New: `LB` and `RB` go from one card to another, X takes a game out of the list, and there is always something chosen when it is opened with the Xbox button.
- **The capture button of a controller** takes a picture of the game, and held for half a second it records, or stops. It depends on Windows telling it, and with the controller of Xbox that we tried by Bluetooth it is not heard yet.

## 0.11.0 — 2027-01-02

- **A game bar of its own**, with `Win+G` in any keyboard, `Cmd+G` and `Cmd+Esc` with the shortcuts of macOS, and the Xbox button of a controller. The one of Windows does not work without Explorer. It opens over the game with four cards that you can move, put away and go through with the keyboard or the controller:
  - **Mode:** Normal, Performance and Ultra Gaming, without leaving the game.
  - **Performance:** frames per second, with their average and the lowest, processor, graphics card, memory and temperatures. They can stay over the game while you play, wherever you leave them. Nothing goes into the game, and no permission is needed.
  - **Captures:** a picture (`Win+Alt+PrtScn`), a video (`Win+Alt+R`) or the last seconds (`Win+Alt+G`), with only the sound of the game if you want. Each game has its own folder, and the recording waits while you are in another program. The bar is not in them, but it is in the captures that you take with another program.
  - **Sound:** what is playing, the volume of each application and where the sound goes, as in the sound panel.
- **The performance modes ask for the permission of an administrator once more**, also if you had already given it: the part that carries them out is new.
- **With the shortcuts of macOS, `Cmd+G` opens the game bar**, and no longer finds the next one in applications. *Settings → Keyboard shortcuts* changes it.
- **In tiling mode, a group is now `Win+Shift+G`**, and taking a window out of it `Win+Ctrl+G`. The other ones are for the game bar. With the shortcuts of macOS nothing changes.

## 0.10.5 — 2027-01-02

- **In stage mode, the windows at the side come over a maximized one**, which keeps its size. A fine light line at their edge tells them from what is behind. Before, it shrank to make room for them, and stretched again when they left. If you liked it better so, turn off *They come back over the windows, without shrinking them* in *Settings → Desktops and windows*, or in the menu of the stage mode icon in the status bar.

## 0.10.4 — 2027-01-01

- **The dialog of `Alt+Tab` and `Cmd+Tab` does not flash any more.** If you let go just when it appears, it stays for a third of a second, while the other window is there already and the mouse goes through it. `Esc` cancels the change also before the dialog is seen.

## 0.10.3 — 2027-01-01

- **Press the mouse wheel on a window at the side to close it** in stage mode, without bringing it first. In a set of several, the one under the pointer closes. If its program asks something before, such as whether to save, the window comes to the middle with the question.
- **`Cmd` on its own does not open the applications any more** with the shortcuts of macOS. It happened now and then with an Apple keyboard, where it is the Windows key: Windows hears it a moment before RustWin changes it, and always with a game or a program of administrator in front. `Option+Cmd` still opens them.
- **Programs that are slow to start stay in front.** Some take the front before they can be seen, as Task Manager does, and lost it since 0.10.1. Now they have it again as soon as they are seen, unless you have gone to another window.
- **Scrolling in another screen does not move the game.** With a game filling one monitor and a conversation in the other, the wheel moved both: games read the mouse on their own for as long as they are in front. Now the window that is scrolled takes the front, and the game has it again as soon as the mouse is back, unless you have clicked or written in the other one. Only the first step of the wheel still reaches the game. Games that run as administrator need the permission of the Monitor.
- **A link takes you to the browser**, wherever its window is: in another desktop, or at the side in stage mode. It also goes for any program that comes to the front while it is busy. Windows says it before the program has attended it, and RustWin looked too soon and saw the window of before.
- **A click on a notification takes you to the window of its program**, be it at the side in stage mode, in another desktop, kept apart or minimized. Before, the program was only opened again, and many of them did nothing if their window was already there. It is the same for those in the panel of the clock, and for the programs that tell things through their icon.

## 0.10.2 — 2027-01-01

- **Windows does not add its own animations any more** when a window opens, closes, is minimized or comes back: with those of RustWin, both were seen at once. They come back with Explorer, as you had them, and the ones that programs have inside their windows stay.

## 0.10.1 — 2027-01-01

- **The windows at the side do not blink any more in stage mode**, nor the Dock, when a program fills the screen for a moment, as the one of WSL does each time that it starts. They only step aside for what is really seen, and when it has been there for half a second. Hidden windows do not count, nor transparent ones, such as those that draw over a game.
- **A window that is not seen does not keep the keyboard.** Some programs put in front one that is hidden, and what was written went nowhere until the next click. Now it goes back at once to the window that had it. This came with 0.10.0, which lets programs come to the front.
- When the program of a window ends suddenly, the others take its place at once, in tiling mode and in stage mode. Before, its gap stayed until something else happened.
- Files, Notes and Terminal do not show the buttons to minimize and maximize in tiling mode, as the other windows, and get them back when they leave it.
- **The multimedia keys of the keyboard work**: play or pause, stop, next and previous go to what is heard, be it a page of a browser, Spotify or any other program that tells Windows what it plays. Explorer is who does it in Windows, and nobody did it without it.
- **The sound panel shows what is playing**: its cover, its title and who it is by, with the buttons to go back, pause and go on, and a line to go to another moment. With the panel open, the space bar pauses, the left and right arrows change song, and the other two the volume.
- In the sound panel, each device is above its volume, in the output and in the input.
- The row of desktops at the top of the screen has the button to close each one, as in the overview. Its windows go to the one beside. Pressing the mouse wheel on a desktop closes it too, in both places.
- That row only comes where the status bar is empty. It also came over its icons with the mouse at the very edge of the screen, and there the icons did not answer to a click: now they do.
- The calendar only changes month with its buttons, or the keys. The mouse wheel does not turn its pages any more, and neither does dragging them: the wheel moves the panel, as anywhere else in it.

## 0.10.0 — 2027-01-01

- **Tiling mode.** Windows share the screen on their own and none covers another, as in Hyprland and Omarchy, with the movement of the rest of RustWin. Each desktop can be in tiles, on a tape of columns that moves to where you are, or with free windows. There are groups of windows in one tile, windows kept apart that are called with a key, small ones that go with you to every desktop, and ten desktops with their numbers. The window under the mouse is the one in use, and dividing lines move with the keys or the mouse. It is turned on with the menu of its icon in the status bar, or in *Settings → Desktops and windows*, and takes the place of stage mode.
- Its keys go with `Win`, and with `Control+Option` on a keyboard with the shortcuts of macOS. All of them can be changed.
- Windows in a tile do not have the buttons to minimize and maximize. They get them back, with the place and the size that they had, when the mode is turned off.
- When it is turned on with more than four windows in a desktop, the last four used stay and the rest go to the next ones, which are made if they are not there. They come back when it is turned off.
- **Take a window to another desktop from the top of the screen.** Drag it there and the row of desktops comes down: over one of them its windows make room, and that is where it goes when you let it go. Over the **+**, here and in the overview, a new desktop comes, which only stays if you let go of the window in it. It comes at once in tiling mode and in stage mode; with free windows, after holding it there for a moment, because the top is also for filling the screen.
- In stage mode, dragging a window to an edge does not offer a part of the screen any more: it goes to another desktop, or to the side. The keys still do it.
- The same row comes with the mouse alone, at the very top of the screen where the status bar has nothing: a click goes to a desktop, and the row stays there until the mouse goes down. It can be turned off in *Settings → Desktops and windows*.
- A window held at the side of the screen goes to the next desktop sooner, in every mode, and to a new one after the last. In stage mode the left side is still for the windows that wait there: to go to the desktop before, stay at the very edge for a second.
- In the overview, the windows of each small desktop are seen taking their new place when one comes or goes.
- **Windows that ask for the front get it.** When a program wants one of its windows in front, such as a game that has found a match, RustWin goes to it, be it in another desktop or waiting at the side. Nothing takes you out of a game or a video in full screen, and a window that only blinks does not either.
- There can be ten desktops, one more than before.

## 0.9.51 — 2027-01-01

- **Record what goes wrong with a mode.** In Monitor → Tuning, `Record` takes two and a half minutes to write a file with everything that *Performance* or *Ultra Gaming* does: which programs sleep, go first or slower, which services stop, the power plan and the graphics card, and how long the mouse and the keys wait at each moment. Meanwhile it takes the parts of the mode away one by one, to see which one it is. The file stays on the desktop and is not sent to anybody. It does not have the keys that are pressed, titles of windows or names of files.
- **Turning off a service could leave other programs without opening.** Some cleaners put programs to sleep in such a way that they only open through their own service. Startup says which ones they are before turning it off, and shows what opens instead of a program also when it is only for one folder.
- The parts of Epic Games that go on in the background were treated as games, and went before the rest in *Performance* and *Ultra Gaming*.

## 0.9.5 — 2026-12-31

- **The translucency of Windows 11 could be missing** on a computer that goes straight into RustWin when it starts. The status bar, the dock, the menus and the windows of other programs were plain grey until Explorer was opened once, because it is Explorer that lets the compositor of Windows do it. RustWin does it now, before it opens its own windows.
- It follows the same settings as Explorer: not with the transparency effects of Windows off, in high contrast, or while Windows saves energy. When that ends, the bar and the dock get it back.

## 0.9.4 — 2026-12-31

- **Ultra Gaming could make the mouse or the keys slow.** Some programs listen to them, such as those that come with a mouse, and Windows waits a third of a second for one that sleeps, with each movement. RustWin knew the best known ones by their name. Now it notices on its own: it wakes them up at once, finds out which one it is among all that sleep, and never puts it to sleep again.
- In *Performance* and *Ultra Gaming* the game goes before the rest, but no longer before what moves the pointer.

## 0.9.3 — 2026-12-31

- **Drag applications from the launcher to the dock.** The icon follows the pointer, the dock opens a gap where it would go, and when it is let go it flies to its place. Let go anywhere else, or with `Esc`, it goes back to where it was. One that is already in the dock moves to the new place. It also works with the results of a search.
- The dock gets wider and narrower little by little, also when an application opens or closes.
- **Clipboard:** `Clear` is a button that can be seen as one, and it stays in sight when the list moves.
- A shortcut kept in the dock from the menu of the launcher could be forgotten when RustWin started again.
- A program dropped on the dock that was already there, more to the left, went one place too far.

## 0.9.2 — 2026-12-31

- **Clipboard history:** a new icon in the bar shows the last thing that was copied and twenty more before it — text, pictures and files — and a click puts one back, with its format. It is only in memory, and what a program marks as private, as password managers do, is left out. *Settings → Status bar* turns it off.
- **Corners of the windows:** round, slightly round or square, for the windows of every program. In *Settings → Files and windows*, on Windows 11: Windows 10 only has square ones.
- **Volume and brightness** say their percentage while they change.
- **Shortcuts of macOS:** `Cmd` on its own does nothing, as on a Mac. The applications open with `Option` and `Cmd` pressed together and released, unless it is turned off in *Settings → Keyboard*. With the shortcuts of Windows, the Windows key opens them as always.
- **Shortcuts of macOS:** `Cmd+Shift+Left` and `Cmd+Shift+Right` select up to the beginning or the end of the line, as on a Mac. They went to another desktop, which is still in `Control` with the arrows and `Cmd+1` to `6`, and can be chosen again in *Settings → Shortcuts*.
- **`Alt+Tab` and `Cmd+Tab` as on a Mac:** a tap goes straight to the last application, and there is no dialog at all. It comes only if the key is held, at once, and stays until it is released.
- **Stage mode:** the windows can be used while they are still moving: a click, the wheel and the keyboard reach the one that comes, instead of waiting for the animation to end.
- **Stage mode:** minimizing a window, with its button or in any other way, takes it to the side with the others, with its last picture. It comes back from there with a click, the Dock or `Alt+Tab`, and is not seen in its place before the rest moves.

### Fixed

- **Stage mode, `Alt+Tab` and `Cmd+Tab`:** going to another window while the last change was still moving did nothing until it ended. Now it cuts it at any moment, from the first instant to the last: everything turns around from where it is, without stopping, or goes on to a third window. The same with a window of another desktop.
- **Files, This PC:** it was always seen as tiles, whatever was chosen. Now it can be a list, with the free space of each drive, or icons of any size, and so can the start page and what is found. Each of them remembers its own, and *Tiles* is in the *View* menu for every folder.
- **Mobile hotspot:** turning it on froze the bar and the panel until Windows was done.
- **Shortcuts of macOS with the right Shift** were taken as if it was not held: `Cmd+Shift+4` went to the fourth desktop instead of capturing a part of the screen.
- **Shortcuts of macOS** could become those of Windows: when the computer is very busy, Windows gives a key to the programs without waiting for RustWin, and `Cmd+C` arrived as something else, or `Cmd` stayed held. It notices now, and that same press already works.
- **Windows 10:** a window that was minimized stayed on the desktop as a small title at the bottom, with RustWin as the desktop.
- `Hide others` and hiding an application in `Alt+Tab` also minimized what was waiting at the side or in another space.

## 0.9.1 — 2026-12-31

### Fixed

- **Programs that were turned off opened anyway when the session began,** with RustWin as the desktop: those of the registry that the Task Manager, Settings or *Monitor → Startup* show as off. Their icons were in the bar without anybody having asked for them.
- **Shutting down and restarting:** Windows said that RustWin was preventing it. It never does any more, and what a performance mode had asleep wakes up first, so that it does not either.
- **The icons of the bar** go when their program closes or sleeps, in any mode and whoever put it to sleep, and come back when it wakes up. So do those of programs that are off at the start and that something opened with the session all the same, until they are used.
- **Monitor asks for its permission once more,** the last time: from now on that part of it is renewed on its own with each version, if it has the same signature.
- **Monitor, Tuning:** a service that says that it could not stop, and stops all the same, comes back with the others when the mode ends.
- **Ultra Gaming, `Alt+Tab` and stage mode:** a window whose program was asleep did not come. Now the desktop wakes it up first. Closing or minimising it from the Dock works too. What a program runs inside goes with it, and what the Terminal, the Store, a recording or an assistant of RustWin is running never sleeps. The desktop and its keys have as much right to the processor as the game. While there is no game, whatever is on the screen works, and with one, a window wakes up when the mouse is over it.
- **Stage mode and the overview:** the icons of the sets at the side went and came all at once. Now they go with their windows to the overview while they fade, and come back in the same way. On the way back no set blinks when it arrives, nor changes the order of its windows.
- **Monitor, Startup:** a service that defends itself, as those of some antivirus and private networks do, says so and where to turn it off, instead of *The parameter is incorrect*.

## 0.9.0 — 2026-12-31

### Added

- **How loud it is, and how bright,** is shown while it changes: with the keys, or with the wheel over the icon of the bar. It comes down from the bar at the top right, follows each press, and goes on its own. With the mouse over it, it stays, and the level can be dragged. That of the brightness is only for screens that let programs change it, such as those of portable computers.
- **Mobile hotspot,** in the network panel: it shares the connection of the computer over Wi-Fi, and shows its name, its password and how many devices use it. Both can be changed there.
- **The menu of the logo** has the resource monitor.
- **The brightness keys** also change the screen of a portable computer when they are used with the shortcuts of macOS.
- **Monitor, Tuning:** three modes for the whole computer. *Normal* leaves it to Windows; *Performance* gives all the power to what is in use and slows down what only waits in the background; *Ultra Gaming* puts the game and the voice chat first and, while there is a game, puts the rest to sleep and takes its memory back. Whatever is used wakes up at once, and everything does when the game closes. Each mode can be changed: which applications go first, run, go slowly or sleep, which services stop, the power plan, and the maximum performance of an NVIDIA or AMD card.
- **Monitor, Startup:** everything that starts with Windows, with a tab for each way: programs, Store apps, scheduled tasks, services, drivers and the corners inside Windows. Each one can be turned off and on again. What Windows needs to start has a lock.
- **Monitor asks for the permission of an administrator once.** With it, a part of it runs from the start of the session: it carries out the modes, and ends any program without asking again. It only does what is in those two pages, and nothing that it is told to run.

### Changed

- **Stage mode is on in new installations.** Nothing changes for who already had RustWin.

### Fixed

- **Notes, the buttons at the top** did nothing: the click was taken as one on the title of the window. That was all of them, from the list of folders to the menu of the note.

## 0.8.0 — 2026-12-31

### Changed

- **The project is called RustWin.** Everything has the new name: the programs, the folder where they are, the one where the settings are, the site and this repository. What is below was published before, with the name of then, and those downloads are not in here.
- **The terms of use** are shown once more, because they say the new name and that the country a report comes from is counted.

## 0.7.0 — 2026-12-31

### Added

- **RustWin speaks eleven languages:** English, Spanish, French, Italian, German, Portuguese, Japanese, Chinese (simplified and traditional), Korean and Russian. It takes that of Windows, and *Settings → System → Language of RustWin* changes every application at once. Dates, amounts and the search in Settings follow it too. [How to correct a translation](docs/languages.md).
- **Writing in Japanese, Chinese or Korean:** the characters to choose from appear next to the text cursor.
- **Terms of use,** the first time that RustWin starts. Until they are accepted nothing changes, and Windows keeps its own desktop.
- **Reports of failures can be sent.** A box next to the terms of use decides it: with it, a report leaves on its own when a program fails; without it, RustWin asks each time, and shows all of it first. They serve only to diagnose the failure, and they are deleted within 90 days. *Settings → System* changes it. [What they say](https://rustwin.dev/privacy).
- **A site of its own:** [rustwin.dev](https://rustwin.dev).

### Changed

- **Stage mode, closing what is in the middle** goes back to what you were using before, instead of leaving the desktop there.
- **Settings** gives each label all the room there is, instead of cutting it short.

### Fixed

- **Stage mode took a whole processor all the time,** since 0.6.3, and many times nothing that had to happen later did: windows that open did not join the sets, the miniatures stayed over a maximized window, or did not come when the mouse reached the edge.
- **Windows 10, maximized windows** take the room there is for them when it changes. Those that were open when RustWin began stayed under the bar, with a gap below, and one that had the whole screen was taken for a game: the Dock did not come.
- **Ending a program of RustWin from PowerShell** is not taken for a failure any more.
- **Stage mode, a window that something else moves** while it waits at the side is no longer seen twice.
- **Stage mode, a window that takes a while to open** is noticed as soon as it is ready. On slow computers, or with programs that name their window late, it stayed on the screen without being one of the sets, and going to it with `Alt+Tab` played the movement behind it.

## 0.6.4 — 2026-12-30

### Changed

- **Stage mode, a window taken to another space in the overview** is the one in the middle there, whether the space is new or not. The one that was there goes to the side. Until now it was the one that arrived that waited at the side.
- **Stage mode, `Alt` or `Cmd` and the key above `Tab`** go through the windows of the set in the middle, whatever application each one is of. Holding the key shows those. Without stage mode it is as before: the windows of the application in use.

### Fixed

- **Notes, the buttons to minimize, maximize and close** are seen again with the dark and the light themes. The sheet of the note covered them. They are now as tall as the bar, like those of Files and Terminal.
- **Stage mode, maximized Chromium programs:** Chrome, Edge, VS Code and others made with the same engine now stay narrow while the applications at the side are on screen. They used to fill the screen again as soon as the movement ended, with the miniatures over them.
- **Taking a maximized window to the side** no longer brings it back with a wrong size.
- **Maximizing a window that is giving room to the side** leaves it maximized when the side goes. It could get back its size of before.
- **A window dragged to the side and back** is left closer to where the mouse has it.

## 0.6.3 — 2026-12-30

### Added

- **Stage mode, taking a window to the side:** the window gets smaller as it goes, until it is one of the miniatures. Leave it between two of them, which open a gap for it, or on one of them, to put both together. If you take it back to the middle, it grows again; with `Esc` it goes back to where it was.

### Changed

- **Everything follows the mouse more closely:** scrolling, dragging and every other movement are seen 50 thousandths of a second earlier. Each frame now waits for the one before to be on screen, instead of being drawn long before. A slower computer keeps its smoothness: RustWin notices, and draws one frame ahead.
- **Stage mode with two monitors:** when there is another one at the left, the applications at the side come out as the mouse gets near the edge, since it does not stop there. How near can be chosen in Settings › Desktops and windows.
- **Resizing a window** of RustWin keeps up with the mouse.
- **Files** draws long lists with a third of the work, because it keeps the names it has already laid out.
- **The Dock in stage mode:** clicking the icon of the window in use takes it to the side with the others, instead of minimizing it.
- **The icons of the desktop** also fade while they slide away in stage mode.

### Fixed

- **A window that goes to the side** arrives with the tilt, the size and the shadow that it will have there, also with the mouse over its place, and leaves from how it is seen. It used to be corrected at the end. The icon of its application comes with it, little by little.
- **The whole screen** got darker for an instant at the end of each movement of windows.
- **A maximized window that makes room for the applications at the side** no longer jumps at the end of its movement, nor when it stretches again. It happened with those that draw their own frame, such as Files, browsers and many editors.
- **The shadow of the window in use** no longer gets lighter as soon as something moves. Each window keeps the one it has, and it changes little by little only when another one is the one in use. On Windows 11.
- **Menus of the icons in the status bar:** those of some programs opened in the corner of the screen or stayed behind the bar. They now always open right below their icon, and programs that ask where the taskbar is get an answer.

## 0.6.2 — 2026-12-30

### Changed

- **Stage mode leaves the whole screen to a maximized window:** the applications that wait at the side hide, and the window takes their place. With the mouse at the left edge they come back and the window shrinks to make room for them; when the mouse leaves, they go and it stretches again. The same goes for any window that reaches the side. It can be turned off in Settings › Desktops and windows, and then windows always leave them room, as before.
- **The icons of the desktop** go out by their side of the screen when a window comes to the middle in stage mode, and come back from there, instead of fading. It is the right or the left, wherever they are aligned.
- **Taking a window to the side** also works while the applications that wait there are hidden: they come out when it gets near.

## 0.6.1 — 2026-12-30

### Fixed

- **Overview from stage mode:** the windows that wait at the side are sharp all the way to their place, and not only when they arrive.

## 0.6.0 — 2026-12-30

### Added

- **Dock on every monitor:** with more than one, it goes to the one where the pointer is. *Settings → Dock* can leave it always on the main one, as it was until now.
- **Stage mode**, as the Stage Manager of macOS: one application in the middle, and the others at the left as small live windows. A click on one swaps it for the one in the middle. To use some together, drag one to the middle, or click it with `Shift`; from then on they come and go as one. Dragging a window to the side takes it out. A click on the wallpaper puts everything aside and shows the desktop, whose icons are hidden meanwhile. Each monitor and each desktop has its own. It is turned on and off with its icon in the status bar, in *Settings → Desktops and windows*, or with the keys you choose for it.
- **Dock and launcher:** the Dock is on screen while the launcher is, even if it is set to hide.

### Changed

- With the Dock always in sight, maximized windows leave room for it on every monitor, and not only on the main one.
- **Files, simpler:** the arrows, the path, the actions and the search box are now in a single line. The path is short, with the folder and the one it is in; a click turns it into a box with all of it, and the three dots have the folders above. The actions are symbols that say what they are for, with their keys, when the mouse rests on them. In a narrow window the search box becomes a symbol, and the actions that need a selection go into the menu of the three dots.
- **Tabs of Files:** they touch the top of the window, the button for a new one is smaller, and the buttons to minimize, maximize and close fill the whole height.
- **Tabs of the Terminal:** the same as those of Files. The one in use is joined to the text below it, and has its button to close it always in sight.
- **Overview:** the pictures of the desktops have square corners.
- **Clean miniatures everywhere:** in the overview, on the desktops at the top of it, in stage mode, in the Dock and in `Alt+Tab`. Thin lines and small letters no longer come out in pieces, the corners have a smooth curve, and it stays so while they move.

### Fixed

- **Terminal:** it closed by itself with many tabs in a narrow window. Now they become narrower, as many as there are.
- **Terminal in full screen:** the button to maximize takes the window back to how it was.

## 0.5.0 — 2026-12-29

### Added

- **`RustWinSetup.exe`:** a small program of about a megabyte that downloads the last version and installs it. It is the same file in every version, so that Windows can get to know it. If something is missing or damaged, running it again puts it right. The complete installer is still there, to install without a connection.

- **Overview on every monitor:** each one has its own row of spaces at the top, with the windows that are on it. Until now only the main one did, and the others only showed their windows.
- **Overview and Dock:** the Dock is on screen while the overview is, even if it is set to hide. Choosing an application in it closes the overview and goes to its window, in whatever space it is.
- **Keyboard shortcuts of your own:** *Settings → Keyboard shortcuts* has all of them, 294 in 17 groups: those that work everywhere, those of windows, desktops and captures, those of macOS, and those of each application. Click on one and press the new keys. It can have more than one, or none, and it tells when some keys already belong to something else. Menus show the keys there are now.
- **Things that had no keys and can have them now:** open the monitor or Settings, all the applications, show the desktop, minimize, hide or close the application, copy the screen or a part of it, and some of the terminal.
- **Alt+Tab on every monitor:** the switcher is seen on all of them at once. *Settings → System* can leave it only on the one where the pointer is, whatever window is in use. Until now it was on the monitor of that window.

### Changed

- **Dock:** a click opens the application, or brings its window to the front if it has one. With more than one, the click shows a picture of each to choose from, and another click puts them away. Resting the mouse on an icon only shows its name. *Settings → Dock* still has the way it was before.
- **Updates download only the programs that change**, instead of everything. If the connection breaks, they go on from where they were.
- The version of RustWin is no longer inside each program, but in a list next to them. The one in the properties of a file is the version in which it last changed.
- A copy of RustWin made from its source no longer looks for new versions, which would have taken its place.

## 0.4.0 — 2026-12-29

### Added

- **Settings, simple mode:** the pages about themes, colours, the bar, the Dock, the desktop, windows, Files, search and the terminal have a few settings that change many options at once, such as *Size of the Dock*, *Transparency*, *Corners* or *Size of everything*. In the middle, each one is as the theme has it. Every option is still there, in the advanced mode, with a switch at the top of the page.
- **Search finds settings:** pages, sections and options of RustWin and of Windows. Choosing one opens Settings right there and makes it stand out for a moment.
- **Reports of failures:** when a program of RustWin closes because of an error or stops answering, it prepares a report without personal data and asks whether to send it. There is nowhere to send them yet: they stay in the computer. *Settings → System → If something fails*.
- **Terminal:** pasting a picture saves it as a temporary file and writes its path, which programs such as Claude Code take as an attachment. Files that were copied can be pasted too.

### Changed

- **Search and applications:** those of the Microsoft Store that cannot open without Explorer, such as the Calculator of Windows, Xbox or Media Player, are not shown while RustWin is the desktop.

## 0.3.3 — 2026-12-29

### Fixed

- **Settings:** the lists of options ignored the mouse until the second click, and only the keyboard could choose. The window kept the mouse for itself while the list was open. The same went for the menu of a theme and for the questions that Settings asks.
- **Opening videos, music, photos and texts:** when their usual program came from the Microsoft Store, as in most Windows 11, double-clicking them hung for most of a minute and could end in an error. The programs that work without Explorer now open at once. Media Player does not, so videos and music play in the window of Quick Look, with a button to open them in another player.

## 0.3.2 — 2026-12-28

### Fixed

- **Games without borders:** the bar and the Dock could stay in front of a game that fills the screen, when the game was in sight but was not the window in use: while it loads, or while working in another monitor. Now they look at what fills each monitor.

## 0.3.1 — 2026-12-28

### Added

- **Animated wallpapers:** Wallpaper Engine, and other programs that put their own window behind the icons, now find the desktop they expect. What is configured in them is what is seen: RustWin only makes room.

### Fixed

- **Dock:** all its icons vanished for a moment when another program told Windows that a setting had changed, even one that has nothing to do with the Dock. On a computer where that happens often, it blinked again and again.

### Changed

- **Dock:** it writes in `dock.log`, in `%LOCALAPPDATA%\RustWin`, what may explain that it blinks: the graphics card, the size of the screen, and each change that Windows announces.

## 0.3.0 — 2026-12-28

### Added

- **Notes:** a new application that works like the one of a Mac. Folders, tags, checklists, tables, pictures and files, links between notes, find and replace, notes with a password, sums that work themselves out, and export to PDF, Markdown, HTML and text.
- **Calculator:** standard, scientific and programmer, with memory and history, graphs, dates, currencies and 12 kinds of units. The calculator key, `calc` and the links to the one of Windows open it.
- **Camera:** photos, videos and QR codes, with timer, zoom, guide lines and the adjustments of each camera.
- **Dock:** it can be as wide as the screen, with its icons at the left, in the centre or at the right. *Settings → Dock*.
- **Controllers:** the Xbox button offers to switch to the Windows desktop and open Xbox there. Neither the Xbox app nor the Game Bar works without Explorer.

### Changed

- **Menus:** a very long one takes up to 70 % of the height of the screen and scrolls, with a thin bar at its side that can be dragged.

### Fixed

- **Desktop:** clicking on it made the pointer stutter for a moment. It was drawn again whole, and as a game draws; now it is a still picture where only what changes is painted.
- **Desktop and Files:** *Set as desktop background*, in the menu of a picture, did nothing.
- **Xbox app:** opening it did nothing. RustWin now says that it needs the Windows desktop.
- **Settings → Updates:** an update that had just been installed was offered again until the window was closed.

## 0.2.1 — 2026-12-28

There is no 0.2.0: what was going to be in it is here.

### Added

- **Store:** a new application to find, install and update the apps of the Microsoft Store, whose own window only works with Explorer. It has rankings, categories, search, product pages with screenshots and an *Updates* page. The system menu and the links to the store open it. If the Microsoft Store of Windows is too old for it, it offers to update it.
- **Notifications:** what programs tell appears at the top right, over the other windows, for as long as Windows is set to show notifications. A click opens the program, and it stays in the panel of the clock. A dot on the clock says that there is something new.
- **Do not disturb:** the bell in the panel of the clock, or the right-click menu of a notification, silences everything, everything for an hour, or one program. *Settings → Notifications* has the rest. Nothing appears while something fills the screen or is being recorded, unless you change it.
- **Status bar:** when there is a new version of RustWin, a coloured arrow beside the clock leads to the page that updates it.

### Changed

- **Spaces:** in the overview, a new desktop grows from the button that adds it while the others make room. When a window is dropped on that button, its desktop opens around it.
- **Spaces:** the line around the chosen window in the overview is thin, follows the corners of the window and has the same thickness on every side.
- **Terminal:** the cursor goes to another line at once. Along the same line it still glides.
- **Updates:** RustWin looks for new versions shortly after starting and every two hours. If Settings finds one first, the bar shows it at once.

### Fixed

- **Search, launcher, Dock and menus:** the icons of RustWin's own applications could be missing, or be a blank sheet, if they were asked for while RustWin was being updated. They are now read from the programs themselves, and an icon that fails is asked for again.
- **Status bar:** it was not painted while the panel of the clock was open, so the time stood still.

## 0.1.2 — 2026-12-28

### Fixed

- **Search and launcher:** programs that have just been installed appear within a few seconds, and those that are removed go away. Windows only updates its own list while Explorer runs, so RustWin now also reads the Start menu, and Windows tells it when something changes: nothing is checked in the meantime.
- **Menus, panels and dialogs:** their shadow fades together with them. On Windows 10, and with themes that have their own corner radius, the outline stayed behind for a moment.
- **Settings:** after an update, a window of the previous version stayed open and went on offering the version that was already installed. The installer now opens the new one in its place.
- **Capture:** opened from the search, the launcher or a menu, it waits until they are gone before it freezes the screen.
- **Search:** files that were deleted a moment ago are not offered any more.

### Changed

- **Settings → Updates:** RustWin is at the top, before Windows.
- **Licences:** the text of the licence of RustWin and the notices of the libraries it is made with are installed with it, and can be read in *Settings → About → Licences*.

## 0.1.1 — 2026-12-28

### Added

- **Files:** folders can be pinned to the sidebar, by dragging them between two others or from the right-click menu, and unpinned the same way. *Home* shows the same folders.
- **Terminal:** the prompt and the cursor are there as soon as the window opens, and you can already type while PowerShell starts.
- **Terminal:** `Tab` completes the suggestion from the history.

### Changed

- **Dock:** the previews of an app's windows appear at once, without waiting.
- **Spaces:** every window has the same shadow while desktops slide and in the overview.
- **Terminal:** the shell starts in the background, so a slow start no longer delays the window. If it cannot start, the reason is shown in the terminal.
- **Updates:** a build without a signature only accepts the exact file that GitHub reports for the release.

### Fixed

- **Spaces:** going to a desktop right after dropping a window into it left a picture in front of the real windows, which looked frozen until you left and came back.
- **Spaces:** the windows that stayed blinked for two frames after dropping another one into a different desktop. The same happened when closing a window or removing a desktop from the overview.

## 0.1.0 — 2026-12-28

First public release. See its [notes](docs/releases/0.1.0.md).
