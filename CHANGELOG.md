# Changelog

All notable changes to Rexia are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and Rexia adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- With Foot 1.29, Rexia now shows existing sessions when it opens instead of
  leaving the terminal on “Starting foot…”.

## [0.12.0] - 2026-12-22

### Added

- The panes' colors split apart under a hover sidebar's or tab strip's glow, as through a
  lens. Settings › Interface › Sidebar › Chromatic aberration under the glow turns it off.
- Give each host its own space: the sidebar shows one host at a time, along any edge. Switch
  with the host icons at its end, between New Session and Add Host, each marked with its
  programs' most urgent status, or swipe sideways on the sidebar. Turn it on in Settings ›
  Interface › Sidebar › Separate hosts into spaces.
- Workspaces: put panes from any host's tabs side by side in one view. Each pane is live and
  resized to fit there, and the tabs it comes from keep their layout, focus and zoom. Make
  one with the plus in the sidebar's new Workspaces view, then add panes from the list, by
  dragging a tab in, or with Add to Workspace in a pane's or tab's menu. Split, move, float,
  zoom and resize panes as in a tab; closing one only takes it out of the workspace.
  Workspaces are kept on this computer.
- Choose the sidebar's views, and their order, from a menu beside the host filter:
  Workspaces, Sessions and Activity, each shown or hidden, and dragged to its place. A view
  shown alone goes without its title. It replaces the two Activity settings, whose choices
  carry over.

### Changed

- A working program's tab shows a turning donut on its icon, where the other status marks
  are, instead of dots after its title.
- Activity leaves out idle programs. The setting that included them is gone.

### Fixed

- Ctrl-dragging a pane that isn't focused picks it up on the first press.
- An SSH host whose rex closes without answering always says what to check, rather than
  sometimes only that a pipe broke.

## [0.11.0] - 2026-12-22

### Added

- Double-click the space between panes to even them out, by how many panes are on each
  side. Other dividers stay where they are.
- A floating sidebar resizes by its inner edge, as a docked one does.
- Resize a floating window by dragging any edge or corner. With the pointer on one, the
  border near it glows, fading with distance, and the cursor shows which way the
  window resizes.

### Changed

- The command palette, its lists, dialogs and Settings cast a wide soft shadow.
- The space between panes and the sidebar's edge glow beside the pointer as you resize
  them, like a floating window's border.
- With the pointer on or beside a pane header's title or buttons, a sidebar or tab strip
  shown on hover stays away, and its edge's glow fades.
- A floating sidebar casts a deeper, softer shadow, which no longer darkens a translucent
  one from behind.
- A minimized floating window's chip shows its program's icon and status. On hover
  the title moves aside for Maximize, Dock and Close buttons, which act on every pane
  in the window, except that Maximize fills the tab with its first.
- Drag a minimized window's chip to reorder it among the others, which make room as
  the sidebar's rows do. Dragging one clear of the row to another corner still moves
  them all.
- Pane headers are slightly taller, with the icon and title on one island and the
  buttons on another. The islands follow the pane's corners and sit on the
  terminal's own background. Over the title, the icon becomes a move arrow.
- In Settings, the highlight behind the chosen option slides to a new choice, at the
  speed of Interface › Animation. The color settings' named choices sit on a track
  like the rest.

### Fixed

- A floating sidebar's corners match those of the panes under it, which no longer show
  past them, and its background no longer squares them off.
- The glow on a hover sidebar's edge fades smoothly, without stripes across it.
- A floating window you've moved no longer jumps back for a moment before the server
  answers.
- Light borders no longer look thinner around rounded corners than along straight
  edges.
- Rexia opens its window from a terminal that doesn't name a display, using
  `wayland-0` as other Wayland apps do. With no display at all it says so and exits,
  instead of running on without a window.
- The highlight behind a chosen option in Settings follows the curve of its track.
- Terminal backgrounds no longer poke out past a pane's rounded corners when its
  padding is narrower than the corner.
- The mouse wheel scrolls the strips of theme cards in Settings › Themes. At either
  end of a strip, it scrolls the page.
- In Settings, the − and + buttons keep the control's rounded ends when you hover
  over them, and a character spacing of zero reads "0 px" instead of "+0 px".

