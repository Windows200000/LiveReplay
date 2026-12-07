<p align="center"><img src="assets/icon.png" width="96" alt="LiveReplay icon"></p>

# LiveReplay

Watch World of Tanks battles on an in-game style minimap or in a simplified 3D view: your saved replays, the battle you
are playing right now, and other players' battles in the browser.

Website: **https://wot.arne.my** · Download: [latest release](https://github.com/Windows200000/LiveReplay/releases/latest) · [newest build](https://github.com/Windows200000/LiveReplay/releases/tag/latest-build)

> LiveReplay is a fan project and is not affiliated with or endorsed by Wargaming. World of Tanks is a trademark of
> Wargaming. Nothing from the game is part of this repository: maps, models, textures, icons and game definitions are read
> from your own game installation at runtime.

## Features

**Replay library**
* All `.wotreplay` files of your game folder with player, tank, map, mode, date, damage, server and version
* Sort by any column, filter by values (with search), date ranges and damage ranges; right-click for quick filters
* Open in the viewer, watch in the game client, upload to the website, copy the web link, delete from the server

**Viewer (2D)**
* The game's own minimap picture, grid, bases, spawn points and random-event zones
* Tanks with class markers, team colours, labels, HP rings and numbers; spotted / last known / destroyed states
* Shots as ballistic arcs from the barrel to the impact point, hit flashes and damage numbers
* In-game style top bar (team HP, score, class icons), base capture bar (also blocked captures), battle clock
* Team lists, stats card per player (live stats up to that moment and the full battle result), tomato.gg link
* Playback 0.25x-16x, seek bar, adjustable display settings per view, UI scale

**Viewer (3D)**
* Terrain, buildings, rocks and water built from your game files (simplified and cached), textured ground and objects
* Tanks with the recorded hull orientation, turret and gun angles; shots, markers and labels as in 2D
* Orbit / pan / zoom camera, follow a tank, corner minimap (click or drag to move the camera)

**Live battles**
* Follow the battle you are playing right now (from the replay the game writes while you play)
* All tanks, also enemies that were hidden at the start and deaths out of view

**Website** (the same viewer in the browser)
* Battles uploaded by players, newest first, with a player filter; 2D and 3D
* Live battles of players who gave you a viewing code (valid up to one month)
* Several players' uploads of the same battle merged into one view
* Share links to an exact moment, view, selected tank and camera

## Download and use

