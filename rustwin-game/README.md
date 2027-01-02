# RustWin Game Bar

What a player needs without leaving the game: how the game and the computer are doing, the performance modes, the sound and the captures. It takes the place of the one of Windows, which cannot live without Explorer.

It is a program of its own, so nothing that happens to it reaches the desktop. It opens when it is asked for, waits for ten minutes so that the next time is immediate, and closes. It stays only while it has something to do over a game.

**Nothing goes into the game.** It only reads what Windows counts and looks at the screen, which those who look after cheats have nothing against.

| File | What it does |
| --- | --- |
| `target.rs` | Which game is in front, what it is called and where it is |
| `board.rs` | The bar over the game: where each card goes, the keys and the controller |
| `card.rs` | A card: a window of glass with whatever its face draws |
| `faces/` | What each card shows: `home.rs`, `modes.rs`, `meters.rs`, `sound.rs` and `captures.rs` |
| `small.rs` | The small signs over the game while it is played |
| `meter.rs` | Looks at the frames, the processor, the card and the memory, and only while somebody sees it |
| `live.rs` | Pictures, videos and the last seconds |
| `seen.rs` | Keeps the bar out of its own pictures and videos, and only of those |
| `store.rs` | Names and folders |
| `pad.rs` | The controller while the bar is open |
| `host.rs` | Ties it all together: orders, what is remembered and how long it lives |

What it shares with other programs is in `rustwin-core`: `songs.rs` and `mixer.rs` with the sound panel, `meters/` with the Monitor, and `record/` with Capture.

## The frames of a game

Windows counts what each program presents, whatever it draws with, and tells it to who may ask about that program. So no administrator is needed. About a game that runs as administrator the supervisor of the Monitor asks instead.

## The modes

They are those of the Monitor, and its supervisor carries them out. The bar can only change from one to another: what each one does is chosen in the Monitor.

## The last seconds

`record/tape.rs` keeps an MP4 in memory in pieces of a second and forgets the old ones. Keeping them, or recording from then on, compresses nothing twice.

## To try it

- `rustwin-game --bar` shows it, and again puts it away. Also `--picture`, `--record`, `--stop`, `--replay` and `--microphone`.
- In a development build, `RUSTWIN_SEEN` lets it appear in its own captures too.