## [0.10.0] - 2026-12-22

### Added

- A public binary cache for Nix, so `nix run` can download Rexia for x86_64 and
  aarch64 instead of compiling it. The README has the setup.

### Changed

- The pointer becomes an open hand over a pane header, and a closed one while you
  drag the pane.

### Removed

- The card shown when resting the pointer on a pane header's title. It mostly
  repeated the title over the terminal. Tabs keep theirs.

### Fixed

- Rexia names itself after this computer in `rex client ls` until you choose a
  client label in Settings › Client & Hosts, instead of showing no label.

## [0.9.0] - 2026-12-21

### Added

- Settings › Interface › Sidebar › Show tab filter: turn it off to hide the
  sidebar's filter field. Its shortcut then does nothing. It's on by default.

### Changed

- With Settings › Interface › Panes › Pane headers on hover, a header floats
  over the top of its pane, translucent and blurred like the floating sidebar,
  when the pointer comes near the pane's top. Before, it kept an empty row above
  the terminal and showed with the pointer anywhere over the pane. Reveal Pane
  Header floats it the same way instead of resizing the terminal.
- A floating pane below full opacity blurs the panes behind it, as the floating
  sidebar does.

### Fixed

- Typing no longer hides a pane header shown on hover.
- Typing into a terminal shows the last character typed right away, instead of
  waiting for the next redraw while the cursor moved ahead.
- Choosing Always for the sidebar's behavior shows the sidebar even if it was
  toggled off before, instead of leaving neither it nor its glow on screen.

## [0.8.0] - 2026-12-21

### Added

- Tabs and panes running the Google Antigravity CLI, `agy`, show the
  Antigravity icon.
- Settings › Terminal › Advanced font › Font smoothing chooses grayscale or
  subpixel antialiasing for Rexia's text.
- Settings › Interface › Animation › Animate status in background windows. Turn
  it off to keep working dots and waiting marks still while the window is in
  the background.
- Settings › Interface › Animation › Redraw background windows less often, on
  by default: terminals in a window in the background update up to three
  times a second, and working dots there step half as often.

### Changed

- Text uses grayscale antialiasing by default, as Ghostty does, instead of
  subpixel antialiasing. Subpixel text had colored fringes and looked blurry on
  high-density displays and on panels without horizontal RGB stripes. Choose
  Subpixel under Font smoothing to keep the old look.
- `settings.toml` keeps only your preferences. What Rexia remembers on each
  computer, such as the last session shown, host order, the sidebar's filter
  and collapsed rows, recent paths, muted tabs and a dismissed update, moves
  to `$XDG_DATA_HOME/rexia/state.toml`. Rexia moves it there from an older
  `settings.toml` the first time it starts.

### Fixed

- Rexia no longer keeps a CPU core busy while a program shows working dots or
  waits for input. Status marks redrew the whole window on every display
  frame, terminals included. Terminals now redraw only when they change, the
  working dots step through their cycle instead of fading, and status marks
  draw in frames the window draws anyway where they can.
- A busy terminal uses far less CPU. Its output redraws only the rows it
  changed, not the whole pane or window, and box drawing, braille and block
  characters cost far less to draw.

## [0.7.1] - 2026-12-14

### Changed

- When Rex isn't running on this computer, Rexia says so and how to start it,
  in the sidebar and where the panes go, instead of a system error and
  “Connecting…”.

## [0.7.0] - 2026-12-14

### Added

- Settings › Terminal › Scrolling › Inertial scrolling: on Wayland, a
  touchpad scroll in a terminal keeps going after your fingers lift and slows
  to a stop. It's on by default.

### Fixed

- With smooth scrolling off, or in a program that takes the mouse wheel such
  as Vim, touchpad scrolls of less than a line add up instead of being lost.
- On X11 without a compositor, the window no longer stays black with the
  software renderer in Mesa 23.2, Ubuntu 22.04's version.

## [0.6.0] - 2026-12-14

### Added

- Settings › Interface › Keyboard and Trackpad › Cycle sessions on all hosts:
  Next Session and Previous Session go on to the next host's sessions, in the
  sidebar's order, as in Rex on macOS. It's off by default, so they stay on the
  current host.