1. Download the file for your system from the [latest release](https://github.com/Windows200000/LiveReplay/releases/latest)
   (Windows: `livereplay-windows-x64.exe` / `-arm64.exe`; Linux and macOS: `.tar.gz`, x64 or arm64) and run it.
   The [newest build](https://github.com/Windows200000/LiveReplay/releases/tag/latest-build) follows every change. The game folder is found automatically (otherwise set it in Settings).
2. Double-click a replay, or press **Live battle** while playing (replay recording must be on in the game settings).
3. To put battles on the website: Settings > Server, or right-click replays > Upload. Uploading is off until you agree.

Command line: `livereplay [<file.wotreplay> [--at <seconds after battle start>]] [--live] [--2d|--3d] [--play]`,
`livereplay --upload <files>` (upload without opening a window). Test options: `--pin`, `--settings`,
`--look x,z --cam yaw,pitch,dist`, `--link "<share link options>"`.

## Building

Rust (stable). `cargo build --release` builds the desktop app (`target/release/livereplay`). On Linux the egui/winit
libraries are needed (see `.github/workflows/build.yml`). The server and web viewer: see below.

Crates: `livereplay` (desktop app + shared library: replay decoder, game-file readers, viewer), `api` (HTTP API types),
`server`, `web` (WebAssembly viewer).

## Server and web viewer

The desktop app decodes replays (it has the game files) and sends a compact form of each battle to the server; the server
stores and serves it, and the web viewer (the same viewer compiled to WebAssembly) shows it in the browser.

* Run it (Docker): put a `.env` next to `docker-compose.yml` with `DOMAIN` (default `wot.arne.my`), `OPERATOR_NAME`,
  `OPERATOR_CONTACT` (e-mail or URL for data requests), optionally `OPERATOR_ADDRESS`, and `ADMIN_TOKEN` (long random
  string), point the domain's DNS at the machine, then `docker compose up -d --build`. Caddy gets the HTTPS certificate.
  Data lives in the `livereplay-data` volume, or in any host folder when `DATA_PATH` is set in `.env` (e.g. a separate drive:
  `DATA_PATH=/mnt/data/livereplay`; create it and `sudo chown -R 1000:1000` it first, the server runs as uid 1000). Back it up. Without Docker: `cargo build --release -p livereplay-server`,
  `sh web/build.sh`, then run `livereplay-server` (env `BIND`, `DATA_DIR`, `WEB_DIR`, `THREADS`, plus the ones above).
* Limits (env, optional). Uploader keys cost nothing to make, so the limits that matter are per visitor (network
  address; IPv6: rates per /64, daily counts per /48), counted in memory only with a salted hash, forgotten within a
  day: requests `RATE_PER_SEC` (25) / `RATE_BURST` (600), requests at once `MAX_IN_FLIGHT` (8; slow clients can't take
  every worker, `THREADS` default 64), expensive requests (a key's data, new battles, searches) 2/s (burst 30), new
  battles `IP_BATTLES_PER_DAY` (400), new player names `IP_NAMES_PER_DAY` (10), viewing codes `IP_CODES_PER_DAY` (60),
  new game-data names `IP_NEW_ASSETS_PER_DAY` (500), uploaded MB `IP_UPLOAD_MB_PER_DAY` (1024); JSON requests at most
  64 KB; at most 20 different wrong viewing codes per hour (then its codes are ignored, so codes
  can't be guessed). Per uploader key: `MAX_BATTLES_PER_DAY` (300), `MAX_KEY_MB` (2048), 10 player names; whole server:
  `MAX_TOTAL_GB` (50, battles + original replays + shared game data). Behind the proxy the visitor is the last
  `X-Forwarded-For` entry (only trusted from private / loopback addresses, i.e. Caddy). Battles that never got data are
  removed after an hour.
* Small machine: uploads go straight to disk and downloads are streamed from it (measured: 4 parallel 60 MB uploads and
  downloads, 9 MB peak memory); no large file is read or written while the shared state is locked; lists are made from
  a snapshot of the battle index (shared, not copied; made at most every 2 s, outside the lock) and public pages are
  cached. Measured with 100k battles: ~310 MB, a list page 6 ms, other requests answered in ~10 ms while 15 clients
  attack with made-up searches. Caddy receives small request bodies completely before passing them on. Container:
  1 GB memory, 1.5 CPUs.
* HTTP library: tiny_http 0.12 (unmaintained), vendored in `vendor/tiny_http` with fixes (`PATCHES.md`): a request
  claiming a huge `Content-Length` crashed the whole server (found in this review), unbounded header lines.
  Replacing it with a maintained server (hyper) is the longer-term fix.
* Security: the server never runs or interprets uploads. Battle data, original replays and game data are stored as opaque
  bytes and only served back as `application/octet-stream` with `nosniff` and a sandbox CSP; the small JSON descriptions
  are parsed into fixed types and every text in them is bounded and stripped of control characters; header values with
  control characters are never sent. Pages have a strict CSP (own scripts and the wasm only, no framing). Container:
  read-only, no capabilities, no privilege gain; Caddy (always the newest 2.x) limits request bodies (70 MB) and slow clients.
* Shared game data is voted on: the first upload is served at once; a different upload of the same asset is kept as a
  candidate (3 copies at most) and every uploader key has one vote per asset (its latest upload or vote). The copy with
  the most votes is served. Votes count only from keys that uploaded a battle with data, from at most 4 keys per visitor
  and day, and expire after 120 days (so new game data takes over after an update as players' apps vote for it). Only
  uploads whose vote counts are kept as candidates (4 copies at most), so made-up keys can't fill the places or push a
  real copy out; the operator can pin a copy on `/admin`.
* Operator page: `https://<domain>/admin` (type `ADMIN_TOKEN`): overview (biggest uploaders, newest battles, contested
  game data, blocked keys), delete a battle, delete a player's uploads and free the name (optionally every battle the
  player is in: objection from a player who didn't upload), block an uploader key (removes everything it uploaded; also
  by player name or battle), restore a battle its uploader deleted (kept `DELETED_KEEP_DAYS`, 30), pin a copy of
  game data, delete one or all game data. Same as `curl` calls, see `api/src/lib.rs`.
* Proving player names: set `WG_APP_ID` (a free application id from https://developers.wargaming.net, type
  "Server", with the server's outgoing IP address) to let players sign in with Wargaming from the app (Settings >
  Server). Uploads (battles and game data) are then only accepted for names proven this way (`REQUIRE_WG_LOGIN=0`
  turns that off, for a test server). A proven name belongs to that player's key, also if someone claimed it before.
  Earlier uploads under that name are not moved automatically; the operator moves them once with
  `curl -X POST -H "X-Livereplay-Admin: $ADMIN_TOKEN" https://<domain>/api/admin/players/EU:name/merge`. The check always runs on the server: it asks
  Wargaming whether the returned sign-in belongs to the account and takes the name from Wargaming's answer. `PUBLIC_URL` overrides the address Wargaming sends the browser back to (default
  `https://<DOMAIN>`). Website visitors can sign in with Wargaming too (Live battles > Sign in with Wargaming): they
  then see their own live battles and the live uploads of players who list them as a teammate in that battle, without
  a viewing code (30-day sign-in, token in the browser's local storage, only its hash on the server).
* Privacy (GDPR): the policy is served at `/privacy` from the operator settings. No IP addresses or access logs, no cookies,
  no tracking. Uploaders consent in the app before the first upload and can download (`GET /api/me`) or delete
  (`DELETE /api/me`, `DELETE /api/battles/<id>`) their data from Settings. "This player name belongs to another
  uploader" (also shown with `OPERATOR_CONTACT`): the operator deletes that player's uploads on `/admin`, which frees the
  name for the next uploader.
* API: see `api/src/lib.rs`.
* Nothing from the game is part of the server or image. The minimap pictures, map layouts and icons the web viewer needs are
  uploaded by the desktop app from the player's own game files.

## Roadmap

What's planned, what's done, and the project rules. Kept up to date with every change.

### Rules
- No per-map fixes: every fix must be general and work on all maps, including ones never tested.
- Nothing from World of Tanks (textures, models, icons, defs) is ever committed — everything is read from the user's own client at runtime.
- Keep it lean: no whole other repos; only inspiration or licence-compatible snippets, credited in the README.
- After every new build, launch the new exe for the user (keep the current build running).
- Every push to main is a release (CI `publish` job): `Cargo.toml` sets major.minor, CI counts the last number up
  (one more than the newest `v<major.minor>.x` release) and builds the apps with that version, so their self-update
  finds it; the rolling pre-release `latest-build` is updated too.
- Desktop app and website share every piece of code they can (viewer, 2D/3D players, list, stats, theme, layouts
  such as the portrait / narrow arrangement, dialogs, analysis); only what really differs (file access vs. server
  requests, desktop-only actions, storage) is platform-specific. Every new feature is built once, in the shared code,
  for both (user).
- After every push to `main`, check that the GitHub build (all six desktop builds, server and web) passes; a
  failed or cancelled job is fixed or re-run, never left.
- Always merge finished work into `main` and push it (the user's server update script deploys `main`).
- Finish the client before the server.
- Number every user request (R1, R2, ...) in the roadmap's Open list the moment it is made; check the list before finishing.
- Keep this roadmap (in README.md) complete and current at all times, with every request the user made in the session (also those from before context compaction); work through it without stopping until done.

### Open

Every request gets the next number (R1, R2, ...), stays here until done, then moves to Done with its number.
- R25 (user): buildings still missing in 3D on Prokhorovka (Skirmish / Encounter battles, e.g. KR-1 13.11.2026
  21:14:08 and the others 09.-22.11.2026); find why (general fix, all maps). Status: general fix done, waiting for
  the user: which objects exist was decided from the game mode id (bit N = mode N), but the bits are per map
  (`spaceVisibilityFlags` in `space.settings`, e.g. Onslaught = bit 2 on Prokhorovka, not 20). Now the replay's own
  mask is used (the server sends it, space data key 0), with `space.settings` as the fallback; 3D scenes are keyed by
  that mask. For the Prokhorovka Skirmishes the server's mask is Encounter's, and with it the game itself hides the
  west village (it exists only in Onslaught); every other building there is drawn (checked against the Onslaught
  minimap). If something is still missing: where on the map (screenshot) and in which battle.

### Done
- R54 (user): results for players who don't save replays: if the game never writes them, estimate them from the
  recording, shown with "~". Status: done: the real results still come when they can (the game's battle results
  cache, independent of the replay setting, read by the app for up to a day). Until then, and when they never come,
  the app sends the results as far as the recording shows them, marked as estimated: win/loss (the battle's end, if
  recorded), damage dealt and kills (enemies only), shots, hits (shots that hit an enemy), pens (hits that did
  damage), damage received, lifetime; assisted, blocked, spotted, XP and credits stay unknown ("-"). Sent with the
  kept copy (R52) or, without any replay, when the live battle closes. The server keeps the mark until real results
  replace it; the replay list (app and website) shows those numbers with "~" (e.g. "~Win", "~1842"). Checked on 7
  of this PC's replays against the game's results: win/loss, kills, shots, damage received exact, damage exact in 6
  (one 2198 vs 2354: fire / ramming isn't in the recording), hits and pens within 1-3, lifetime within 1 s.
- R53 (user): a missing replay felt wrong: the app should find out how the game saves replays (its settings) and
  log that, else ask where the replays are (none saved, another folder, ...) without moving where the battle being
  played is read from; the decision is logged on the server. Status: done: the app reads the game's own setting
  ("Battle replays", `replayPrefs/replayEnabled` in `preferences.xml`: off / last / all) at start, at each battle and
  when settings change, and tells the server whenever it changed (`POST /api/me/replays`, appended with the
  uploader's player names to `replay_settings.log` on the server and printed in its log). "Last": the copies from
  R52, no question; "off": a note to turn it on. Only when the setting can't be read, or the game should save all
  replays but none came within 2 minutes of a live battle, the app asks "Where are your replays?": "The game saves
  no replays" (the app keeps its own copies), "They are saved in another folder" (a new "Finished replays" folder,
  also in Settings; the replay list and the replay after a live battle are taken from there, the battle being
  played is still read from the replays folder), or "Ask me again next time". The answer is kept and logged on the
  server the same way. Checked: the setting is read from this PC's game (all) and from the other encodings (unit
  test); the server logs a report with the player names and refuses wrong values or a missing key. Amended (user,
  after seeing it): the window is titled "Finished replays not found" and says the game is set to save replays (or
  that its setting couldn't be read) but none was found; the first answer reads "I don't save replays"; it has no
  close button (one answer must be picked). `LIVEREPLAY_ASK_REPLAYS=1` shows it at start, for trying it out.
- R52 (user): ZyneasAndFerb's uploads never have a result or stats. Status: done: all 28 of their battles were
  live uploads whose finished replay never followed (1 got a replay, without results), and their team lists had only
  their own team. This fits the game's replays setting "Last": the game then keeps only `temp.wotreplay` and writes
  no finished replay, which is what the app waited for (it only uploaded the left-over file after 5 minutes, which
  the next battle usually overwrote first). Now, once the recording shows the battle is over and `temp.wotreplay`
  stops growing (20 s) while still there, the app uploads a copy of it as the finished battle onto its live entry
  (a finished replay that still comes replaces it; copies are kept 3 days), and its results follow from the game's
  cache. A live battle that ends without any replay also waits up to a day for the cache and then sends its result
  numbers (win/loss, damage, stats). Their earlier battles stay without results (the game overwrote their
  recordings). Checked against a local server (test `last_replay_only_is_uploaded`): a finished `temp.wotreplay`
  that stays is uploaded once, onto the same entry, with its replay.
- R51 (user): in the win-rate analysis, Teammates and the tank stats include the player themself (the chosen
  player is counted like everyone else); "Enemy tanks" becomes "All tanks"; a clan can be chosen instead of a
  player. Status: done: Teammates lists every player of the team, the chosen one included; "All tanks" lists every
  tank of both teams, each counted with its own team's result (so the player's own tank too); a "Player / Clan"
  switch before the name field: for a clan, the battles any member was in, counted for the team most members were
  on ("Own tanks" = the members' tanks), with the clans seen most often as suggestions. Clan tags are now kept in
  the team lists (app: read from the replay, its replay index is rebuilt once; server: stored with uploads,
  `/api/analysis?clan=TAG`), so on the website clans work for battles uploaded from this version on (or uploaded
  again). Checked on a local server: Teammates with the player, All tanks with the enemy's loss, the clan query.
  Amended (user: clan didn't work, "we're all CR_LE"; clan should be the default): the server now takes the clan
  tags of battles uploaded earlier from their stored replays (once, at start; also when a replay arrives), and a
  re-upload with clan tags replaces a team list without them, so clans work for past uploads too. The window opens
  on the player's clan when they are in one (the default player: the app's most seen player, the website's
  signed-in or searched one); a player or clan typed in the window is kept. Checked on a local server: old uploads
  got their CR_LE tags, and the window opened on "Clan: CR_LE". Amended (user: on the website "Clan" stayed empty,
  nothing to pick): with no player known yet (not signed in, nothing searched) there is no clan to offer; "Clan" now
  fills in the clan of the player picked under "Player" (also after switching), and the empty field and the empty
  "Seen most often" list say so. The calendar opens on the period's month (it showed January 2026 with no battles).
- R50 (user): upload many replays at once. Status: done: "Upload..." next to "Delete..." in the app's replay list
  offers "All shown" (every replay the list shows, its filters apply) and "N selected" (when any are selected);
  replays already on the server are left out, and the counts say how many are new. The first upload still asks for
  consent. Amended (user: 69 of 532 failed with "429: too many requests"): the server's speed limit per address is
  kept (abuse protection); the app now waits and sends the same replay again (5 s, then longer, up to 2 minutes;
  the server reuses the same entry, so no duplicates). When the server's daily limit is reached, the batch stops and
  says how many are left for tomorrow.
- R49 (user): the win-rate analysis gets the replay list's calendar for its period, and its result columns the
  list's sort and filter options. Status: done: the list's calendar is now a shared widget (`DatePicker`); the
  period button opens it (click a day, drag across days, Shift-click to extend, other months by the arrows or by
  dragging past the edge), with the quick picks (last week ... all time) under it; the period then shows the picked
  dates or the quick pick's name. Amended (user: the calendar shouldn't be a separate option): one popup, calendar
  on top and quick picks below, and the replay list's date filter has the same quick picks. Each column header
  sorts on click and has a funnel: the name column a searchable checklist, the number columns a min/max slider (win
  rate to 0.1%, the 95% range by its lower end, per battle to 0.01), shared with the list; right-click a cell to
  filter by its value or sort by its column; "Clear filters"; "N of M rows". Filters are kept per tab. On the website
  the server is asked for enough days to cover the period and the battles' own dates are then checked. Checked on a
  local server: a range across November and December, right-click filter by win rate, the funnel's slider.
- R48 (user): on phones some controls of the viewer's bottom bar were cut off. Status: done: on narrow screens the
  time slider gets its own row under the buttons, and the buttons wrap onto more rows when they still don't fit; the
  top bar (2D/3D, Minimap, Display settings, clock) wraps too. Wide screens keep the single row. Checked at 375 px
  (2D and 3D) and 1280 px.
- R33 (user): the camera jumped when a second finger was added while dragging (Samsung Internet, 3D and 2D): what
  was under the first finger jumped to the second. Status: done (user confirmed). The views moved with egui's single
  pointer, which the browser can hand from one finger to another; gestures now follow every finger by its id and only
  count fingers that were down in both frames, so adding or lifting a finger moves nothing.
- R39 (user): in DuckDuckGo on phones the page scrolled while moving the 3D view or the battle list. Status: closed
  (user): still happens, most likely a DuckDuckGo quirk a page can't prevent. The page is kept from scrolling while a
  finger is on the viewer; that stays in.
- R35 (user): the showcase video rendered again (v3, not in the repo): greenery on in the 3D shots, off in the shot
  that follows a shell; recorded with the tank outlines (R41).
- R29 (user): a building seemed missing at https://wot.arne.my/b/nd8x28uaya?t=0.0&v=3d&cam=104.6,21.1,1.568,0.776,17.
  The website had no 3D scene for that battle's map objects and showed an old one; the app now brings every
  uploaded battle up to date in the background. In the game data (and the game's own minimap) the empty fenced yard
  right of the crossroads has no house. Accepted by the user.
- R34 (user): trees and bushes are off by default; the display option is called "Greenery" (a new setting, so
  everyone starts with it off).
- R36 (user): houses can be destroyed completely, not only damaged. The game only reports the part a shot or a tank
  broke; parts carried by it fall with it on the client. `destructibles.xml` names say which: "n_wood0_1_5" is part 1
  and carries part 5 ("n_wood1_5"), chains included (30 buildings use this, e.g. Prokhorovka's village houses: walls
  carry the roof pieces). These links are now in the 3D data, so a house whose walls break goes down completely
  (checked: Contriver 17.11.2026, house at 16,36: intact at 2:20, rubble at 2:52).
- R37 (user): "Upload battle" in the viewer where the greyed-out "Copy link" was (app, replays not yet on the
  website); once uploaded it turns into "Copy link".
- R38 (user): a tank drove through a house that still stood
  (https://wot.arne.my/b/jvamf3kcqx?t=169.0&v=3d&cam=10.2,25.9,1.489,0.686,68): the same as R36 (its four walls and
  one roof piece were broken, the other three roof pieces stayed); now the whole house falls.
- R40 (user): trees at https://wot.arne.my/b/fne8rv6dpv?t=111.6&v=3d&cam=204.5,-353.9,-0.752,0.342,65 (Glacier) go
  to the ground in the game. Their files were read wrongly: an index list ran on into the next vertex data (small
  positive numbers look like indices), so most spruce / pine leaf geometry was missed (e.g. a 24 m spruce came out
  1 m tall). Index lists now start at vertex 0 and end where a number jumps far above the highest so far; spruces
  now have their full crowns. The "rocks" driven through at 2:27 are frosted dwarf pines and dry bushes (1-2.5 m
  tall, ~3 m wide; there are no rock objects on that path), hidden now with Greenery off.
- R41 (user): tank outlines always show, also through buildings, trees and hills (only the outline, not the whole
  tank see-through: that made it hard to tell whether a tank is behind something). All tank shapes are put in
  front of everything (depth only), then each is drawn shifted by 2 px in eight directions just behind that: it
  shows only as a line around the shapes, in the tank's colour.
- R42 (user): a house at https://wot.arne.my/b/jvamf3kcqx?t=166.4&v=3d&cam=17.4,32.5,1.625,0.192,34 didn't fall
  completely: all its walls and roof parts were broken, but the roof parts' broken versions hung in the air (a
  part's broken version is the one for when it breaks in place, e.g. a shot roof on standing walls). A part brought
  down by the part carrying it now leaves nothing where it was. Checked with the user's test battle (Prokhorovka
  training, 03.12.2026): two roof pieces shot first stay as broken roof on the walls, each corner shot then drops the
  roof piece it carries; at the end only wall debris lies on the ground.
- R43 (user): trees fall and lie where they fell in the game. The server sends, per fallen tree, the direction it
  fell (u16, 0 = north; checked against the heading of the tank that pushed it over: 12 trees, within 5-40°) and
  how far (the angle from upright: ~87° = all the way down when driven over, 30-60° when only grazed or tapped; the
  game ignores collisions for falling trees). The tree is drawn
  tipped over around its base, falling within 1.6 s. Battles uploaded before this are sent again by the app (once)
  so their trees get the direction too.
- R44 (user): the 3D viewer says next to the battle title that destroyed structures and greenery may not match the
  game (shorter on narrow screens; details on hover). Desktop and web.
- R45 (user): a knocked-over tree seemed to disappear (in Zen). Fallen trees are now raised by part of their crown's
  reach as they tip, so they lie on the ground instead of sinking half into it. It falls properly in Firefox; the
  user put the Zen case aside (maybe a cache issue there).
- R46 (user): dead and dry bushes looked like rocks (grey-brown textures on the smooth shape). Dry, dead and autumn
  plants are now straw-coloured and speckled. Battles already sent again for R43 only get the new 3D data (the
  app's backfill now re-sends the battle itself only when what it reads from replays changes).
- R47 (user, with an old tanks.gg replay as reference): shots are drawn in the shooter's team colour (green / red,
  a little lighter; no glow), in 2D and 3D. Your tank's route so far is a dotted white line (2D) and white dashes
  just above the ground (3D), also for other uploaders' tanks in merged battles; display setting "Your path", on
  by default, separately for 2D and 3D.
- R30 (user): trees and bushes much more accurate (shape and size, e.g. from the trees' collision data in the game
  files, if the client has it). The client has no separate collision shape for trees; each tree is now shaped from
  its own SpeedTree geometry (`gamedata/srt.rs`): rings of radii in 8 directions from the ground to the top (90th
  percentile of the leaves and branches, so single twigs don't stick out), bark-coloured where the outline is narrow
  (trunks), coloured from the species' leaf and bark textures. Bushes are leafy to the ground, poplars narrow,
  pines pointed, broad trees round, all at their true size.
- R32 (user): touch controls (website and app on touch screens, shared code `viewer/touch.rs`): one finger moves
  the map, a pinch zooms, two fingers turn (twist) and tilt (move up / down) the 3D view, a long press or a double
  tap is the right-click (menu, or follow a tank). Gestures act on the view under the fingers (the corner minimap
  over the 3D view takes its own); the browser's own pinch / double-tap zoom is off on the viewer.
- R31 (user): destroyed buildings were hardly visible. Found with the battle with the most shots ending inside
  buildings (Contriver, 17.11.2026, house at 16,32 hit five times from 2:29): the replay's destruction events match
  the shots, but every building was drawn several times over, because space.bin lists a building as one model per
  part, all sharing one .primitives file, and each was built from the whole file. Now each model builds only its own
  primitive groups (space.bin's render items) plus its part's rubble, so broken parts (and whole houses) disappear.
- R23 (user): better mobile website: on touch screens a strip at the bottom ("swipe up: more room · down: address
  bar") scrolls the page a little, so mobile browsers hide their address bar, and back to show it; the viewer always
  fills what is visible. In portrait (app and website, shared viewer) the team lists go below the map in two columns,
  so the map gets the full width. On wide but low windows the start page puts the live battles next to the battle list
  instead of above it; on narrow screens the top bar wraps its links under the title.
- R28 (user): battle analysis from the user's own
  [wot-replay-winrate-analyzer](https://github.com/Windows200000/wot-replay-winrate-analyzer) (win rate of every tank
  the team played, for the battles a chosen player was in), improved in speed and in what it shows. Works on the
  list's filtered battles; default filter: the last 2 weeks, Skirmish battles. Shared code for app and website.
  Status: done: "Win rates" (app: top bar; website: top right) opens the same window on both (shared code). For a
  player (default: the one seen most, on the website the signed-in one): battles, wins, losses, draws and win rate
  with a 95% range (Wilson interval, so a few lucky battles don't look like a great tank), and tables for the team's
  tanks (also how many per battle), the player's own tanks, each teammate, every tank (R51) and each map; sortable,
  a minimum number of battles, "Copy as text" for spreadsheets. Period (default last 2 weeks) and mode (default
  Skirmish) can be changed. The app uses the replays its list shows, so the list's filters apply too; the summaries
  (now with every player's tank and team) are cached, so it is instant instead of parsing every replay each time.
  The website asks the server (`/api/analysis`), which finds the player in every uploaded battle's team list,
  whoever uploaded it, once per battle; team lists are sent with uploads from this version on.
- R27 (user): replay management: select battles in the list (several at once) and delete them, with a popup holding
  two checkboxes, "Local" and "Online" (either or both). Desktop app only; the website keeps having no replay
  management. Status: done: the list (shared table code) selects several rows with Ctrl-click, Shift-click (range)
  and Ctrl+A (all shown); right-click > "Delete the N selected replays...", the "Delete..." button or the Delete key
  open the popup. Local moves the files into the Recycle Bin / Trash (not gone for good); Online deletes this PC's
  uploads of them from the server (greyed out when none was uploaded, with a count when only some were). Right-click
  also uploads the selected replays.
- R24 (user): bushes and trees in the 3D view (from the game files, like the buildings), with a display setting to
  turn them on and off. Status: done: every SpeedTree placed in space.bin (`SpTr`: transform, `.srt` file, visibility
  mask) is drawn as a light low-poly shape (cone for conifers, trunk + crown for broadleaf trees, a blob for bushes,
  reeds and sunflowers), sized from the `.srt` file's bounds and coloured by kind (dry bushes brown). Only the trees of
  the battle's map variant; trees knocked over in the battle disappear when they fall (`fallenTrees`). "Trees" in the
  3D display settings turns them off. Desktop and web (same scene data). Tested on Prokhorovka.
- R26 (user): destructible buildings: pick a Prokhorovka battle with many shots into buildings and find out whether the
  replay records their destruction (then show it in 3D, also on the 2D map if useful). Status: done: replays record
  it (one `AreaDestructibles` entity per 100 m chunk, its lists of destroyed fragiles / building parts / fallen
  columns / fallen trees; nested property updates while in view, the full lists when a chunk comes into view).
  space.bin's `WGDE` table maps (chunk, index) to the placed models (and trees); `destructibles.xml` names each
  building part's material, so a broken wall disappears and its rubble (`d_` materials, simplified more) appears at
  the moment it broke; small objects disappear whole. Works on every map, desktop and web (scene data now carries the
  destructible ranges; the web falls back to the older scene data until an app uploads the new one). Not on the 2D
  map: its image is the game's static minimap.
- R21 (user): release 1.2 after a security check of everything since the first Reddit post; all GitHub builds must
  pass (the macOS arm64 job was cancelled waiting for a runner). Status: done: independent security review of everything since `84b86cc`, all findings fixed
  except one low one (see the third security review below); all GitHub builds pass; released as 1.2.0.
- R22 (user): start with the computer is on by default again, set at the first start (when the app asks for the
  sign-in makes no difference to Defender's machine-learning verdict; code signing would). Turn off in Settings.
- Third security review (user, before 1.2; everything since the first Reddit post), fixed:
  - High: a Wargaming sign-in link started by someone else could give *their* key your name. Now the result only
    reaches the PC that started the sign-in: the server sends the browser on to the app's own local port
    (`127.0.0.1`) with a one-time code, and only that app (with its key) can collect it (`/api/auth/wg/finish`).
  - Website sign-ins: at most 10 per name (oldest dropped), rate-limited, and only valid while the name is still
    proven by the same Wargaming account (freed / removed / re-proven names end them).
  - A crafted replay file could crash the app while the list was read (pickle reader): nesting depth and copying
    are bounded now, malformed input gives "no results", never a panic (tests with hostile input).
  - The app opens only Wargaming's own https pages (strict host check) and this server's own sign-in link;
    the server's check of Wargaming's sign-in address is strict too.
  - Separate room for app and website sign-ins in progress; rate limits on the results endpoint and the website
    link; "show in folder" quotes the path for explorer.
  - Not changed (low): someone could send you a link that signs *your browser* into *their* website account (you
    would see their battles); harmless otherwise.
- R2 (user): statistics of unfinished battles (left early, interrupted, in progress) must never say 0 when the value is
  unknown: show "-". Investigate ways to still get the real numbers (how other replay parsers and the tomato.gg mod
  handle replays without a results block). Amended (user): no rough values of our own, "-" for now or the real results. Status: "-" done (-1 = unknown in the app's list, the upload and the website
  list; old index rebuilt); research done (wotdecoder, the most thorough open-source replay decoder): a replay left early has no results
  block; the game keeps the results only in its `battle_results/*.dat` cache (deleted at the next game start; wotdecoder
  also backs these up at game start, as we do), and rewrites the replay with the results appended when the player opens
  the battle-result screen. Other parsers (wotreplay-parser) only decode packets (positions, health, shots), no totals.
  Done since: a results block in pickle form is read too; the cache is archived every minute while the app runs and
  learning runs right after new results arrive. Correction (R9 research): the game does not rewrite replays itself.
- R8 (user): "none of my replays have the data from the real .dat": find out why. Status: found the likely cause
  (the layouts are only learned by pairing an archived .dat with a replay *of the same battle that has results*; a .dat
  the game deleted before the app first archived it, or no such pair at all, leaves nothing to decode) but not
  confirmed on the user's machine. `livereplay --results-info` (new) prints what is found / archived / learned /
  matched, and for each replay without results why. Run on the user's PC: 514 replays with results, 17 without, and
  for all 17 the game's results file is gone (deleted before the app archived it): those cannot be recovered. The
  real gap was R11 (results never uploaded).
- R3 (user): nobody may claim someone else's player name and delete their battles. Status: done and live (WG_APP_ID set, user signed in): optional Wargaming login (`server/src/wg.rs`). Settings > Server > "Sign in with
  Wargaming" opens Wargaming's own login page; the server checks the returned token with Wargaming (account's private
  data only comes with its own token), takes the nickname from Wargaming, gives that name to this PC's key (also when
  another key had taken it) and marks it proven. `WG_APP_ID` enables it, `REQUIRE_WG_LOGIN=1` refuses uploads for names
  not proven. Tested on a local server: start, single-use state, Wargaming's error for a bad app id. A real login worked. Privacy policy updated (account ID kept for proven names).
- R10 (user): people signed in with Wargaming get access to live battles; privacy policy updated for it. Status:
  done and live: website sign-in (Live battles > "Sign in with Wargaming", realm EU/NA/ASIA,
  30 days, Sign out); a signed-in visitor sees live uploads under their own proven name and live uploads whose
  uploader lists them as a teammate in that battle (same realm); never the other team's. Tested on a local server with
  sign-ins put in place: own and teammate visible, enemy, other realm and no sign-in refused, sign-out works. The
  privacy policy says what is stored (name, realm, account id, token hash, 30 days), where the token lives (local
  storage, no cookie), the legal basis (consent) and who sees live battles now.
- R14 (user): the app asks for the Wargaming sign-in at every start until this PC's name is proven (only way out:
  server unreachable), then on the first start the upload question with a small grey "No" and a big blue "Upload my
  battles". Status: done and live.
- R15 (user): column chooser without tick boxes: chips with a coloured, outlined box when shown; icons for every
  column (chooser and headers). Status: done.
- R16 (user): the replay list's right-click menu stays about the column that was right-clicked (it followed the
  mouse while open). Status: done.
- R17 (user): replay list headers never wrap (icon + name + sort arrow + funnel on one line): each column is at least
  as wide as its header. Status: done.
- R19 (user): signing in never moves earlier battles automatically (exploit risk); a one-time operator merge
  instead (`POST /api/admin/players/REALM:name/merge`, only for a proven name). With the login on, a battle belongs
  only to the key that uploaded it. Status: done.
- R13 (user): uploading only with a Wargaming-linked name; signing in moves all battles under that name to the
  signed-in key. Status: done in code (server refuses battle and game-data uploads from keys without a proven name
  whenever `WG_APP_ID` is set; tested on a local server: unverified key 403, verified key accepted). Live on the server.
- R11 (user): live uploads whose finished replay never reached the server (no results on the website although the
  app has them): every 6 hours and soon after start the app compares its battles on the server without results with
  the replays here (same player, map and tank, started within 3 minutes) and uploads those replays again; the server
  merges them into the same entry. Status: done; the results back-fill (own `POST /api/battles/{id}/results`, also 0-damage battles) gave 51 of the user's 60 battles their result; the rest have no results anywhere.
- R12 (user): "Check for updates" button in Settings (says "newest version", or offers "Update to X and restart");
  the update notice's button is now "Update and restart" too (download, check, restart into it). Automatic installs
  still only restart by themselves while the app is in the tray and nothing is uploading. Status: done.
- R18 (user): the website's battle list has what the desktop list has. Both use one shared table,
  `src/viewer/battle_table.rs`: the same columns with flat vector icons, cell text ("-" for unknown), sorting, win/loss/draw
  row colours, per-column filters (value lists, date calendar, number ranges), the column chooser, headers on one line
  and the right-click filter/sort menu. Only each side's own menu actions are separate: upload, delete, open on the
  desktop (`src/app/table.rs`), open and copy link on the website. On the website the names column is "Uploaders", a
  click opens the battle, and the column choice is kept in the browser's local storage. The server now keeps the
  uploader's result and every result number (`outcome`, `stats` in `BattleInfo`; `&outcome=&stats=` on the finishing
  upload, at most 16 numbers, each -1..10,000,000). The app sends them with every finished replay. Battles uploaded
  before this show "-". Limitation: the server still sends the list in pages of 50 (newest first), so filters and
  sorting only apply to the page that is loaded. Checked on a local server with seeded battles: colours, Result filter,
  sorting, column chooser saved across reloads, click opens the battle.
- R9 (research for R2/R8): decode the game's cached results without learning, from the game's own scripts.
  `res/scripts/common/battle_results/*` in `scripts.pkg` define the field lists (name, type, default, packer,
  aggFunc, entry type) per game mode, and every packed list starts with a CRC32 of its layout (`DictPacker.checksum`).
  Done: `src/gamedata/battle_layouts.rs` reads those Python 2.7 `.pyc` files (marshal reader + symbolic evaluation of
  the module-level bytecode), builds every layout per mode (with/without battle pass) and entry type, and recomputes
  the checksum with Python 2's `str()` formatting; computed once per game version and cached as
  `battle-layouts-<version>.json` in the settings folder. Cached results are named by these layouts first (also the
  defaults of empty entries), learned layouts only as fallback; `--results-info` lists them. On the dev PC (2.4.2.1):
  24 layouts, all identical to the Python prototype; 135 of 140 archived `.dat` files decodable (the other 5 are
  from older game versions); against the 135 replays of the same battles with results, 273,446 values compared, the
  only difference is `accountCompDescr` (the replay has it empty). Packer-specific unpacking (DeltaPacker etc.) is not
  applied; in the shared definitions packers only occur in personal (`*_SELF`) and server-only fields, which the
  decoded sections (common, players, vehicles) don't contain. Also found: the game itself never adds results to a
  replay left early; the OpenWG "battle results replays" mod (shipped with the tomato.gg mod) asks the server for them
  (`battleResultsCache.get`) and appends them as an extra replay block.
- R1 (user): display-setting sliders wrap correctly at every UI scale, never cut off: label + slider move to the next
  row together (the check used the row's full width in a wrapping layout instead of what is left of the row, so
  later rows overflowed and the panel grew past the window); the UI scale row wraps too. Checked with
  `examples/displayrow.rs` under Xvfb at 50%, 100%, 150%, 250% and narrow windows
- R4 (user): replay list rows light green for a win, light red for a loss (Result column in matching colours).
  Checked in the app under Xvfb
- R5 (user): replay list columns for every result stat (Result, Damage, Assisted, Blocked, Kills, Spotted, Shots,
  Hits, Pens, XP, Credits, Received, Lifetime), chosen in the "Columns" menu and saved in the settings; sortable and
  range-filterable; headers fit on one line. Checked in the app under Xvfb
- R6 (user): web search must work in the session (needed for researching how other parsers handle unfinished
  replays). Done: the user opened the network; search and downloads work.
- R7 (user): replays without results must be re-read when results appear (a mod such as the OpenWG fix in the
  tomato.gg mod appends them to the replay; the game alone does not). Status: done: every scan re-reads replays without results (a rewritten file also
  has a new size/date); the manual rescan does the same.
- Every merge is a release (user): major.minor in `Cargo.toml`, the last number counted up by CI per push to main
  (1.1.1, 1.1.2, ...; a new minor starts at .0); one run on main at a time so two pushes never share a version
- Team sharing can't be faked with a new install (user): a teammate's upload only opens other viewpoints if that
  player name was registered before the viewpoint's upload began, so an enemy registering mid-battle as a teammate
  who never used the app sees only their own upload (tested)
- Deleted battles kept 30 days (user asked for 90 "or however long is GDPR compliant"; 30 = the one-month answer
  time of Art. 12(3), `DELETED_KEEP_DAYS`): a battle its uploader deletes is hidden at once, kept only so the operator
  can undo deletions made with someone else's name (restore on `/admin`), then erased; still counts toward storage
  limits. Operator removals and blocks erase at once. Privacy policy says so (tested: hidden, restored, erased)
- Finished battles always merge every viewpoint (user): opening one merges all uploads of it; when a live battle
  ends while watched, the viewpoints that are public now (also the other team's) are merged in, and the others are
  fetched for two more minutes so their last part arrives. Unticking one keeps it off. Tested in a browser (finished:
  both merged at once; live with one team's code: the other merged right at the end)
- Live multi-POV by team (user): while a battle is live, a viewing code of one player also shows the viewpoints of
  teammates who upload it live, never the other team's; with codes from players of both teams, both sides. Opening a
  live battle merges every viewpoint the codes show (also ones that start later, checked every 10 s; one turned off
  stays off). The app sends its team's names with each upload; a teammate's viewpoint is only shared when both uploads
  list each other (an enemy in the same battle can't claim to be on the team). Uploads from older apps: own code only.
  Tested on a local server (teammate shared, enemy with a false claim refused, both teams with both codes, public
  after the battle)
- Releases from CI (user): a push to main whose Cargo.toml version has no release yet creates the tag `v<version>`
  and the release with all six builds (so a release is: raise the version, push to main)
- Button symbols monochrome again, as before the egui 0.37 upgrade (it made the monochrome emoji fonts optional, so
  "⬅ ▶ ⏸ ⏮" came out as colour emoji): egui's `monochrome_emoji_fonts` turned on; the website no longer lets the
  browser draw missing symbols (always in colour), so no colour emoji at all (user)
- Release 1.1.0 (user): everything below since 1.0.0 (security work, dependency upgrades, smooth live playback,
  self-updating lists, damage stats); installed apps update themselves to it
- Damage stats next to each team's HP bar (user): dealt, blocked (shells that hit without damage: bounced or not
  penetrated) and missed (shells that hit no tank); whole battle on top, last minute below; hover explains them. Only
  what the recording saw (more with merged viewpoints). Dealt is exact (every health loss by its cause); blocked and
  missed are estimates: such shells times the shooter's median damage per shell in this battle (else its tank type's,
  tier's, everyone's), since a replay doesn't say what a shell would have done. The top bar is a little taller for it;
  numbers (dealt, blocked, missed left to right on both sides, user) shorten to "4.9k" when narrow. Checked in the browser with `examples/synthlive.rs` (now also shoots)
- Website lists update themselves (user: "especially when a live battle ends"): the battle list refreshes quietly
  every 10 s (no spinner; a failed refresh keeps what is shown), the live list every 5 s (was 15), and when a live
  battle ends the battle list reloads at once (tested in a browser: in the list within 0.5 s of the end)
- Security review (user), all points: per-visitor limits instead of server-wide caps one person could use up
  ("split to ppl"); viewing codes can't be guessed; shared game data voted on (first upload served, the copy most
  apps' keys vote for wins; user's idea, with spam limits); operator page `/admin` (delete battles, a player's own
  uploads or every battle they are in, block keys, game data); admin player delete only removes that player's own
  uploads unless asked (user); uploads/downloads streamed from disk for the small shared server (2 OCPU / 4 GB);
  public lists cached, very high rate limit (user); Debian trixie images, Caddy always newest 2.x
- App: "Show my battles on the server" with Delete per battle (matched by player name, so also uploads from an
  older key; user); deleting all data gives the PC a new upload key and says whom to write to when the name is
  taken (the server's `OPERATOR_CONTACT`, also in the server's error message); the app votes for its own copy of map
  / 3D data (once per game version; map packs now built in a fixed order so copies compare equal)
- Live battles on the website no longer freeze and jump (user): playback stays just far enough behind the newest
  data that the next chunk arrives in time, learnt from how far apart chunks arrive, reached by playing a few percent
  faster/slower (no jumps); the app uploads every 2 s (was 4) and the website fetches every second (was 3), so the
  delay settles at a few seconds. Also for the desktop live view
- Second, independent security review (goal: confirm the fixes, find what is still lacking), each finding re-tested
  by attacking a local server with 100k battles: a request claiming a huge `Content-Length` crashed the whole server
  (tiny_http bug, older than these changes; fixed in a vendored copy); 16 MB JSON of empty strings took ~150 MB each
  (JSON now max 64 KB); slow senders could take all 16 workers (8 at once per visitor, 64 workers, Caddy buffers
  small bodies); made-up list searches held the lock 200 ms each (snapshot outside the lock, searches limited,
  page 118 -> 6 ms); asset candidates could be filled or evicted by made-up keys (only counted uploads kept, operator
  pin); IPv6 daily limits per /48; a later upload could replace a battle's first upload in lists (the first one
  stands for the group); temp file names of a battle's two files could collide (unique names)
- Live playback tested in a browser (headless Chromium, made-up live battle from `examples/synthlive.rs` sent like the
  app does): 0 frozen frames in 75 s once settled
- Dependencies current, `cargo audit` clean (user): egui/eframe 0.37 (glow kept for 3D), ureq 3, sha2 0.11,
  getrandom 0.4, blowfish 0.10, directories 6, brotli 9; self-update refuses releases without GitHub's SHA-256 digest
  and downloads from anywhere but this repo's releases; `web/build.sh` checks the wasm-bindgen download against
  pinned checksums
- No duplicates on manual upload (user): the same battle for the same player (same game battle id, or the same replay
  file) is one entry whatever uploader key sends it; the key that owns the player name takes the entry over (the
  duplicate found on wot.arne.my was one replay file uploaded by an old and a new key). Existing duplicates are merged
  when the server starts, keeping the most complete copy
- Deleting your own data removes every upload / viewpoint of your player names, also those sent by an older key of
  yours (user: "even if the ID changes"); "Download my server data" and deleting single battles cover them too.
  Tested on a local server: old key + new key, merge at start, manual upload reuses the entry, delete removes it
- A live battle no longer stays "live" on the website after it ended in the game (user): the app ends the live entry as
  soon as the game's temp file empties (back in the garage), measured 4 s; before, only the full final upload (or the
  server's 90 s timeout) ended it. If a recording ever contains the after-battle period, that ends it too (recordings
  checked so far stop just before it). The full upload with results follows as before
- Settings save themselves, always (user): every change takes effect and is saved at once; folder fields when they are
  left (not a rescan per key press), also when the window is closed while typing. No Save button
- Builds outside Docker (user's server): `web/build.sh` fetches the right tools itself on Linux, once, into
  `target/tools`: the prebuilt wasm-bindgen matching Cargo.lock (no `cargo install wasm-bindgen-cli`, so no buf_redux /
  multipart warning) and binaryen 125 checked against pinned checksums (the distro's wasm-opt 108 was too old, so the
  viewer was not optimised). The Dockerfile uses the same script; the image's default is 16 server threads
- macOS and Linux (user: "do it for all platforms"): tray (macOS menu bar; Linux StatusNotifier via D-Bus, no GTK
  needed): the window's X keeps LiveReplay running, left click on the icon opens the window, its menu has only Quit;
  start with the computer into the tray (macOS LaunchAgent, Linux XDG autostart); one running copy (a second start
  shows the first window); self-update from the release's .tar.gz (size + SHA-256 + program type checked, the running
  file replaced). Wayland can't hide windows: there the X quits. Linux tested for real in WSL (X11): second start
  hands over, close -> hidden, 0 ms CPU in 15 s, start again -> shown, self-update replaced the program. macOS: builds
  and passes its tests in CI; not run on a real Mac
- Start with the computer on by default (user) was built, then turned back to off: an unsigned program that puts
  itself into the Startup folder at its first start was quarantined by Windows Defender (`Trojan:Win32/Bearfoos.A!ml`,
  behaviour-based; the exe itself scans clean). Off by default, the app writes nothing at start and runs fine. Turning
  the setting on may trigger the same, so the setting says so. The real fix is code signing (e.g. SignPath, free for
  open-source projects) — the user's decision
- Uploads without results: until the game's final results arrive, the battle list shows the damage the recording
  saw; then the battle is sent again with the official final stats (user: "ideally still final stats")
- Battles that end without results: an upload without results is sent again once the game's results show up (checked
  every minute for 24 h; also works for recordings without header, whose tanks identify the battle); a recording that
  stops growing for 5 minutes (game crash, disconnect) is copied (the game reuses its temp file) and uploaded marked
  "interrupted"; if the app was closed during a battle, that battle is uploaded at the next start (its replay, or the
  stopped recording). A live upload that went quiet without being finished is shown as interrupted. Dates of such
  recordings come from the battle id (its start time). Tested on a local server with a separate settings folder
- Duplicate live entries from app restarts (before battles were recognised by their id) are removed when the server
  starts: same uploader, player and map, live data only, at least 3 tanks in common; the most complete one stays
- Multi-POV during a live battle verified with two uploaders sending the same battle live at the same time (local
  server): one live list entry with both names, the other viewpoint fetched in full once, then only what is new.
  Note (user): replays are recorded on each client, so with lag two viewpoints can disagree slightly; close enough
- Defender false positive (`Trojan:Win32/Bearfoos.A!ml`, from the registry Run entry) avoided: start-up via a Startup
  folder shortcut, the exe scans clean. Code signing or a report to Microsoft would be the user's to do
- Website, 3D data missing on the server: a popup says so and the view goes back to 2D. If a player's app is uploading
  it right now (the app announces its 3D files first; the server tracks upload progress, `GET /api/asset-status`), the
  view shows how much has arrived in percent and switches to 3D when it is complete, unless the user went back to 2D
- Identical battles recognised (user request; their idea: same players at the same second): by the game's
  `arenaUniqueID`, read from the replay's first packet (checked: equals the results' arenaUniqueID). The same
  uploader sending the same battle again (app restart, the finished replay of a live upload) continues its entry,
  never a second one; other players' uploads of it form a group (also while live). Older uploads without the id: same
  realm, map, day and shared tanks
- Multi-POV: every uploader's viewpoint can be merged in, also during a live battle (with a viewing code; the other
  viewpoints are fetched incrementally like the main one; new uploaders are picked up every 30 s)
- Lists show such a battle once, with all uploaders' names (finished list and live list)
- Live list: an entry stops being live 90 s after its last update (was 30 minutes); the app's first live upload after a
  (re)start replaces the entry's data instead of adding to it
- Windows tray: the window's X keeps LiveReplay in the tray (setting, on by default); left click on the tray icon opens
  the window, right click has only Quit. In the tray the window is minimised and has no taskbar button, so eframe
  never spins on a window it can't redraw: 0 ms CPU over 15 s. The tray icon has its own thread. Starting LiveReplay
  again while it runs brings the running one to the front (one copy only)
- Windows: start with Windows, into the tray (setting, on by default since the user asked): a shortcut in the Startup folder. A registry
  Run entry made Defender flag the exe (`Trojan:Win32/Bearfoos.A!ml`, a machine-learning false positive); the
  shortcut version scans clean
- New versions: notice in the app and in the tray tooltip; self-update on Windows (download checked against GitHub's
  size and SHA-256, exe swapped, old one removed at the next start); both on by default, both in Settings
- Battles are always uploaded live (when uploading is on). The optional "during the battle" setting (off by default,
  user) is only for the map's 3D data (several MB, once per map): off = it is uploaded after the battle; on = when the
  battle starts, on its own thread so live updates go on (tested: 3D data on the server while the battle was live)
- Settings: "Install new versions automatically" (user's wording)
- Display settings start collapsed; the website links to the latest release ("Download the app")
- Security review of the server (independent review + fixes, each checked by an attack test): nothing uploaded is ever run
  or interpreted. Fixed: header injection through the asset version (could have served a page on the site's origin),
  anyone overwriting shared game data (now only its first uploader; admin reset), unbounded description fields and
  server-wide caps (battles/day, names, codes, assets; assets count toward storage), a slow same-battle search under the
  lock, name squatting by case/realm spelling (names compared case-insensitively), admin token compared in constant time,
  a panic no longer stops workers; CSP / HSTS / no-referrer headers, the page's script moved out of the HTML; Caddy body
  limit and timeouts; container read-only without capabilities; binaryen download checked against pinned checksums
- Asset versions without non-breaking spaces (a header can't carry them, so the app re-uploaded map data after every battle)
- Live uploads end properly: the game leaves an empty `temp.wotreplay` after a battle, which now counts as "no battle", so
  the finished replay, its original file and the 3D packs are uploaded (3D was missing on the server: 404s)
- Server: a finished replay that belongs to the uploader's live entry (same player and map, within 10 min) completes that
  entry instead of making a second one; the admin player delete also frees the name
- Settings file written atomically and re-read on failure; an unreadable one is set aside, never overwritten (a failed
  read could make a new upload key: "this player name belongs to another uploader")
- CI actions on current versions (checkout v7, upload-artifact v7, download-artifact v8)
- No compiler warnings (desktop, examples, web): float literals typed for the coming f32-fallback error; web-only
  dependencies only in the wasm build. Docker uses the prebuilt wasm-bindgen instead of compiling wasm-bindgen-cli
  (which pulled in buf_redux / multipart, rejected by future Rust)
- Web viewer stuck on loading in every browser (TypeError in `__wbindgen_init_externref_table`): the Docker image's
  Debian binaryen 111 pointed the externref table export at the function table; now binaryen 125 from its releases,
  and `web/build.sh` skips wasm-opt older than 125
- Release 1.0.0; CI publishes all six desktop builds (Windows/Linux/macOS, x64 + arm64) to `latest-build` on every push,
  and a versioned release for each `v*` tag
- The battle in progress is read from its packets (the game writes no header until the end): LIVE row and live upload work
- Roadmap: the on-hold baked material textures dropped (user)
- 2D map zoom: mouse wheel zooms around the pointer (up to 10x), right- or middle-drag pans, double-click resets; grid labels,
  markers, labels, bases and circles follow (also the 3D view's corner minimap)
- Replay list: the battle being played shows as a highlighted LIVE row at the top (player, tank, map, mode); click to watch it live
- UI scale slider fixed: it no longer jumps while dragging (only real mouse moves count) and snaps back into place on release
- Deaths of tanks out of view (learned from the battle-wide death record at the moment they die) no longer show as one big damage number at the last known position: damage numbers only for tanks in view; team-list health bars of tanks out of view are faded (health when last seen: replays carry no health updates out of view, checked: `onVehicleHealthChanged` / team health bars are not recorded)
- Damaged / destroyed modules and crew above the name labels (alive tanks only, 2D and 3D), with the game's crit icons
  (orange outline = damaged, red = destroyed; crew tinted red). What replays contain: track hits for every tank in view
  (shown until the tank drives again), and enemy modules / crew when the recording player got that information
  (`showOtherVehicleDamagedDevices`). Module numbering is read from the game (`vehicle.xml` extras). Own-tank module / crew
  states are not recorded in replays at all (checked every message and packet type)
- Web viewer download: Brotli-compressed by the server (1.22 MB instead of 1.52 MB gzipped; wasm-opt also runs in the Docker build)
- eframe/egui 0.28 -> 0.29 (winit 0.30): macOS builds on current stable Rust again (the old objc2 0.4 is gone)
- Labels never overlap for alive tanks (2D and 3D): own tank first, then allies, then enemies; a label that doesn't fit next
  to its marker moves to the nearest free spot with a thin line to its tank (markers may overlap)
- Uploads keep everything: the original .wotreplay is stored next to the compact battle (private: only the uploader can
  download it, deleted with the battle, counted in the storage limits; privacy policy updated)
- Server data can live in a host folder (`DATA_PATH` in `.env`, e.g. on another drive) instead of the Docker volume
- UI scale is a slider again and applies live: while dragging, the slider stays where it was on screen at its original size and
  everything else rescales; also Ctrl + mouse wheel and Ctrl +/- (viewer and replay list); sliders show their filled bar again
- Display settings: a "Display settings" button in the top bar (next to 2D / 3D / Minimap) shows or hides rows above the view:
  "3D" and "Minimap" rows in 3D, a "2D" row in 2D (toggles, HP text, marker size and brightness sliders), plus the UI scale
- Upload errors are short ("can't reach wot.arne.my ...") and the status line is cut to one line (full text on hover)
- Third-party licences: all dependencies are permissive (MIT / Apache-2.0 / BSD / Zlib ...); THIRD_PARTY_LICENSES.md lists
  every crate with its licence and notice files; linked from the app's Settings, the website, and shipped with the release
- First start asks once: "Upload your battles?" (grey "Don't upload" left, blue "Upload" right; Upload turns on live uploads);
  the per-upload consent dialog uses the same buttons
- Icon emblem traced from the World of Tanks logo shape (outer rim, top bar, pointed stem, notched wings; within 1 px of the
  reference), with the metal shading, film strip and LIVE badge
- 3D: right-click a tank on the corner minimap to follow it (like right-clicking it in the 3D view)
- Smaller geometry for the 3D cache and web packs: a triangle corner reuses its vertex's last texture coordinate with a one-byte
  flag (UVs were 2/3 of the data): Mines web pack 9.1 -> 7.5 MB (with the extra cover objects: 9.0 MB)
- Live Oaks (and all maps): game-mode object masks verified against the bases (Standard's two team-base objects carry only the
  Standard bit, Encounter/Assault bases only theirs), so the town houses marked "all modes except Standard" are correctly absent in
  Standard battles; smaller cover objects (cars, walls, boats, kiosks: Environment objects from 5 m instead of 8 m) are now shown
  on every map (+11-13% triangles)
- CI (`.github/workflows/build.yml`): desktop builds + tests on Windows/Linux/macOS x64 and arm64 (binaries as artifacts),
  server tests, wasm build and the Docker image on every push to main — Docker image, server, web, Linux and Windows jobs pass
- Replays left before the battle ended get their results: the app archives the game's cached battle results
  (`%APPDATA%\Wargaming.net\WorldOfTanksattle_results`, the game deletes them after about a day) and learns their
  positional layout per game version by pairing them with replays that have a results block (same values in the same places,
  including each field's default); checked on 22 battles: 5236/5236 fields identical. Viewer stats cards, deaths, winner and the
  replay list's damage column use them. Works only for battles the app saw the results of (it archives at start, on rescans and
  every minute while running)
- 3D cache on disk smaller: geometry quantised + delta-coded (as in the web packs), ground image stored once per map and shared
  by all game modes (uncompressed DDS, loads faster) — e.g. Mines 40 MB per mode -> 9 MB per mode + 27 MB ground once
- Project: renamed to LiveReplay; all upstream (GPL-3.0) code and text replaced (app, scanner, settings, launcher, tank names
  from the client, README, icon, CI); licence CC BY-NC-SA 4.0; published as a fresh repository with a clean history:
  https://github.com/Windows200000/LiveReplay
- Icon: own drawing in the style of the classic World of Tanks replays icon (metal shield with a T emblem, film strip) plus a red LIVE badge, drawn by `examples/makeicon.rs`;
  exe icon, window icon and website favicon
- GDPR: privacy policy at `/privacy` (controller and contact from the server settings; what is stored and not; legal bases:
  consent for uploaders, legitimate interest for other players; retention; rights); consent dialog before the first upload
  (replay or live); Settings: privacy link, "Download my server data" (JSON to Downloads), "Delete all my data on the server"
  (asks twice); right-click a replay > "Delete from server"; operator removal of every battle with a player's name
  (admin token); expired codes deleted; no IP logging (Caddy without access log). Full battle results kept (user: don't trim stats)
- Share links: right-click the map (2D, or 3D off a tank) > "Copy link to this moment and view" — time, 2D/3D, selected tank,
  followed tank, 3D camera (`?t=&v=3d&sel=&follow=&cam=`); web viewer and uploaded replays in the desktop app ("Copy link" button on the web too)
- Merged viewpoints: the server groups uploads of the same battle (same realm, map and day, 3+ shared tank ids); the web viewer
  shows "Also recorded by:" toggles and merges them (aligned on battle start; a tank counts as seen if anyone saw it; one yellow
  view-range circle per uploader; `vp=` in links)
- 3D in the browser: the desktop app uploads compact 3D packs after a battle (never while playing): terrain, map objects for the
  mode, tanks, map-event prefabs — geometry quantised + delta-coded, ground 2048 px, object textures 64 px per tile
  (35-110 MB on desktop -> 5-15 MB per map, ~23 KB per tank); loaded only when 3D is switched on
- Server abuse limits: battles per key per day (300), storage per key (2 GB) and in total (50 GB), player names per key (10); env-overridable
- Stored data stays readable when fields change: frames and packs are format byte + deflate(CBOR, fields by name) (+2.5% size)
- Web viewer: loading progress ("waiting for: ...") and readable errors instead of an endless spinner
- Server (`server/`, Docker + Caddy for HTTPS): small Rust binary, no database server, no game code. Stores battles as the
  desktop client sends them, serves them as is (finished battles immutable + cached forever), JSON lists gzipped, web files compressed once at startup
- Compact battle format (`src/replay/wire.rs`): tracks quantised (cm, ms, 1e-4 rad) and delta-coded, deflated —
  e.g. a 2.2 MB replay -> 325 KB; live battles grow by small frames (only new data + 2 s overlap)
- Map data for the web viewer (map definition + the game's own minimap DDS, ~110 KB per map) and stat icons are uploaded by
  clients once per map/client version from their own game files — nothing from the game is in the repository or image
- Desktop: "Upload the battles I play, live" (Settings, off by default): sent every 4 s while playing, replaced by the full
  replay (with results) when the battle ends. Past replays: right-click > Upload / Upload all shown; "Copy web link"
- Live viewing codes: made in the desktop app (1 day / 1 week / 1 month), shown with copy/revoke. The server keeps only a hash
  of each code; a code unlocks the live battles of the key that made it. Without a code a live battle is invisible (list and data);
  once finished it is public. The browser remembers entered codes and forgets expired/revoked ones
- Web viewer (`web/`, the desktop viewer compiled to WebAssembly): battle list (newest first, player filter, pages),
  live battles for your codes (updates every 3 s, switches to the full replay when it ends), viewer at `/b/<id>`,
  "Copy link to this moment" (`?t=` seconds after battle start)
- First upload for a player name claims it for that PC's key (others can't upload as that player)
- Test tools: `livereplay --upload <files>` (no window, prints links; `LIVEREPLAY_SERVER` for a test server),
  `--settings`, `--link "<share link options>"`, `examples/fakelive.rs` (plays a replay to a server as a live battle),
  `examples/fakeview.rs` (second viewpoint of a battle), `examples/wiresize.rs`, `examples/webpacksize.rs`, `examples/wirecheck.rs`
- 3D performance: map objects drawn indexed with shared vertices, 28 bytes/vertex (no stored normals: flat shading from screen-space derivatives) — about 5x less GPU memory (e.g. Ruinberg 123 MB -> ~23 MB, Steel Hunter city 509 -> ~96 MB)
- Mode column names from the client's own texts (`#menu:bonusType/N`, `#arenas:type/<mode>/name`): e.g. type 20 = "Skirmish · Encounter"; built-in table only as fallback
- Max HP of tanks the replay hasn't described yet (enemies known from info records): hull + strongest turret from the client's vehicle data
- Battle-wide tank state decoded from the state-update packets (type 0x37), matched by structure so it works across client builds: kill records (victim, killer; checked against 1567 deaths in 150 replays, 0 wrong outside Steel Hunter) and enemy info records (id, player name, tank; first spotting by anyone). Live battles now show every death, also out of view, and every enemy once spotted by anyone (skirmishes); finished replays also fall back to the results block
- Finished replays: deaths the stream never showed (out of view) come from the results block (lifetime, killer)
- Bases: white capture circle in 2D and on the 3D ground (radius estimated per battle from when tanks entered it, 50 m default); while capped it tints in the capturing team's colour with a progress arc, and an in-game style bar shows under the top bar (team-coloured progress, tank + number of cappers, "Base capture (37)", time left); blocked captures (both teams inside) show greyed as "Capture blocked (37)" with the defenders' count
- 3D: click or drag on the corner minimap to move the camera there; the minimap shows the camera as a translucent white dot with a view cone
- 3D: follow a tank (right-click it, or "Follow tank" in its stats panel); panning the camera stops following
- Own replay parser in Rust (decrypt, defs from installed client, pickle)
- In-game style 2D minimap: real minimap texture, grid, bases/flags, numbered spawn diamonds, correct battle clock
- Vector class markers (crisp), in-game colours; despotted = faded but filled (keeps last-seen HP); dead = grey
- Labels: player / tank name checkboxes (player on top); HP ring setting; HP text above marker
- Hover stats up to that moment; click to pin (follows tank, click elsewhere closes); tomato.gg link
- Card-style stats panel in a clean tomato.gg-like look (own design, nothing taken from it), stats with the client's own battle-result icons (loaded at runtime)
- Shots (fading lines), white hit flash, stacking/fading damage numbers
- Own tank drawn like others + white ring in 2D and 3D, never faded as "out of view"; yellow 564 m circle (2D and painted on the ground in 3D)
- Live battle mode (temp.wotreplay), half-finished replays
- Replay list: sorting, Mode column, row/cell hover, right-click filter/sort, column filters (value lists, date calendar with range drag, damage range slider + manual entry), select anywhere
- Team side panels: alive first, then class; dead greyed with empty HP bar; hover highlight synced with map
- In-game top bar: HP difference, team HP bars, score, class icons (dead dimmed); 2D above, 3D overlaid
- 3D view (toggle, lightweight when off): cached simplified terrain/tanks/buildings, game-mode object masks (e.g. Steppes' extra hills/rocks from other modes),
  flat translucent blue water planes, detailed baked ground texture, tilted hulls, smooth turret traverse, corner minimap,
  left-drag rotate / right-drag move / wheel zoom
- Random events (only WG random events, not player-destroyed objects): announcement read from `onRandomEvent`; danger-zone
  minimap layer from the announcement until it happens, then the aftermath layer (variant nearest the event); 3D states
  switch at the exact time; pre-placed wrecks (Himmelsdorf train) hidden until the crash, never shown if it didn't happen.
  Verified on Ruinberg (bombing) and Himmelsdorf (airship, train)
- UI scale presets (the old slider rescaled itself while dragging), dark theme
- Live battle button in the replay list; viewer "Go live" follow mode
- 3D cache re-parses automatically after a game update (keyed by client version + format)
- 3D: terrain cropped to the battle area (no stretched map edges); Lost City sandstorm streaks removed
- 3D markers share all 2D marker options (HP ring/text, labels, damage numbers, hit flash, own-tank ring)
- Enemy colour red instead of purple; HP text off / current / max / current-of-max; map brightness per view
- Settings window close button fixed; README credits for referenced projects
- Buildings/objects textured through a per-map texture atlas (model UVs); rocks use their tiled-atlas base texture
- Ground = the client's pre-blended full-res `global_AM` image (no custom bake)
- Terrain handles 129-sample chunks (Westfeld etc. were stair-stepped)
- Display menu: toggle buttons, separate 2D and 3D settings
- Top bar in the in-game layout (HP bars + numbers by the score, class icons below, alive first, HP diff far left), scaled to the view so every icon fits
- Small windows: team lists capped at 25% width with truncated names, map keeps the space
- Shots start at the real muzzle, follow the exact ballistic arc (tracer velocity + gravity; arty arcs), end at the recorded impact point on the tank/ground
- 3D hulls use the replay's recorded yaw/pitch/roll (tanks on their side show correctly); terrain slope only as fallback
- 3D gun elevation from `gunAnglesPacked`, calibrated per tank from its shots (~0.5° error); shot lines start at the barrel tip
- 3D ground: one baked image per map (map colour + ground-texture detail, up to 8192 px / 8 px per m), DXT1 with
  mips, uploaded compressed; building textures 256 px per texture in a right-sized atlas
- 3D "Textures" toggle: off = grey ground/objects, faint blue water
- Stats icons: the client's ring-style statistic icons (prebattle highlights)
- Old 3D cache folders (previous game versions / formats) are deleted automatically
- Stats icons: the client's glowing battle-efficiency icons, recoloured per stat (damage/assist/spotted/shots green,
  kills red, received orange crosshair, shots seen green shell, blocked blue, XP yellow, lifetime grey); drawn icons get a matching glow
- Shots drawn like the game: leave the barrel tip on a ballistic arc (real gravity, reference flight time) fitted to
  land exactly on the recorded impact point (2D and 3D)
- Replay filters: click-only-this when all shown, empty = all, search focused when a menu opens
- Test flag `--pin` (own stats panel pinned at start)
- Simple non-repeating textures (user's choice): ground = game ground textures mixed by the real blend weights, filtered, sampled twice at different scale/rotation (no tile grid), large-scale colour from the overview; every object textured from the game (classic / tiled / atlas materials, plain .dds atlases too)
- Rocks (all maps): atlas files indexed, plain atlas images cropped to their first tile, stone texture projected by world position, coloured by the overview, baked random brightness variation + darker down/side faces as fake detail shading
- 3D ground baked like the terrain shader: per-chunk blend weights (`terrain2/blend_textures`) mix each ground texture with its own projection (`terrain2/layers`); overview colour only as fallback
- Replay list headers aligned with columns, funnel filter icon (user confirmed)
- 3D textures for tiled PBS materials (most buildings: `albedoHeightTile0`); invisible collision shapes (`s_` without shader) no longer drawn
- Test flags: `--2d`, `--play` (plus existing `--at`, `--3d`, `--look`)

## Licence

LiveReplay is licensed under [CC BY-NC-SA 4.0](LICENSE) (attribution, non-commercial, share-alike).

Built with [egui / eframe](https://github.com/emilk/egui) and other open-source libraries under permissive licences
(MIT, Apache-2.0, BSD, Zlib, ...): they stay under their own licences, listed with their notices in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) (regenerate with `python scripts/third_party_licenses.py`).
