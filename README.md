# AgentJ

![AgentJ: your AI agents, one key away](docs/social-preview.png)

**Your Claude Code and Codex sessions on a Stream Deck, one key each. Press a key to jump to that session.**

[日本語](README.ja.md)

AgentJ is a plugin for [OpenDeck](https://github.com/nekename/OpenDeck), the open-source Stream Deck app. It is made for
people who run several AI coding agents at once, one project per Windows 11 virtual desktop:

- Every Claude Code / Codex session gets a key showing its name, its desktop and its state: waiting for your approval,
  answered, working, error, and for Claude Code also waiting for input (an MCP form or link) and background (the turn
is over, but a background command or subagent it started is still running). Codex sends no event when
  it asks you a question, so such a Codex session shows as working.
- Press a session's key and Windows switches to the virtual desktop it runs on, with the session's window in front.
- The summary key counts what needs you, and takes you to the session that has waited longest; press it again for the
  next one.
- Keys for the virtual desktops themselves: one key per desktop, with the names of its sessions (up to three) and
  coloured by one of them (waiting for you first, then still working, then answered), or with the desktop's name when
  nobody is there, and under each, its Claude Code and Codex sessions as coloured
  tiles, one per session. You can keep this profile up, see every session at a glance,
  and still go straight to the one that needs you. With more desktops than keys, page through them.

"J" is for Jump.

![The AI profile: Claude Code sessions on the top row, Codex sessions below, one column per virtual desktop](docs/screenshot-agents.png)

*The AI profile. Each column is a virtual desktop (its number top right); the red frame marks the desktop you are on.
`web-app` on desktop 2 waits for your approval, so the summary key counts it under "Needs you".*

![The Desktop profile: a row of desktop keys named after their sessions, under each the sessions on that desktop as coloured tiles, and a bottom row with the switch to AI, current / count, page previous, refresh and page next](docs/screenshot-desktops.png)

*The Desktop profile. The top row is the virtual desktops, with the names of their sessions, each in its state's colour,
on a key in the colour of the first; the red frame marks the one you are on; under each, its sessions, Claude Code above Codex, one tile each in the colour of its state (`!` waits for your
approval, `?` for your input, `✓` has answered). ▶ turns to the next page of desktops, and turns orange when a session
there needs you.*

(Both pictures are from OpenDeck's window, with made-up session and desktop names.)

## Requirements

- Windows 11 24H2 (build 26100.2605) or later
- [OpenDeck](https://github.com/nekename/OpenDeck) 2.x and a Stream Deck. The suggested layouts are for 15-key
  (3 x 5) devices; on others, place the keys yourself.
- Claude Code and/or Codex (the Codex desktop app or CLI). Either one is enough.

## Setup

### 1. Install the plugin

Get `AgentJ-<version>-windows-x64.zip` from the [Releases page](https://github.com/Mega-Gorilla/agentj/releases), or
build it yourself (see [Build from source](#build-from-source)). Then either:

- in OpenDeck, install the zip as a plugin from a file, or
- unzip it and put the `io.github.mega-gorilla.agentj.sdPlugin` folder into `%APPDATA%\opendeck\plugins\`, then
  restart OpenDeck.

Put the folder there as a real folder: OpenDeck does not serve icons or settings pages from a plugin folder that is a
link (junction or symlink) to somewhere else.

### 2. Install the hooks

AgentJ learns what each session is doing from Claude Code and Codex hooks. Add them with:

```powershell
& "$env:APPDATA\opendeck\plugins\io.github.mega-gorilla.agentj.sdPlugin\agentj.exe" --install-hooks
```

This adds entries to `~/.claude/settings.json` and `~/.codex/hooks.json` (or under `CODEX_HOME`). Add `claude` or
`codex` at the end to install for one of them only. Other hooks and settings in those files are kept, and a backup of
each changed file is saved next to it as `<file>.bak-<time>`.

**Codex:** approve the AgentJ hooks. In the Codex app, go to **Settings > Hooks**; in the Codex CLI, run `/hooks`.
Codex does not run hooks until they are approved, and asks again whenever a hook's command changes (for example after
the plugin moved).

Claude Code picks the hooks up without a restart.

### 3. Place the keys

In OpenDeck, the actions are under the **AgentJ** category:

| Action | What it does |
|---|---|
| AI Session | One session per key. Press: go to its desktop and bring its window to the front. A "?" in the desktop number means the desktop is a guess or not known (see below). Hold: its details (see below). Select the key and choose which tool it is for (Claude Code / Codex) in its settings. |
| AI Summary | How many sessions need you / have answered / are working. Press: go to the next session waiting for you, with its window in front. Hold: choose which tools it jumps to. |
| AI Refresh | Re-read everything now: put each Codex session on the desktop of the ChatGPT window showing it, and clear away sessions that look closed. See the note below. |
| AI Page Previous / Next | Page through the sessions when there are more than keys. |
| Desktop | One virtual desktop per key, numbered in reading order; with more desktops than keys and Desktop Page keys on the device, a page at a time (without them, the first desktops, as before). Shows the names of its sessions, left-aligned, up to three (with more, two and "+N"), each in its state's colour, and the key takes the colour of the first: one waiting for you (approval, input, error) first, then one still working, then an answer to read; plain when they are all idle. With nobody there, the desktop's own name. Press to switch to it. |
| Desktop Agents | The sessions on the desktop of the Desktop key in the same place (the first goes with the first), one tile each, Claude Code above Codex: orange `!` approval, `?` input, red `×` error, green `✓` answered; dark with an edge for working, background and idle (green edge). With more than four of one tool, three tiles and "+N". Press to jump to the one that needs you most; hold it for the list of all of them. |
| Desktop Page Previous / Next | Turn the page of Desktop keys (Windows stays on its desktop); orange when a session on a page that way needs you. Switching desktops turns to the page that shows it. |
| Desktop Info | Current desktop / number of desktops, and its name. Press to go back to the page of the current desktop. |
| Previous Desktop / Next Desktop | Switch to the desktop on the left / right. |

Suggested layouts for a 15-key device, as two profiles. To move between them, use the **Switch Profile** action of
OpenDeck's bundled Starter Pack.

```
AI profile                                  Desktop profile
[Claude] [Claude] [Claude] [Claude] [Claude]    [Desk]   [Desk]   [Desk]   [Desk]   [Desk]
[Codex]  [Codex]  [Codex]  [Codex]  [Codex]     [Agents] [Agents] [Agents] [Agents] [Agents]
[→Desk]  [Refresh] [◀]     [Summary] [▶]        [→AI]    [n/N]    [◀]      [Refresh] [▶]
```

Each column of the AI rows is one virtual desktop: a desktop's Claude Code session sits above its Codex session.
In the Desktop profile too, each column is one desktop: its key, and its sessions under it. Its ◀ ▶ (pages of
desktops) are where the AI profile has its ◀ ▶, with AI Refresh between them.

**A "?" in the desktop number.** A Claude Code session that another session started is on no known desktop until the
Claude desktop app has a window titled with its name. (A prompt sent in a terminal, or in a window titled just "Claude",
does not tell.) Until then it sits with the session that started it, with a "?" after the number (`3?`), and a press
goes to that session's window. If that one's desktop is not known either, the one that started that counts, and so on.
With none of them known, it goes in the last column with just "?";
there is nowhere to go, so a press opens its details (with Jump dark), and AI Summary turns to the page with its key and
stays on your desktop. Both count on AI Summary, and both turn into ordinary keys once
their desktop is known. Other Claude sessions may show "?" too, until you send a prompt from their window: when that
window is titled just "Claude", or when another session has the same name.
Window titles cannot tell Claude sessions of the same name apart. So a press may go to the right desktop
but bring the window of another session of that name to the front. Now and then, one may also get the number of the
other's desktop. One that you close and open again in another window may keep the number of the desktop it was on: press
**Hide** on the one of that name you no longer use, then send a prompt in the one you opened. Different names avoid all
of this.

**Holding a session key** turns the session keys into a screen about that session: its state (and since when), its
desktop, folder, what placed it on that desktop, what runs in the background, how many approvals wait, and when it last
did something. Two keys act on it: **Jump** goes to it, **Hide** takes it off the deck (for a tab you have closed or no
longer need; the session itself goes on, and it comes back as soon as it does something). The next-page key (bottom
right) becomes **Close**, and Refresh, the previous-page key and the summary key go dark until the screen closes. It also closes after 20 seconds without a
press.

**Holding a Desktop Agents key** lists the sessions on that desktop over the Desktop and Desktop Agents keys, one
key each and drawn like the AI session keys, the one that needs you most first (where a press of the key goes). Press
one to jump to it. The keys keep their places while the list is open: a session that changes state stays put, a new
one goes after the last, and one that ends leaves its key dark. With more than fit, ◀ ▶ turn the list's pages. Desktop
Info shows the listed desktop and how many are on it, AI Refresh becomes **Close**, and the other keys do nothing
until the list closes. It also closes after 20 seconds without a press, and when the desktop or all its sessions go.

**How AI Refresh finds Codex sessions.** Every ChatGPT window is titled just "ChatGPT", so to see which thread each
one shows, Refresh reads the windows through Windows UI Automation (the accessibility interface). After that, the
ChatGPT app keeps its accessibility data up to date, which may cost it a little speed. AgentJ reads the windows only
when you press Refresh.

**AI Refresh and sessions without a window.** Refresh judges a session closed when no app window shows it: no
Claude window titled with its name, no ChatGPT window showing its thread. So a Codex thread you switched away from in
the ChatGPT app is cleared too; it comes back as soon as it does something again. Sessions that are working or
waiting for you always stay. A session you run in a terminal (Claude Code or Codex CLI) has no such window, so Refresh clears it even
while it is open, unless it is working or waiting. It comes back with its next event, but an answer you have not read
yet is no longer shown until then.

A Claude window titled just "Claude" does not say which session it shows. While one is open, Refresh keeps the Claude
sessions it may belong to: those with a "?" in the desktop number, those on that window's desktop, and any that AgentJ last saw in it,
wherever it is now. So one that was closed may stay; hold its key and press **Hide**.

### 4. Check it works

Send a prompt in Claude Code or Codex. Within a moment its key shows the session's name and **Working**, then
**Answered** when it is done.

AgentJ learns a session's virtual desktop from the window you send a prompt from, or, for the Claude desktop app, from the
window titled with the session's name; for a session that another one started, only from the latter. Until it knows, the desktop number has a "?" (see [Place the keys](#3-place-the-keys)).

## Uninstall

1. Remove the hooks:

   ```powershell
   & "$env:APPDATA\opendeck\plugins\io.github.mega-gorilla.agentj.sdPlugin\agentj.exe" --uninstall-hooks
   ```

2. Remove the plugin in OpenDeck.
3. Delete `%LOCALAPPDATA%\AgentJ` (session list, settings and log) if you no longer want them.

## Troubleshooting

| Problem | What to do |
|---|---|
| Codex sessions do not change | Approve the hooks: Codex app **Settings > Hooks**, or `/hooks` in the Codex CLI. |
| A desktop number stays "?" or "3?", or is wrong | Send a prompt from that session's window (one titled with the session's name is often enough just open, and is the only one that tells for a session that another one started). For Codex, press **AI Refresh**. |
| A session does not appear | Send a prompt in it. |
| A session that was closed stays on a key | Press **AI Refresh**, or hold its key and press **Hide**. |
| A terminal session disappeared after AI Refresh | Expected: see [the note on AI Refresh](#3-place-the-keys). It comes back with its next event. |
| The keys work but show nothing | Restart OpenDeck. |
| Something else | See the log, `%LOCALAPPDATA%\AgentJ\agentj.log` (`agentj.prev.log` is the previous run). |

## Privacy

The hooks send events only to AgentJ on this computer (`127.0.0.1:47811`). They do not pass on prompts, answers or
tool input; to tell tool calls apart, they send the tool's name and a hash of its input instead. AgentJ reads session
names from the agents' own files on this computer and sends nothing over the network.

## Build from source

Needs [Rust](https://rustup.rs/) 1.88 or later and PowerShell 7 (`pwsh`).

```powershell
git clone https://github.com/Mega-Gorilla/agentj.git
cd agentj
cargo test --release
pwsh tools\package.ps1
```

`package.ps1` builds the release binaries and writes the plugin folder and the zip to `dist\`. Install the zip as in
[step 1](#1-install-the-plugin).

How AgentJ works inside, and notes for development, are in [docs/internals.ja.md](docs/internals.ja.md) (Japanese).

## License

AgentJ is free software, licensed under the GNU General Public License, version 3 or (at your option) any later
version (GPL-3.0-or-later). See [LICENSE](LICENSE).

AgentJ is not affiliated with Elgato, Anthropic or OpenAI. Stream Deck is a trademark of Corsair Memory, Inc.; Claude
is a trademark of Anthropic; Codex is a trademark of OpenAI.