### Changed

- App launchers, window titles and notifications show the name as Rexia.

## [0.5.0] - 2026-12-12

### Added

- Settings › Interface › Sidebar › Indentation: with the sidebar down a side,
  sessions sit in from their host by 0 to 24 px, and tabs twice as far. It's 0
  by default.

### Changed

- The tab strip above the panes is snug around its tabs, which are all one
  width, and leaves out the session's name while the sidebar beside the panes
  shows it. Tabs along the top or bottom are all one width too.

### Fixed

- Programs that ask the terminal for its colors, or whether it's light or
  dark, now see Rexia's terminal theme. Before, they saw the server's built-in
  colors, so Neovim stayed dark after switching Rexia to a light theme.

### Security

- Settings › Client & Hosts › Remote Control, off by default as in Rex. Until
  it's on, Rexia refuses actions that `rex do` and other clients ask for, from
  any host. Before, a program on any connected host could have Rexia paste the
  clipboard, open links or change settings, including the startup command.
- Actions can no longer change the startup command, app links, the SSH agent,
  the rex location or Remote Control. Running one opens that setting instead,
  so neither a host's keymap nor another client can make Rexia run a command.
- A host's prompts (Lua `rex.prompt`) say which host is asking, come only from
  the host on screen, and never open over one of Rexia's own questions. Before,
  a host in the background could put a look-alike question over a confirmation
  and take the keys typed into it.
- Desktop notifications show a program's text as text, not markup, so it
  can't add links or images.
- Pasting text with control characters other than tabs, such as Escape or
  Ctrl-O, asks first when the program hasn't asked for bracketed paste.
- Without `XDG_RUNTIME_DIR`, Rexia refuses a `/tmp/rexia-<uid>` directory that
  another user made or that is a symlink.
- A home server on another machine can no longer add hosts at a socket on
  this computer, which Rexia trusts as this computer.
- Settings › Client & Hosts marks a host at a plain `http://` or `ws://`
  address, unless it's this computer or on the tailnet, as not encrypted.
- Opening a file from a terminal on another machine in its default app asks
  first; previews still show straight away. Downloads from another machine
  stop at 1 GiB.
- A terminal from a server can be at most 2000 columns by 1000 rows, so a
  server can't make Rexia run out of memory with one resize.
- Pasting `file://` text into a terminal on another machine no longer uploads
  the local files it names. A program there could put such text on the
  clipboard with OSC 52. Only files a file manager copied paste as files, and
  pasting them into a terminal on another machine asks before uploading them.
  Uploads send regular files only.

## [0.4.0] - 2026-12-09

### Added

- Drag a sidebar tab to another session on the same host. Drop it between tabs
  to place it there, or on the session name to put it last.
- Settings › Interface › Sidebar › Tabs: Above the panes. With the sidebar down a
  side, it then lists sessions only, each with its first tab's git branch or
  directory, and a click picks a session. Its tabs run across the top of the
  panes, after its name, which opens Switch Session.
- With the tabs above the panes, Settings › Interface › Sidebar › Tab strip:
  Always, or On hover, where the strip floats down over the panes when the
  pointer nears their top, as the sidebar does at its edge: the top glows and
  bends toward the pointer first, and a translucent strip blurs the panes behind
  it. Its shortcut switches between the two.

### Changed

- The Sidebar behavior shortcut switches between Always and On hover or Hidden,
  instead of stepping through all three: from On hover or Hidden it shows the
  sidebar always, and the next press goes back. While Behavior is Always,
  Shortcut switches to sets where it goes.

## [0.3.0] - 2026-12-09

### Added

- Settings › Themes › Different theme in light mode, for the interface and for
  the terminal. Each can take one theme in dark mode and another in light mode,
  and switches when Noctalia does. The interface follows Noctalia's mode, and
  the terminal follows the interface's.
- The sidebar can lie along any edge of the window: Settings › Interface ›
  Sidebar › Position is Left, Right, Top or Bottom. Along the top or bottom,
  its hosts, sessions and tabs run across one row that scrolls sideways.
- Sidebar behavior On hover: the window's edge glows as the pointer nears it,
  from the glow distance in, and within the reveal distance the sidebar floats
  over the panes. Both distances are settings. Hidden shows it only with Reveal
  Sidebar.
- Under the edge's glow, the panes bend toward the edge like water drawn to the
  pointer. Settings › Interface › Sidebar › Bend the panes under the glow turns
  it off.
- The floating sidebar slides in from its edge fading in, and back out fading
  away, while the edge's glow dissipates slowly under it. It takes Sidebar
  opacity. Below 100%, the panes behind it show blurred the way the compositor
  blurs: Rexia reads niri's, umbriel's or Hyprland's blur settings.
- Settings › Server › Tailscale › Connect through this server's Tailscale, as in
  Rex for Mac. With this computer's Rex server on your tailnet through its
  built-in Tailscale, Rexia reaches your saved tailnet hosts through it, so the
  computer doesn't need the Tailscale app.

### Changed

- Rexia has no toolbar. Tabs are in the sidebar wherever it lies, so they're no
  longer listed twice. Tabs above the panes become a sidebar along the top, and
  the toolbar's behavior becomes the sidebar's. New Tab and Split Pane remain
  in the command palette and on their shortcuts.
- Reveal Toolbar is now Reveal Sidebar, and Toggle Toolbar Layout is Toggle
  Sidebar Position. Their actions and shortcuts are unchanged.

### Removed

- Settings › Interface › Toolbar, including Tabs fill available space.

## [0.2.0] - 2026-12-06

### Added

- In-app updates. Once a day, Rexia checks for a newer release and offers it at
  the bottom right of the window, with download progress and Relaunch Now. The
  AppImage updates itself, and the packages install the update after an
  administrator password prompt. Nix installs are told an update is out.
  Settings › Notifications › Updates turns the checks off.
- Check for Updates, Install Update and Report Update Status, as
  `client.update.check`, `client.update.accept` and `client.update.status`.
- Settings › Interface › Sidebar › Sidebar opacity. Below 100%, the desktop
  shows through the sidebar.

### Changed

- The sidebar's surface continues under the panes, with no border between the
  sidebar and the panes.

### Fixed

- The gaps along the edges of the pane area are as wide as the gaps between
  panes.
- Moving the pointer over a pane that just closed no longer shows a "not found
  in any window" notice with focus follows mouse on.

### Security

- Releases sign their `SHA256SUMS` with minisign. Updates install only what the
  signature vouches for.

## [0.1.1] - 2026-12-04

### Fixed

- Opening a forwarded `localhost` link keeps `localhost` in the address instead
  of switching to `127.0.0.1`, so cookies and sign-in redirects for `localhost`
  still apply.

## [0.1.0] - 2026-12-04

### Added

- First release: a native Linux client for Rex servers on API revisions 8 to 18,
  laid out like Rex for Mac.
- Sessions, tabs, split and floating panes, and the sidebar's Sessions and
  Activity views, on this computer's server and on hosts over SSH.
- 104 of Rex for Mac's 116 actions under the same names, so `init.lua`
  bindings and `rex do` reach Rexia too.
- Noctalia's palette, corner radius, borders and fonts, or one of Ghostty's
  themes, or a Ghostty or iTerm theme you import.
- Port forwarding, with polkit approval for privileged local ports.
- Copy Mode, the command palette, Quick Look, file links and cursor shaders.
- Packages for Debian, Ubuntu, Fedora, openSUSE and Arch Linux, and an AppImage,
  for x86_64 and aarch64, installed with `curl -fsSL https://rexia.app/install.sh | sh`.

[unreleased]: https://github.com/hackrdotsh/rexia/compare/v0.12.0...HEAD
[0.12.0]: https://github.com/hackrdotsh/rexia/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/hackrdotsh/rexia/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/hackrdotsh/rexia/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/hackrdotsh/rexia/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/hackrdotsh/rexia/compare/v0.7.1...v0.8.0
[0.7.1]: https://github.com/hackrdotsh/rexia/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/hackrdotsh/rexia/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/hackrdotsh/rexia/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/hackrdotsh/rexia/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/hackrdotsh/rexia/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/hackrdotsh/rexia/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/hackrdotsh/rexia/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/hackrdotsh/rexia/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/hackrdotsh/rexia/releases/tag/v0.1.0
